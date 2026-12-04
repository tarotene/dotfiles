//! ja-polish — 日本語の文書を `llm` 経由で Gemini に書き直させる(docs/agents/ja-polish.md)。
//!
//! 使い方:
//!   ja-polish --stdin [--dry-run]               標準入力の本文を書き直して標準出力へ(報告は標準エラー)
//!   ja-polish [--dry-run] [--no-baseline] [--trace DIR] [--model NAME] FILE…
//!                                               ファイルをその場で書き直す。`--trace` は、`llm` への依頼と応答を
//!                                               DIR に 1 依頼 1 ファイルで書く(原因の調査用。既定では書かない)。
//!                                               `--model` は、この 1 回だけモデルを替える(環境変数
//!                                               `JA_POLISH_MODEL` より優先。環境変数の前置が sandbox-compound-guard に
//!                                               拒否されるときの代わり)
//!   ja-polish --issue|--pr SPEC [--check] FILE…  いまの Issue・PR の本文を基点にする(`gh issue edit` で本文を直す前に、
//!                                               触っていない項目を書き直さないため。SPEC は `owner/repo#N`・`#N`・`N`・URL)
//!   ja-polish carry --from REV:PATH FILE        改番で数字だけが変わった段落に、REV:PATH の段落の記録を引き継ぐ
//!                                               (`adr-number` の hook が呼ぶ。ADR-1387 D24)
//!   ja-polish --check [--no-baseline] FILE…|-   未通過の日本語の段落を一覧する(あれば終了コード 1)
//!   ja-polish --message …                       メール・メッセージの下書き用。文体規約に例文集を追加した基準で書き直す
//!                                               (--check も、メッセージの基準で通した段落だけを通過とみなす)
//!   ja-polish stop-gate                         Stop hook: 標準入力の Stop の入力を読み、通していない
//!                                               文書があれば {"decision":"block"} を出す(常に終了コード 0)
//!   ja-polish bench LIST [--variants A,B,…]     固定の見本(LIST の `<commit>:<path>`)で、モデル × 思考量の
//!                                               組(`model` か `model@level`)ごとに時間と質を測り、表で出す。
//!                                               何も書き換えず、記録もしない(docs/agents/ja-polish.md)
//!
//! 書き直しは、基点(git なら origin の既定ブランチとの merge-base)にない段落、つまり追加・
//! 変更した段落だけが対象。基点が取れないときは文書全体が対象だが、一度通した段落は記録で
//! 分かるので書き換えない。通せなかった段落は元のまま残し(素通し)、理由を報告する。
//! 終了コードは、素通しがあっても 0(止めない設計。後から知らせる経路は gate イベント)。

