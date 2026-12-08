//! pr-checks-wait — PR の CI を「赤 1 件で即 NG、required 全緑で即 OK」で待つ CLI。
//!
//! 判定は Stop の G_CI と同じ [`ci::wait`] を使う(判定の正本は 1 か所)。
//! `gh pr checks --watch` は使わない: `--required --watch --fail-fast` は、集約ジョブ
//! (`CI passed`)が全ジョブの完了後にしか結果を出さないので、先に失敗したジョブの NG が
//! 遅れ、`--required` を外すと required でないチェックの完了まで待つ(docs/agents/pr-gate.md)。
//!
//! 終了コード: 0 = OK、1 = NG、8 = 時間切れで pending(gh の pending と同じ値)、
//! 2 = 判定できない(チェックが揃わない・API 失敗・引数の誤り)。結果は stdout に出す
//! (`run_in_background` の完了通知にそのまま載る)。

use crate::config::Config;
use crate::gates::ci::{self, Status};
use crate::{gh, repo};
use std::path::Path;
use std::time::{Duration, Instant};

pub const EXIT_OK: i32 = 0;
pub const EXIT_NG: i32 = 1;
pub const EXIT_UNKNOWN: i32 = 2;
pub const EXIT_PENDING: i32 = 8;

/// `--timeout` の既定(秒)。Bash の `run_in_background` の既定(30 分)より先に自分で終わる。
pub const DEFAULT_TIMEOUT_SECS: u64 = 1500;

const USAGE: &str = "usage: pr-checks-wait [<PR>…] [-R OWNER/REPO] [--timeout SECS]
  CI を待つ。赤 1 件で即 NG(exit 1)、required が全緑になったら即 OK(exit 0)。
  時間切れで pending のままなら exit 8、判定できなければ exit 2。
  <PR> を省くと現在のブランチの PR。--timeout の既定は 1500 秒。
  <PR> を複数渡すと、全部を並列に待つ(stack の全段を渡す)。どれかが赤なら、残りを待たずに NG(exit 1)。
  全部が OK のときだけ OK(exit 0)。最上段だけの緑を「全緑」と読まない(F78・#1661)。";

#[derive(Debug, PartialEq, Eq)]
struct Args {
    prs: Vec<String>,
    repo: Option<String>,
    timeout: u64,
    help: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        prs: Vec::new(),
        repo: None,
        timeout: DEFAULT_TIMEOUT_SECS,
        help: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or_else(|| format!("{name} に値がありません"))
        };
        match key {
            "-h" | "--help" => a.help = true,
            "-R" | "--repo" => a.repo = Some(value("-R")?),
            "--timeout" => {
                a.timeout = value("--timeout")?
                    .parse()
                    .map_err(|_| "--timeout は秒数(整数)で指定してください".to_string())?;
            }
            k if k.starts_with('-') => return Err(format!("不明なオプション: {k}")),
            _ => a.prs.push(arg.clone()),
        }
    }
    Ok(a)
}

fn join_names(names: &[String]) -> String {
    names.join(", ")
}

/// チェックが揃わない原因として最もありがちな、PR が base と衝突している場合の注記。
/// GitHub は自動マージが計算できない(`mergeable: CONFLICTING`)PR では `pull_request` の
/// CI を起動しない(stacked-pr スキル §4)ので、待っても CI は来ない。
fn conflict_hint(pr: &str, nwo: &str) -> String {
    match gh::pr_mergeable(pr, nwo).as_deref() {
        Some("CONFLICTING") => format!(
            "\nPR #{pr} は base と衝突(mergeable: CONFLICTING)しているため、CI が起動していません。\
             base に rebase して force-push してください(stacked-pr スキル §4)"
        ),
        _ => String::new(),
    }
}

