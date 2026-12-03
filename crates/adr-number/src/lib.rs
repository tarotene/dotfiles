//! `gh pr create` の直後に ADR-0000(起草中)を PR 番号へ自動改番する
//! PostToolUse hook(ADR-380、docs/agents/adr-numbering.md)。
//!
//! bash 版 `config/claude/hooks/adr-number.sh`(+ Codex adapter)の移植。
//!
//! 段 2(scripts/adr-number-check + CI required check)だけで採番衝突は既に
//! 構造的に不可能になっている。この hook は段 3 の利便性層に過ぎず、何も
//! deny しない — commit を跨いだフォローアップ push が必要な事実だけを
//! additionalContext で伝え、忘れても CI が red になって気づける。
//!
//! opt-in: 対象プロジェクトに `scripts/adr-number-check`(governance
//! テンプレートが播く bash 複製)がなければ何もしない。checker 自体は他
//! リポジトリに播かれる単一ソースなので bash のまま(Rust 化しない)で、
//! この hook は従来どおり対象プロジェクトのそれを子プロセスとして呼ぶ。
//!
//! 早期 exit: `docs/adr/0000-*.md` がなければ stdin を読まずに終わる
//! (プロジェクト dir が環境変数で分かるときだけ)。
//!
//! PR 番号は tool_response を読まず `gh pr view --json number,baseRefName`
//! で解決する(スキーマ非依存にして `--web`・ブラウザ作成でも効かせる)。

use agent_session::hook::jq_r_path;
use agent_session::hook::ToolCall;
use agent_session::Agent;
use agent_session::{HookEvent, Reply};
use command_inspection::command;
use command_inspection::command::gh_command_at;
use process_control::command_exists;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// プロジェクト dir を示す環境変数(bash 版: Claude は `CLAUDE_PROJECT_DIR`、
/// Codex adapter は `CODEX_PROJECT_DIR`)。
fn project_env_var(agent: Agent) -> &'static str {
    match agent {
        Agent::Codex => "CODEX_PROJECT_DIR",
        // agy はプロジェクトの dir を環境変数で渡さない(未設定なら、入力の `cwd` に倒れる)。
        Agent::Antigravity => "ANTIGRAVITY_PROJECT_DIR",
        Agent::Claude | Agent::Copilot => "CLAUDE_PROJECT_DIR",
    }
}

fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// 適用対象か: 起草中 ADR(`docs/adr/0000-*.md`)があり、かつプロジェクトが
/// 自前の `scripts/adr-number-check` を持つ(opt-in)。bash の `has_draft`。
pub fn has_draft(project: &Path) -> bool {
    if !is_executable(&project.join("scripts/adr-number-check")) {
        return false;
    }
    std::fs::read_dir(project.join("docs/adr"))
        .map(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.starts_with("0000-") && n.ends_with(".md")
            })
        })
        .unwrap_or(false)
}

/// 対象プロジェクト自身の `scripts/adr-number-check` を解決する。呼び出しの
/// たびに解決する。`ADR_NUMBER_CHECK_BIN` が set のときはテスト用の差し替えと
/// して最終決定扱い(実行できなければ `None`)。PATH 上の配備済みバイナリや
/// dotfiles source tree へのフォールバックは適用判定に使わない(使うと
/// ADR-380 方式でないリポジトリの `docs/adr/0000-template.md` まで改番する)。
pub fn resolve_adr_number_check(project: &Path) -> Option<PathBuf> {
    if let Some(bin) = std::env::var_os("ADR_NUMBER_CHECK_BIN").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(bin);
        return is_executable(&p).then_some(p);
    }
    let p = project.join("scripts/adr-number-check");
    is_executable(&p).then_some(p)
}

/// `gh pr create` がコマンド位置に 1 つでもあるか(bash の
/// `command_ran_pr_create`)。判定不能(unmatched quote 等)は偽。
pub fn command_ran_pr_create(cmd: &str) -> bool {
    command::parse(cmd)
        .map(|p| {
            !p.ranges(|t, i| gh_command_at(t, i, &["pr", "create"]).then_some(()))
                .is_empty()
        })
        .unwrap_or(false)
}