use ja_polish::app::{self, Env, Kind};
use ja_polish::llm::LlmCli;
use ja_polish::textlint::{Fixer, NoFixer, Textlint};
use ja_polish::{baseline, bench, config, polish, records};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "使い方:
  ja-polish --stdin [--dry-run]
  ja-polish [--dry-run] [--no-baseline] [--trace DIR] [--model NAME] FILE…
  ja-polish --check [--no-baseline] FILE…|-
  ja-polish --issue|--pr SPEC [--check] FILE…   (いまの Issue・PR の本文を基点にする。SPEC は owner/repo#N・#N・N・URL)
  ja-polish carry --from REV:PATH FILE   (改番で数字だけが変わった段落に、REV:PATH の記録を引き継ぐ)
  ja-polish --message …   (メール・メッセージの下書き。例文集つきの基準。上のどの形にも付けられる)
  ja-polish stop-gate   (Stop hook。標準入力の JSON を読む)
  ja-polish bench LIST [--variants model[@level],…]   (固定の見本で測る。書き換えない)";

#[derive(Default)]
struct Opts {
    stdin: bool,
    check: bool,
    dry_run: bool,
    no_baseline: bool,
    /// `--issue <対象>`・`--pr <対象>`: いまの本文を `gh` で引いて、基点にする(`noun`, `spec`)。
    remote: Option<(&'static str, String)>,
    /// `--trace <dir>`: 依頼と応答を、この置き場に 1 依頼 1 ファイルで書く(`llm::TRACE_ENV` と同じ)。
    trace: Option<String>,
    /// `--model <名前>`: この 1 回だけ使うモデル(環境変数 `JA_POLISH_MODEL` より優先)。
    model: Option<String>,
    message: bool,
    inputs: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--stdin" => o.stdin = true,
            "--check" => o.check = true,
            "--dry-run" => o.dry_run = true,
            "--no-baseline" => o.no_baseline = true,
            "--issue" | "--pr" => {
                let noun = if a == "--issue" { "issue" } else { "pr" };
                match it.next() {
                    Some(v) if !v.trim().is_empty() && !v.starts_with("--") => {
                        if o.remote.is_some() {
                            return Err(
                                "--issue と --pr は、どちらか 1 つだけ指定できます".to_string()
                            );
                        }
                        o.remote = Some((noun, v.clone()));
                    }
                    _ => {
                        return Err(format!(
                            "{a} には、対象(owner/repo#N・#N・N・URL)を渡してください"
                        ))
                    }
                }
            }
            "--trace" => match it.next() {
                Some(d) if !d.is_empty() && !d.starts_with("--") => o.trace = Some(d.clone()),
                _ => return Err("--trace には、記録を書く置き場を渡してください".to_string()),
            },
            "--model" => match it.next() {
                Some(m) if !m.trim().is_empty() && !m.starts_with("--") => {
                    o.model = Some(m.clone());
                }
                _ => return Err("--model には、モデルの名前を渡してください".to_string()),
            },
            "--message" => o.message = true,
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with("--trace=") && s.len() > "--trace=".len() => {
                o.trace = Some(s["--trace=".len()..].to_string());
            }
            s if s.starts_with("--model=") && !s["--model=".len()..].trim().is_empty() => {
                o.model = Some(s["--model=".len()..].to_string());
            }
            s if s.starts_with("--") => return Err(format!("未知の引数です: {s}")),
            s => o.inputs.push(s.to_string()),
        }
    }
    if o.stdin && (o.check || !o.inputs.is_empty()) {
        return Err("--stdin はほかの引数と一緒に使えません".to_string());
    }
    if !o.stdin && o.inputs.is_empty() {
        return Err("ファイルか --stdin を指定してください".to_string());
    }
    if o.remote.is_some() && (o.stdin || o.no_baseline) {
        return Err("--issue・--pr は、--stdin・--no-baseline と一緒に使えません".to_string());
    }
    Ok(o)
}

const STOP_SPEC: agent_session::entry::StopSpec = agent_session::entry::StopSpec {
    name: "ja-polish",
    agents: &[agent_session::Agent::Claude, agent_session::Agent::Codex],
    reentry: ja_polish::stop::REENTRY,
};