/// 結果を (終了コード, 出力) にする。`cwd` は `-R` を省いたときのリポジトリ検出に使う。
pub fn execute(args: &[String], cwd: &Path, cfg: &Config) -> (i32, String) {
    let unknown = |msg: String| (EXIT_UNKNOWN, format!("UNKNOWN: {msg}"));
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => return unknown(format!("{e}\n{USAGE}")),
    };
    if a.help {
        return (EXIT_OK, USAGE.to_string());
    }
    let Some(nwo) = a.repo.clone().or_else(|| repo::owner_repo(cwd)) else {
        return unknown(
            "リポジトリを特定できません。-R OWNER/REPO を付けるか、GitHub の remote を持つ\
             リポジトリで実行してください"
                .to_string(),
        );
    };
    let prs: Vec<String> = if a.prs.is_empty() {
        match gh::current_pr_number(&nwo) {
            Some(pr) => vec![pr],
            None => {
                return unknown(format!(
                    "PR を特定できません。{nwo} の PR 番号を渡すか、PR のあるブランチで実行してください"
                ))
            }
        }
    } else {
        a.prs.clone()
    };
    if prs.len() == 1 {
        return wait_one(&a, &nwo, &prs[0], cwd, cfg, None);
    }
    wait_all(&a, &nwo, &prs, cwd, cfg)
}