/// 改番したことを伝える文(additionalContext の中身)。`changed` は改番で書き換わり、
/// hook が stage まで済ませたファイル(#1072)。なければ従来の文のまま。
pub fn context_message(pr_number: &str, fix_out: &str, changed: &[String]) -> String {
    let mut msg = format!("ADR-0000 を PR #{pr_number} の番号へ改番しました({fix_out})。");
    if changed.is_empty() {
        msg.push_str("commit して push してください。");
    } else {
        msg.push_str(&format!(
            "書き換えたファイルは stage 済みです: {}。`git add` は不要です(旧パス `docs/adr/0000-…` は指定しない)。`git commit` して push してください。",
            changed.join(", ")
        ));
    }
    msg
}

/// `git status --porcelain` の 1 行を (行そのもの, 現在のパス) にする。リネームは新しい側。
fn status_entries(project: &Path) -> Vec<(String, String)> {
    git_repository::out(project, &["status", "--porcelain"])
        .unwrap_or_default()
        .lines()
        .filter(|l| l.len() > 3)
        .map(|l| {
            let path = l[3..].rsplit(" -> ").next().unwrap_or("").trim_matches('"');
            (l.to_string(), path.to_string())
        })
        .collect()
}

/// 改番の前後の `git status` を比べ、改番で増えた・変わったパスを stage して返す。
/// stage の状態をそろえるのは、リネームだけが stage 済みで書き換えが未 stage という
/// 割れ方を避けるため(#1072)。失敗しても改番そのものには影響させない。
fn stage_changed(project: &Path, before: &[(String, String)]) -> Vec<String> {
    let changed: Vec<String> = status_entries(project)
        .into_iter()
        .filter(|(line, _)| !before.iter().any(|(b, _)| b == line))
        .map(|(_, path)| path)
        .collect();
    if changed.is_empty() {
        return changed;
    }
    let mut args: Vec<&str> = vec!["add", "--"];
    args.extend(changed.iter().map(String::as_str));
    let ok = git_repository::ok(project, &args);
    if ok {
        changed
    } else {
        Vec::new()
    }
}

/// PostToolUse の additionalContext 出力(bash の `emit_context`、jq と同じ
/// バイト列・末尾改行込み)。
pub fn context_output(pr_number: &str, fix_out: &str, changed: &[String]) -> String {
    let msg = context_message(pr_number, fix_out, changed);
    // Claude と Codex は同じ形。描画は `Reply::render` が持つ。
    Reply::context(msg).render(Agent::Claude, HookEvent::PostToolUse)
}

/// `$(...)` と同じく末尾の改行を除去する。
fn strip_trailing_newlines(mut s: String) -> String {
    while s.ends_with('\n') {
        s.pop();
    }
    s
}

/// `gh pr view --json number,baseRefName --jq '"\(.number) \(.baseRefName)"'`
/// の結果を (番号, base) に割る(bash: `read -r pr_number pr_base`)。
fn pr_info(project: &Path) -> Option<(String, Option<String>)> {
    let out = Command::new("gh")
        .args([
            "pr",
            "view",
            "--json",
            "number,baseRefName",
            "--jq",
            r#""\(.number) \(.baseRefName)""#,
        ])
        .current_dir(project)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    // `read -r` は最初の行だけを読み、空白(IFS)で 2 語に割る。
    let line = s.lines().next().unwrap_or("");
    let mut it = line.split_whitespace();
    let number = it.next()?.to_string();
    let rest: Vec<&str> = it.collect();
    let base = (!rest.is_empty()).then(|| rest.join(" "));
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some((number, base))
}