fn read_stdin() -> std::io::Result<String> {
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("stop-gate") {
        // hook: 判定不能・入力が読めないときは何も出さず通す。
        return agent_session::entry::run_stop(&STOP_SPEC, ja_polish::stop::hook);
    }
    if args.first().map(String::as_str) == Some("bench") {
        return bench_command(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("carry") {
        return carry_command(&args[1..]);
    }
    let opts = match parse(&args) {
        Ok(o) => o,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("ja-polish: {msg}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    // 記録の置き場。ここで環境変数に写すのは、`llm` を呼ぶ層(`LlmCli`)が環境変数 1 本で決める形にして、
    // 呼び出し元(書き直し・bench)に引数を通さないため。
    if let Some(d) = &opts.trace {
        std::env::set_var(ja_polish::llm::TRACE_ENV, d);
    }

    let mut cfg = config::load().unwrap_or_default();
    // モデルの優先順位: `--model` > 環境変数 `JA_POLISH_MODEL` > 設定。
    if let Some(m) = opts.model.clone().or_else(|| {
        std::env::var("JA_POLISH_MODEL")
            .ok()
            .filter(|m| !m.trim().is_empty())
    }) {
        cfg.model = m;
    }
    let env = Env::from_environment(cfg);
    let kind = if opts.message {
        Kind::Message
    } else {
        Kind::Document
    };

    if opts.check {
        return check(&env, &opts);
    }

    // textlint の自動修正。設定で切ってあれば何も直さない。`textlint` コマンドがないときは、実行時に
    // 入力のまま返す(止めない)。
    let textlint = Textlint::from_config(&env.config);
    let fixer: &dyn Fixer = match &textlint {
        Some(t) => t,
        None => &NoFixer,
    };

    if opts.stdin {
        let text = match read_stdin() {
            Ok(t) => t,
            Err(e) => {
                eprintln!("ja-polish: 標準入力を読めません: {e}");
                return ExitCode::from(1);
            }
        };
        let result = app::run_polish(&env, &text, None, &LlmCli, fixer, opts.dry_run, kind);
        print!("{}", result.text);
        if !result.paras.is_empty() {
            eprint!("{}", app::report("標準入力", &result));
        }
        return ExitCode::SUCCESS;
    }

    let remote = match fetch_remote_baseline(&opts) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("ja-polish: {e}");
            return ExitCode::from(1);
        }
    };

    let mut failed = false;
    for input in &opts.inputs {
        let path = PathBuf::from(input);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("ja-polish: {input} を読めません: {e}");
                failed = true;
                continue;
            }
        };
        let base = if remote.is_some() {
            remote.clone()
        } else if opts.no_baseline {
            None
        } else {
            baseline::baseline_for(&path)
        };
        let result = app::run_polish(
            &env,
            &text,
            base.as_deref(),
            &LlmCli,
            fixer,
            opts.dry_run,
            kind,
        );
        if result.paras.is_empty() {
            println!("ja-polish: {input}: 書き直す日本語の段落はありません");
            continue;
        }
        if !opts.dry_run && result.text != text {
            if let Err(e) = std::fs::write(&path, &result.text) {
                eprintln!("ja-polish: {input} に書けません: {e}");
                failed = true;
                continue;
            }
        }
        print!("{}", app::report(input, &result));
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `--issue`・`--pr` で指定された、いまの本文(基点)。指定がなければ `None`。
fn fetch_remote_baseline(opts: &Opts) -> Result<Option<String>, String> {
    match &opts.remote {
        Some((noun, spec)) => ja_polish::gate::fetch_body(noun, spec).map(Some),
        None => Ok(None),
    }
}

/// `carry --from REV:PATH FILE`: 改番で数字だけが変わった段落に、REV:PATH の本文の記録を引き継ぐ(ADR-1387 D24)。
/// 数字だけの違いの組に限る。引き継いだ件数を出す。ja-polish を有効にしていない機体(設定なし)では何もしない。
fn carry_command(args: &[String]) -> ExitCode {
    let (mut from, mut file) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--from" => from = it.next().cloned(),
            s if s.starts_with("--") => {
                eprintln!("ja-polish carry: 未知の引数です: {s}\n{USAGE}");
                return ExitCode::from(2);
            }
            s if file.is_none() => file = Some(s.to_string()),
            _ => {
                eprintln!("ja-polish carry: ファイルは 1 つだけ指定してください\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(from), Some(file)) = (from, file) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if config::load().is_none() {
        return ExitCode::SUCCESS;
    }
    let Some(path) = records::records_path() else {
        return ExitCode::SUCCESS;
    };
    let old = match git_show(&from) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("ja-polish carry: {from} を読めません: {e}");
            return ExitCode::from(1);
        }
    };
    let new = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("ja-polish carry: {file} を読めません: {e}");
            return ExitCode::from(1);
        }
    };
    let known = records::load_polished(&path);
    let entries = ja_polish::carry::carried_entries(&old, &new, &known);
    if !entries.is_empty() {
        if let Err(e) = records::append(&path, &entries) {
            eprintln!("ja-polish carry: 記録を書けません({}): {e}", path.display());
            return ExitCode::from(1);
        }
    }
    println!(
        "ja-polish carry: {file}: 記録を引き継いだ段落 {}",
        entries.len()
    );
    ExitCode::SUCCESS
}

/// `bench` の引数: 一覧のファイルと、`--variants`(カンマ区切りの `model` か `model@level`)。
fn parse_bench(args: &[String]) -> Result<(String, Option<Vec<String>>), String> {
    let mut list = None;
    let mut variants = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--variants" => {
                let v = it.next().ok_or("--variants に値がありません")?;
                variants = Some(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                );
            }
            s if s.starts_with("--") => return Err(format!("未知の引数です: {s}")),
            s if list.is_none() => list = Some(s.to_string()),
            s => return Err(format!("見本の一覧は 1 つだけ指定してください: {s}")),
        }
    }
    let list = list.ok_or("見本の一覧のファイルを指定してください")?;
    if variants.as_ref().is_some_and(Vec::is_empty) {
        return Err("--variants が空です".to_string());
    }
    Ok((list, variants))
}