/// 複数の PR を並列に待つ。どれかが赤になったら、旗を立てて残りを打ち切る(待つ側が、最上段だけの緑を全緑と読まないよう、
/// 全部の結果を並べる)。終了コードは、NG(1)> 判定不能(2)> 時間切れ(8)> OK(0)の優先。
fn wait_all(a: &Args, nwo: &str, prs: &[String], cwd: &Path, cfg: &Config) -> (i32, String) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let cancel = AtomicBool::new(false);
    let results: Vec<(i32, String)> = std::thread::scope(|scope| {
        let handles: Vec<_> = prs
            .iter()
            .map(|pr| {
                let cancel = &cancel;
                scope.spawn(move || {
                    let r = wait_one(a, nwo, pr, cwd, cfg, Some(cancel));
                    if r.0 == EXIT_NG {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    r
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or((
                    EXIT_UNKNOWN,
                    "UNKNOWN: 待ちの処理が異常終了しました".to_string(),
                ))
            })
            .collect()
    });
    let cancelled = cancel.load(Ordering::Relaxed);
    let code = [EXIT_NG, EXIT_UNKNOWN, EXIT_PENDING]
        .into_iter()
        .find(|c| results.iter().any(|(r, _)| r == c))
        .unwrap_or(EXIT_OK);
    let list = prs
        .iter()
        .zip(&results)
        .map(|(pr, (c, out))| {
            let head = out.lines().next().unwrap_or("");
            // 赤が出て打ち切られた PR は、待ちを途中で止めたので、時間切れの文言にしない。
            if cancelled && *c == EXIT_PENDING {
                format!("#{pr}: 中断(別の PR が赤)")
            } else {
                format!("#{pr}: {head}")
            }
        })
        .collect::<Vec<_>>();
    let title = match code {
        EXIT_OK => format!("OK: {} 本の PR がすべて通りました", prs.len()),
        EXIT_NG => format!("NG: {} 本の PR のうち赤があります", prs.len()),
        EXIT_PENDING => format!(
            "PENDING: {} 本の PR のうち、完了していないものがあります",
            prs.len()
        ),
        _ => format!(
            "UNKNOWN: {} 本の PR のうち、判定できないものがあります",
            prs.len()
        ),
    };
    let mut out = format!("{title}\n\n{}", list.join("\n"));
    // 詳細は、OK でない PR のものだけ並べる(OK の PR の詳細は、1 行目で足りる)。
    for (pr, (c, detail)) in prs.iter().zip(&results) {
        if *c != EXIT_OK && !(cancelled && *c == EXIT_PENDING) {
            out.push_str(&format!("\n\n--- #{pr} ---\n{detail}"));
        }
    }
    (code, out)
}

/// 待ちの途中経過の 1 行(`PR_GATE_PROGRESS_INTERVAL` ごとに標準エラーへ出す)。
///
/// `完了 n/m 件` は、`m` が「報告されたチェック + まだ現れていない required」、`n` がそのうち pending でないもの。
/// `bg-watch`(docs/agents/bg-watch.md)が、この `n/m` を進み具合として読む。
fn progress_line(pr: &str, s: &ci::WaitState, timeout: u64, pending: &[String]) -> String {
    let total = s.count + s.missing;
    let done = s.count.saturating_sub(s.pending);
    let elapsed = s.elapsed.as_secs();
    let mut line = format!(
        "progress: PR #{pr} — 完了 {done}/{total} 件、経過 {elapsed} 秒、上限まで {} 秒",
        timeout.saturating_sub(elapsed)
    );
    if !pending.is_empty() {
        line.push_str(&format!("、pending: {}", join_names(pending)));
    }
    line
}

/// 1 本の PR を待つ。`cancel` が立ったら、判定を待たずに打ち切る(複数の PR を並列に待つとき)。
fn wait_one(
    a: &Args,
    nwo: &str,
    pr: &str,
    cwd: &Path,
    cfg: &Config,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> (i32, String) {
    let unknown = |msg: String| (EXIT_UNKNOWN, format!("UNKNOWN: {msg}"));
    let (nwo, pr) = (nwo.to_string(), pr.to_string());
    let Some(base) = gh::pr_base(&pr, &nwo) else {
        return unknown(format!("PR {pr} の base ブランチを取得できません({nwo})"));
    };
    // -R で別のリポジトリを指すときは、手元の origin/HEAD は当てにならない。
    let default_base = if a.repo.is_some() {
        gh::default_branch(&nwo)
    } else {
        git_repository::default_branch(cwd).or_else(|| gh::default_branch(&nwo))
    };

    let started = Instant::now();
    // 途中経過は標準エラーへ出す。標準出力は、完了通知に載る結果の行だけに保つ。
    let last_progress = std::cell::Cell::new(started);
    let report = |s: &ci::WaitState| {
        if last_progress.get().elapsed() < cfg.progress_interval {
            return;
        }
        last_progress.set(Instant::now());
        let names = ci::pending_names(s.reported, &[]);
        eprintln!("{}", progress_line(&pr, s, a.timeout, &names));
    };
    let w = ci::wait_cancellable(
        cfg,
        &nwo,
        &pr,
        &base,
        default_base.as_deref(),
        Duration::from_secs(a.timeout),
        cancel,
        Some(&report),
    );
    let secs = started.elapsed().as_secs();
    let n = ci::reported_count(&w.reported);
    let still_running = ci::pending_names(&w.reported, &[]);
    let o = &w.outcome;
    match o.status {
        // required が 0 件のとき、Pass は「報告された件数が止まり、pending がない」だけの quiesce の
        // 結果である。待つ側が「全緑」と読み違えないよう、成功(exit 0)にせず判定不能にする(#1343)。
        // Stop の G_CI は同じ `ci::wait` を使うので、ここだけで分ける。
        Status::Pass if w.expected.is_empty() => unknown(format!(
            "PR #{pr} — required のチェックが 0 件です(base {base} にも既定ブランチにも ruleset の required が\
             ありません)。報告された {n} 件は pending がない状態で止まっていますが、required の全緑ではないので\
             成功とは読みません。`gh pr checks {pr}` で現在の状態を読んでください"
        )),
        Status::Pass => {
            let mut out = format!(
                "OK: PR #{pr} — 期待するチェックがすべて通りました({n} 件が報告済み、{secs} 秒)"
            );
            if !o.detail.is_empty() {
                out.push_str(&format!("\n{}", o.detail));
            }
            if !still_running.is_empty() {
                out.push_str(&format!(
                    "\nrequired でないチェックは待っていません(pending: {})",
                    join_names(&still_running)
                ));
            }
            (EXIT_OK, out)
        }
        Status::Failed => {
            let mut out = format!("NG: PR #{pr} — チェックが赤です({secs} 秒)\n\n");
            out.push_str(&ci::render_failed(&w.reported));
            if !still_running.is_empty() {
                out.push_str(&format!(
                    "\n\nまだ実行中(待たずに終えます): {}",
                    join_names(&still_running)
                ));
            }
            (EXIT_NG, out)
        }
        Status::Pending => {
            let waiting = ci::pending_names(&w.reported, &w.expected);
            (
                EXIT_PENDING,
                format!(
                    "PENDING: PR #{pr} — {} 秒待っても完了しません(pending: {})。\
                     もう一度待つか、`gh pr checks {pr} --required` で現在の状態を読んでください",
                    a.timeout,
                    join_names(&waiting)
                ),
            )
        }
        Status::Missing => unknown(format!(
            "PR #{pr} — 期待する required チェックが報告されていません: {}{} \
             (補足: base が既定ブランチでない stacked PR では、required の workflow が `on.pull_request.branches` を \
             既定ブランチだけに絞っていると起動しません。workflow の `branches` の絞りを確かめてください。直す先は、\
             その workflow のあるリポジトリです。他のチェックが 1 件も出ていない間は、出現待ちの上限でなく全体の時間切れまで\
             待つので、時間切れまで 1 件も出なかったときも、この文になります)",
            o.detail,
            conflict_hint(&pr, &nwo)
        )),
        Status::Empty => unknown(format!(
            "PR #{pr} — チェックが 1 件も報告されていません{}",
            conflict_hint(&pr, &nwo)
        )),
        Status::ApiFailure => unknown(format!(
            "required チェック集合の取得に失敗しました。\
             `gh api repos/{nwo}/rules/branches/{base}` で確認してください"
        )),
    }
}

/// bin の入口。
pub fn run(args: &[String]) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_default();
    let (code, out) = execute(args, &cwd, &Config::from_env());
    if code == EXIT_UNKNOWN && out.contains("usage:") {
        eprintln!("{out}");
    } else {
        println!("{out}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn progress_line_counts_done_over_reported_plus_missing() {
        let s = ci::WaitState {
            reported: "[]",
            count: 10,
            pending: 3,
            missing: 2,
            elapsed: Duration::from_secs(180),
        };
        assert_eq!(
            progress_line("12", &s, 1500, &v(&["build", "test"])),
            "progress: PR #12 — 完了 7/12 件、経過 180 秒、上限まで 1320 秒、pending: build, test"
        );
        let none = ci::WaitState {
            count: 0,
            pending: 0,
            missing: 2,
            ..s
        };
        assert_eq!(
            progress_line("12", &none, 100, &[]),
            "progress: PR #12 — 完了 0/2 件、経過 180 秒、上限まで 0 秒"
        );
    }

    #[test]
    fn parses_forms() {
        let a = parse(&v(&["12", "-R", "o/r", "--timeout", "30"])).unwrap();
        assert_eq!(
            (a.prs.as_slice(), a.repo.as_deref(), a.timeout),
            (&["12".to_string()][..], Some("o/r"), 30)
        );
        let a = parse(&v(&["--repo=o/r", "--timeout=5"])).unwrap();
        assert_eq!(
            (a.prs.len(), a.repo.as_deref(), a.timeout),
            (0, Some("o/r"), 5)
        );
        // 複数の PR(stack の全段)を渡せる。
        let a = parse(&v(&["1841", "1842", "1843", "-R", "o/r"])).unwrap();
        assert_eq!(a.prs, v(&["1841", "1842", "1843"]));
        assert_eq!(parse(&[]).unwrap().timeout, DEFAULT_TIMEOUT_SECS);
        assert!(parse(&v(&["-h"])).unwrap().help);
    }

    #[test]
    fn rejects_bad_args() {
        assert!(parse(&v(&["--timeout", "x"])).is_err());
        assert!(parse(&v(&["--timeout"])).is_err());
        assert!(parse(&v(&["--watch"])).is_err());
    }
}