/// checker を `--fix <PR>`(+ `--base origin/<base>`、#644)で呼び、stdout と
/// stderr を混ぜた出力を返す(bash の `2>&1`)。失敗(非 0)は `None`。
/// 混ぜ方を bash と揃えるため sh の `2>&1` に任せる(両 fd が同じ pipe)。
fn run_fix(project: &Path, checker: &Path, args: &[String]) -> Option<String> {
    let out = Command::new("sh")
        .arg("-c")
        .arg(r#"exec "$0" "$@" 2>&1"#)
        .arg(checker)
        .args(args)
        .current_dir(project)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(strip_trailing_newlines(
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

/// hook 本体。出力すべき JSON(あれば)を返す。stdin は必要になるまで読まない。
pub fn run(agent: Agent, stdin: &mut impl Read) -> Option<String> {
    resolve(agent, stdin)
        .map(|(pr_number, fix_out, changed)| context_output(&pr_number, &fix_out, &changed))
}

/// ルータ(`crates/hook-router`)向けの本体。改番したときだけ、その知らせを `Context` で返す。
/// 標準入力はルータがすでに読んでいるので、生の JSON を受ける。
pub fn hook(raw: &str) -> Option<agent_session::Outcome> {
    hook_for(Agent::Claude, raw)
}

/// Agent-aware entry point shared by both routers.
pub fn hook_for(agent: Agent, raw: &str) -> Option<agent_session::Outcome> {
    resolve(agent, &mut raw.as_bytes()).map(|(pr_number, fix_out, changed)| {
        agent_session::Outcome::Context(context_message(&pr_number, &fix_out, &changed))
    })
}

/// 改番したとき `(PR 番号, checker の出力, stage した変更パス)`。`run` と [`hook`] が共有する。
fn resolve(agent: Agent, stdin: &mut impl Read) -> Option<(String, String, Vec<String>)> {
    // 最安の早期 exit: プロジェクト dir が環境変数で分かっていれば、stdin を
    // 読む前に draft の有無だけ見て終わる。
    let env_project = std::env::var(project_env_var(agent))
        .ok()
        .filter(|s| !s.is_empty());
    if let Some(p) = &env_project {
        if !has_draft(Path::new(p)) {
            return None;
        }
    }

    let mut buf = String::new();
    stdin.read_to_string(&mut buf).ok()?;
    let call = ToolCall::parse(agent, &buf)?;
    let cmd = call.bash_command()?;

    let project = match env_project {
        Some(p) => p,
        None => jq_r_path(&call.raw, &["cwd"]).ok().flatten()?,
    };
    if project.is_empty() {
        return None;
    }
    let project = PathBuf::from(project);
    git_repository::toplevel(&project)?;

    if !has_draft(&project) || !command_ran_pr_create(&cmd) {
        return None;
    }
    let checker = resolve_adr_number_check(&project)?;
    if !command_exists("gh") {
        return None;
    }
    let (pr_number, pr_base) = pr_info(&project)?;
    let mut fix_args = vec!["--fix".to_string(), pr_number.clone()];
    if let Some(b) = pr_base {
        fix_args.push("--base".into());
        fix_args.push(format!("origin/{b}"));
    }
    let before = status_entries(&project);
    let fix_out = run_fix(&project, &checker, &fix_args)?;
    let mut changed = stage_changed(&project, &before);
    // 改番の後始末(どちらも、できなくても改番そのものには影響させない)。
    carry_polish_records(&project);
    if let Some(index) = refresh_docs_index(&project) {
        if !changed.contains(&index) {
            changed.push(index);
        }
    }
    Some((pr_number, fix_out, changed))
}

/// `git diff --cached -M --name-status -z` の出力から、文書の (改番の前のパス, 改番のあとのパス) を取り出す。
/// リネームは `R<類似度>\0旧\0新`、書き換えだけは `M\0パス`(新旧が同じ)。追加(`A`)・削除は組にならない。
fn doc_pairs(name_status_z: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut it = name_status_z.split('\0');
    while let Some(status) = it.next() {
        let is_doc = |p: &str| {
            Path::new(p)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e, "md" | "markdown" | "txt"))
        };
        match status.chars().next() {
            Some('R') | Some('C') => {
                if let (Some(old), Some(new)) = (it.next(), it.next()) {
                    if is_doc(new) {
                        out.push((old.to_string(), new.to_string()));
                    }
                }
            }
            Some('M') => {
                if let Some(p) = it.next() {
                    if is_doc(p) {
                        out.push((p.to_string(), p.to_string()));
                    }
                }
            }
            Some(_) => {
                it.next();
            }
            None => {}
        }
    }
    out
}

/// 改番で書き換わった文書に、`ja-polish` の「通した」記録を引き継ぐ(ADR-1387 D24)。起草中の ADR は `ADR-0000` の
/// 仮番号のまま `ja-polish` を通すので、PR の番号へ書き換わると、意味が同じでも段落のハッシュが変わり、Stop の関所が
/// 通し直しを求めていた(F80・F90)。`ja-polish carry` が、数字だけが違う段落に限って記録を足す。`ja-polish` が
/// なければ(有効にしていない機体)何もしない。
fn carry_polish_records(project: &Path) {
    if !command_exists("ja-polish") {
        return;
    }
    let Some(status) = raw_name_status(project) else {
        return;
    };
    for (old, new) in doc_pairs(&status) {
        let _ = Command::new("ja-polish")
            .args(["carry", "--from", &format!("HEAD:{old}"), &new])
            .current_dir(project)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn raw_name_status(project: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["diff", "--cached", "-M", "--name-status", "-z"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 改番で ADR の題・番号が変わると、`docs/README.md` の索引の生成区間(`docs-index`)も変わる。`--fix` は索引の
/// `ADR-0000` の行の番号だけを書き換え、並び順は直さないので、そのまま push すると `docs-index` の鮮度検査が
/// 落ちる(F73)。生成し直して stage する。索引を持たない(または生成区間のない)リポジトリでは何もしない。
/// 書き換えたときだけ、`docs/README.md` を返す。
fn refresh_docs_index(project: &Path) -> Option<String> {
    let (current, rendered) = docs_index::expected(project).ok()?;
    if current == rendered {
        return None;
    }
    std::fs::write(project.join("docs/README.md"), rendered).ok()?;
    git_repository::ok(project, &["add", "--", "docs/README.md"])
        .then(|| "docs/README.md".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_docs_index_rewrites_and_stages_a_stale_index_only() {
        // F73: `--fix` は索引の番号を書き換えるだけで、並びや題は直さない。索引が古ければ生成し直して stage する。
        let dir = std::env::temp_dir().join(format!("adr-number-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs/adr")).unwrap();
        std::fs::write(
            dir.join("docs/README.md"),
            "# docs\n\n<!-- BEGIN GENERATED: docs-index adr -->\n<!-- END GENERATED -->\n<!-- BEGIN GENERATED: docs-index root -->\n<!-- END GENERATED -->\n<!-- BEGIN GENERATED: docs-index agents -->\n<!-- END GENERATED -->\n<!-- BEGIN GENERATED: docs-index claude -->\n<!-- END GENERATED -->\n",
        )
        .unwrap();
        std::fs::write(dir.join("docs/adr/0101-x.md"), "# ADR-0101 — 題の決定\n").unwrap();
        assert!(git_repository::ok(&dir, &["init", "-q"]));
        assert_eq!(
            refresh_docs_index(&dir).as_deref(),
            Some("docs/README.md"),
            "古い索引は書き直す"
        );
        let readme = std::fs::read_to_string(dir.join("docs/README.md")).unwrap();
        assert!(readme.contains("ADR-0101"), "{readme}");
        let staged = git_repository::out(&dir, &["diff", "--cached", "--name-only"]).unwrap();
        assert_eq!(staged, "docs/README.md");
        assert!(refresh_docs_index(&dir).is_none(), "最新なら何もしない");
        // 索引のないリポジトリでは何もしない。
        let bare = dir.join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(refresh_docs_index(&bare).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doc_pairs_reads_renames_and_modifications_of_documents_only() {
        let z = "R100\0docs/adr/0000-x.md\0docs/adr/1729-x.md\0M\0docs/README.md\0M\0src/lib.rs\0A\0docs/new.md\0D\0docs/gone.md\0";
        assert_eq!(
            doc_pairs(z),
            vec![
                (
                    "docs/adr/0000-x.md".to_string(),
                    "docs/adr/1729-x.md".to_string()
                ),
                ("docs/README.md".to_string(), "docs/README.md".to_string()),
            ]
        );
        assert!(doc_pairs("").is_empty());
    }
}