/// 既定の組: 今の設定のモデルを、思考量の指定なし・minimal・low で。予備のモデルは、指定なしで 1 つ。
fn default_variants(cfg: &config::Config) -> Vec<bench::Variant> {
    let mut v = vec![
        bench::Variant {
            model: cfg.model.clone(),
            thinking: cfg.thinking_level.clone(),
        },
        // 思考量の指定なし(モデルの既定)も、基準として毎回並べる。
        bench::Variant {
            model: cfg.model.clone(),
            thinking: None,
        },
        bench::Variant {
            model: cfg.model.clone(),
            thinking: Some("minimal".to_string()),
        },
        bench::Variant {
            model: cfg.model.clone(),
            thinking: Some("low".to_string()),
        },
    ];
    if let Some(fb) = &cfg.fallback_model {
        v.push(bench::Variant {
            model: fb.clone(),
            thinking: None,
        });
    }
    let mut seen = Vec::new();
    v.retain(|x| {
        let dup = seen.contains(x);
        if !dup {
            seen.push(x.clone());
        }
        !dup
    });
    v
}

fn git_show(spec: &str) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .args(["show", spec])
        .output()
        .map_err(|e| format!("git を起動できません: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn bench_command(args: &[String]) -> ExitCode {
    let (list_path, variants) = match parse_bench(args) {
        Ok(x) => x,
        Err(msg) => {
            eprintln!("ja-polish bench: {msg}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let cfg = config::load().unwrap_or_default();
    let list = match std::fs::read_to_string(&list_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("ja-polish bench: {list_path} を読めません: {e}");
            return ExitCode::from(1);
        }
    };
    let samples = match bench::load_samples(&list, &git_show) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ja-polish bench: {e}");
            return ExitCode::from(1);
        }
    };
    let style = match ja_polish::style::load() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ja-polish bench: {e}");
            return ExitCode::from(1);
        }
    };
    let variants: Vec<bench::Variant> = match variants {
        Some(v) => v.iter().map(|s| bench::Variant::parse(s)).collect(),
        None => default_variants(&cfg),
    };
    // 指摘数を数えるためだけに、textlint を使う。なければ「未計測」。
    let textlint = Textlint::from_config(&cfg);
    let counter: &dyn Fixer = match &textlint {
        Some(t) => t,
        None => &NoFixer,
    };

    eprintln!(
        "ja-polish bench: 見本 {} 本、組 {} 個を、順に測ります(1 組ごとに数十秒〜数分)",
        samples.len(),
        variants.len()
    );
    let mut rows = Vec::new();
    for (i, v) in variants.iter().enumerate() {
        eprintln!("[{}/{}] {} …", i + 1, variants.len(), v.label());
        let row = bench::measure(v, &cfg, &samples, &style, &LlmCli, counter);
        eprintln!(
            "[{}/{}] {}: {:.0} 秒、書き直し {} / 素通し {}",
            i + 1,
            variants.len(),
            row.label,
            row.secs,
            row.polished,
            row.skipped
        );
        rows.push(row);
    }
    print!("{}", bench::render_table(&rows, &samples));
    ExitCode::SUCCESS
}

fn check(env: &Env, opts: &Opts) -> ExitCode {
    let known = env
        .records_path
        .as_deref()
        .map(if opts.message {
            records::load_message
        } else {
            records::load
        })
        .unwrap_or_default();
    let remote = match fetch_remote_baseline(opts) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("ja-polish: {e}");
            return ExitCode::from(1);
        }
    };
    let mut any = false;
    for input in &opts.inputs {
        let (text, base) = if input == "-" {
            match read_stdin() {
                Ok(t) => (t, None),
                Err(e) => {
                    eprintln!("ja-polish: 標準入力を読めません: {e}");
                    return ExitCode::from(1);
                }
            }
        } else {
            let path = PathBuf::from(input);
            match std::fs::read_to_string(&path) {
                Ok(t) => {
                    let base = if remote.is_some() {
                        remote.clone()
                    } else if opts.no_baseline {
                        None
                    } else {
                        baseline::baseline_for(&path)
                    };
                    (t, base)
                }
                Err(e) => {
                    eprintln!("ja-polish: {input} を読めません: {e}");
                    return ExitCode::from(1);
                }
            }
        };
        for p in polish::pending(&text, base.as_deref(), &known) {
            any = true;
            let head: String = p.text.chars().take(40).collect();
            println!("未通過: {input} 段落 {}: {head}", p.index + 1);
        }
    }
    if any {
        ExitCode::from(1)
    } else {
        println!("未通過の日本語の段落はありません");
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_accepts_the_three_shapes() {
        assert!(parse(&v(&["--stdin"])).unwrap().stdin);
        let o = parse(&v(&["--dry-run", "--no-baseline", "a.md", "b.md"])).unwrap();
        assert!(o.dry_run && o.no_baseline);
        assert_eq!(o.inputs, vec!["a.md", "b.md"]);
        let o = parse(&v(&["--check", "-"])).unwrap();
        assert!(o.check && o.inputs == vec!["-"]);
    }

    #[test]
    fn parse_reads_model_as_a_value_flag() {
        let o = parse(&v(&["--model", "gemini-x", "a.md"])).unwrap();
        assert_eq!(o.model.as_deref(), Some("gemini-x"));
        assert_eq!(o.inputs, vec!["a.md".to_string()]);
        let o = parse(&v(&["--model=gemini-y", "a.md"])).unwrap();
        assert_eq!(o.model.as_deref(), Some("gemini-y"));
        assert!(parse(&v(&["a.md", "--model"])).is_err());
        assert!(parse(&v(&["--model", "--dry-run", "a.md"])).is_err());
        assert!(parse(&v(&["--model", " ", "a.md"])).is_err());
        assert!(parse(&v(&["--model=", "a.md"])).is_err());
    }

    #[test]
    fn parse_reads_trace_as_a_value_flag() {
        let o = parse(&v(&["--trace", "/t/dir", "a.md"])).unwrap();
        assert_eq!(o.trace.as_deref(), Some("/t/dir"));
        assert_eq!(o.inputs, vec!["a.md"], "置き場はファイルの一覧に入らない");
        let o = parse(&v(&["--trace=/t/dir", "a.md"])).unwrap();
        assert_eq!(o.trace.as_deref(), Some("/t/dir"));
        // 値がない・別のフラグが続く形は、誤りにする(ファイルを置き場と取り違えない)。
        assert!(parse(&v(&["a.md", "--trace"])).is_err());
        assert!(parse(&v(&["--trace", "--dry-run", "a.md"])).is_err());
        assert!(parse(&v(&["--trace=", "a.md"])).is_err());
    }

    #[test]
    fn parse_bench_reads_the_list_and_variants() {
        let (l, v) = parse_bench(&v(&["samples.txt"])).unwrap();
        assert_eq!((l.as_str(), v), ("samples.txt", None));
        let (_, v) = parse_bench(&v_(&["s.txt", "--variants", "a@low, b ,"])).unwrap();
        assert_eq!(v, Some(vec!["a@low".to_string(), "b".to_string()]));
        assert!(parse_bench(&v_(&[])).is_err());
        assert!(parse_bench(&v_(&["a", "b"])).is_err());
        assert!(parse_bench(&v_(&["a", "--variants"])).is_err());
        assert!(parse_bench(&v_(&["a", "--variants", ","])).is_err());
        assert!(parse_bench(&v_(&["a", "--nope"])).is_err());
    }

    fn v_(a: &[&str]) -> Vec<String> {
        v(a)
    }

    #[test]
    fn default_variants_are_unique_and_include_the_fallback() {
        let mut c = config::Config::default();
        let d = default_variants(&c);
        assert_eq!(
            d.iter().map(bench::Variant::label).collect::<Vec<_>>(),
            vec![
                "gemini-3.8-flash@low",
                "gemini-3.8-flash@既定",
                "gemini-3.8-flash@minimal",
                "gemini-4-argon@既定"
            ]
        );
        // 設定で既に minimal なら、同じ組を重ねない。
        c.thinking_level = Some("minimal".into());
        c.fallback_model = None;
        let d = default_variants(&c);
        assert_eq!(d.len(), 3, "minimal・既定・low");
    }

    #[test]
    fn parse_rejects_bad_combinations() {
        assert!(parse(&v(&[])).is_err());
        assert!(parse(&v(&["--stdin", "a.md"])).is_err());
        assert!(parse(&v(&["--bogus", "a.md"])).is_err());
        assert!(parse(&v(&["--stdin", "--check"])).is_err());
    }
}
