//! 投稿の関所(PreToolUse、hook-router の規則 `ja-polish-gate`)。
//!
//! 投稿・下書き・コミットメッセージの本文に、`ja-polish` を通していない日本語の段落が 1 つでも
//! あれば、呼び出しを実行前に拒否する。LLM は呼ばず、記録(`records.jsonl`)を引くだけなので、
//! ルータの持ち時間に収まる。
//!
//! 見る対象:
//! - `gh pr|issue create|edit|comment`、`gh pr review` の `--body` / `--body-file`
//! - `gh api` の `-f body=…` / `--input`(本文の取り出しは `github-command`)
//! - `git commit` の `-m` / `--message` / `-F` / `--file`
//! - MCP: Gmail の下書き・返信・送信(`body`、なければ `htmlBody`)、Slack の下書き・送信
//!   (`message` `text` `body` `content` `markdown`)、Claude Docs の作成・更新(文字列すべて)
//!
//! 通すもの:
//! - 設定ファイルがない機体(ja-polish を有効にしていない機体)
//! - 本文に `No-Attribution:` の行がある(本人の文の代理投稿。書き直しの対象外)
//! - 環境変数 `SKIP_JA_POLISH_GATE=1`(ja-polish が壊れたときの逃げ道)
//! - ja-polish が動けない間(直近 5 件の記録がすべて素通しで、最後が 1 時間以内。`records::unavailable`)。
//!   往復を求めても、結果は素通しで、書き直しは起きない。1 時間たつと元に戻り、次の 1 回が確かめになる
//! - 本文が取れない(コマンド置換の中身が不明、`--body-file` が読めない、未知の形の MCP 入力)。
//!   判定不能を拒否に変えない
//!
//! `ja-polish` が失敗して素通しにした段落は、記録に `skipped` で残るので、この関所は通す
//! (止めない設計。後から知らせる経路は gate イベント)。
//!
//! `git commit` では、commit される(staged の)日本語の文書も、Stop の関所と同じ判定で見る(`staged_docs_reason`、F79)。
//!
//! `gh issue edit` / `gh pr edit` の本文は、git の外なので基点がなく、既存の長い本文に 1 行追加するだけでも
//! 全段落の通過を求めていた。そこで、未通過の段落があるときだけ `gh <issue|pr> view --json body` で
//! いまの本文を引き、そこにある段落は通過済みとして数えない(文書ファイルの基点と同じ型、ADR-1387 D5)。
//! 引けないとき(認証・ネットワーク・番号の省略)は、基点なしの従来の判定のままにする。

use crate::{baseline, config, polish, records, snapshot, stop};
use agent_session::hook::ToolCall;
use agent_session::{Agent, Outcome};
use command_inspection::command::{first_deny, gh_command_at};
use command_inspection::shell::is_sep;
use github_command::gh::{has_heredoc, read_body_file, ApiBody, BodyFlags};
use process_control::output_with_timeout;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// いまの本文を引く時間の上限。ルータの持ち時間(10 秒)に収める。
const FETCH_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    GhBody,
    GhApi,
    GitCommit,
}

fn is_git_commit_at(t: &[String], i: usize) -> bool {
    if t[i].rsplit('/').next() != Some("git") {
        return false;
    }
    let mut j = i + 1;
    while j < t.len() {
        let a = t[j].as_str();
        if a == "-C" || a == "-c" {
            j += 2;
        } else if a.starts_with('-') {
            j += 1;
        } else {
            return a == "commit";
        }
    }
    false
}

fn is_target_at(tokens: &[String], i: usize) -> Option<Kind> {
    const BODY: &[&[&str]] = &[
        &["pr", "create"],
        &["pr", "edit"],
        &["pr", "comment"],
        &["pr", "review"],
        &["issue", "create"],
        &["issue", "edit"],
        &["issue", "comment"],
    ];
    if BODY.iter().any(|w| gh_command_at(tokens, i, w)) {
        return Some(Kind::GhBody);
    }
    if gh_command_at(tokens, i, &["api"]) {
        return Some(Kind::GhApi);
    }
    is_git_commit_at(tokens, i).then_some(Kind::GitCommit)
}

/// `git commit` の範囲から、メッセージ(`-m` / `--message` / `-F` / `--file`)を出現順に取る。
/// `-F -`(標準入力)と読めないファイルは取れない。
fn commit_messages(tokens: &[String]) -> Vec<String> {
    let n = tokens.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let t = tokens[i].as_str();
        match t {
            "-m" | "--message" if i + 1 < n => {
                out.push(tokens[i + 1].clone());
                i += 2;
                continue;
            }
            "-F" | "--file" if i + 1 < n => {
                if let Some(s) = read_body_file(&tokens[i + 1]) {
                    out.push(s);
                }
                i += 2;
                continue;
            }
            _ => {
                if let Some(v) = t.strip_prefix("--message=") {
                    out.push(v.to_string());
                } else if let Some(p) = t.strip_prefix("--file=") {
                    if let Some(s) = read_body_file(p) {
                        out.push(s);
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// 取れた本文の断片と、ヒアドキュメントの本体を、空行で区切って 1 つの文書にする。
///
/// 共有の `assemble_body_text`(`github-command`)を使わない理由は 2 つ:
/// - 断片どうしを空行で区切る。共有の関数は改行 1 つで繋ぐので、前後の断片と繋がって別の
///   段落になり、記録のハッシュと合わなくなる。
/// - インラインの `--body` が `$(` やバッククォートを含んでも判定する。共有の関数はそれを
///   「中身が不明」として `None` にする(署名の有無を見る検査には十分)が、ここは本文の中身を
///   判定する検査で、コマンド置換の文字列に日本語は含まれないので、誤って拒否することもない。
///
/// (`--body-file` の中身を「中身が不明」にしてしまう穴は、共有の関数の側で直した。)
fn join_parts(texts: &[String], has_hd: bool, heredoc_bodies: &str) -> Option<String> {
    let mut parts: Vec<String> = texts
        .iter()
        .map(|t| t.trim_end_matches('\n').to_string())
        .filter(|t| !t.trim().is_empty())
        .collect();
    if has_hd && !heredoc_bodies.trim().is_empty() {
        parts.push(heredoc_bodies.trim_end_matches('\n').to_string());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// 本人の文の代理投稿の印(共有の規範の `No-Attribution:`)。
fn is_proxy_post(text: &str) -> bool {
    text.lines()
        .any(|l| l.trim_start().starts_with("No-Attribution:"))
}

/// `gh issue edit` / `gh pr edit` の対象。いまの本文を引くのに使う。
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditTarget {
    /// `issue` か `pr`。
    noun: &'static str,
    /// 番号・URL・ブランチ名(`gh <noun> view` にそのまま渡せるもの)。
    target: String,
    /// `-R` / `--repo` の値。
    repo: Option<String>,
}

/// 値を次のトークンに取る `gh issue|pr edit` のフラグ。対象(位置引数)を探すとき、値を読み飛ばすのに使う。
const EDIT_VALUE_FLAGS: &[&str] = &[
    "-R",
    "--repo",
    "-b",
    "--body",
    "-F",
    "--body-file",
    "-t",
    "--title",
    "-a",
    "--add-assignee",
    "--remove-assignee",
    "-l",
    "--add-label",
    "--remove-label",
    "-m",
    "--milestone",
    "-p",
    "--add-project",
    "--remove-project",
    "-B",
    "--base",
    "-r",
    "--add-reviewer",
    "--remove-reviewer",
];

/// 範囲のトークン(先頭が `gh`)が `gh issue|pr edit` なら、その対象。番号を省いた形(現在のブランチの PR)や、
/// 対象が読めない形は `None`(基点なしの判定のままにする)。
fn edit_target(tokens: &[String]) -> Option<EditTarget> {
    let noun = match (tokens.get(1)?.as_str(), tokens.get(2)?.as_str()) {
        ("issue", "edit") => "issue",
        ("pr", "edit") => "pr",
        _ => return None,
    };
    let mut target = None;
    let mut repo = None;
    let mut i = 3;
    while i < tokens.len() && !is_sep(&tokens[i]) {
        let t = tokens[i].as_str();
        if let Some(v) = t.strip_prefix("--repo=") {
            repo = Some(v.to_string());
        } else if EDIT_VALUE_FLAGS.contains(&t) {
            if matches!(t, "-R" | "--repo") {
                repo = tokens.get(i + 1).cloned();
            }
            i += 1;
        } else if !t.starts_with('-') && target.is_none() {
            target = Some(t.to_string());
        }
        i += 1;
    }
    Some(EditTarget {
        noun,
        target: target?,
        repo,
    })
}

/// いまの本文を `gh <noun> view` で引く。引けなければ `None`(認証・ネットワーク・時間切れを区別しない)。
/// CRLF は LF にそろえる(段落の記録は LF で数えている)。
fn fetch_current_body(t: &EditTarget) -> Option<String> {
    fetch_body_within(t, FETCH_TIMEOUT)
}

fn fetch_body_within(t: &EditTarget, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new("gh");
    cmd.args([t.noun, "view", &t.target, "--json", "body", "--jq", ".body"]);
    if let Some(r) = &t.repo {
        cmd.args(["-R", r]);
    }
    let (status, out) = output_with_timeout(&mut cmd, timeout, None)?;
    status
        .success()
        .then(|| String::from_utf8_lossy(&out).replace("\r\n", "\n"))
}

/// `ja-polish --issue|--pr` が基点にする、いまの本文を引く。`spec` は `owner/repo#N`・`#N`・`N`・URL。
/// 関所と同じ取り方(`gh <noun> view --json body`)で、CLI は時間の余裕がある(ルータの持ち時間に縛られない)ので
/// 上限を長くする。引けないときは、理由を返す(黙って基点なしにしない: 本人が基点を求めている)。
pub fn fetch_body(noun: &'static str, spec: &str) -> Result<String, String> {
    let (repo, target) = parse_target(spec)?;
    fetch_body_within(
        &EditTarget {
            noun,
            target,
            repo,
        },
        Duration::from_secs(30),
    )
    .ok_or_else(|| {
        format!("`gh {noun} view {spec}` で本文を取得できません(認証・ネットワーク・番号を確かめてください)")
    })
}

/// `owner/repo#N` → (`owner/repo`, `N`)、`#N`・`N` → (なし, `N`)、URL はそのまま `gh` に渡す。
fn parse_target(spec: &str) -> Result<(Option<String>, String), String> {
    let spec = spec.trim();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if spec.starts_with("https://") || spec.starts_with("http://") {
        return Ok((None, spec.to_string()));
    }
    if let Some((repo, n)) = spec.rsplit_once('#') {
        if digits(n) {
            return Ok(((!repo.is_empty()).then(|| repo.to_string()), n.to_string()));
        }
    }
    if digits(spec) {
        return Ok((None, spec.to_string()));
    }
    Err(format!(
        "対象の形が読めません: {spec}(`owner/repo#N`・`#N`・`N`・URL のどれか)"
    ))
}

/// 本文に、通していない日本語の段落があれば、拒否の理由。`baseline` は、すでにある本文(編集の前)。`message` は、
/// メール・Slack の下書きの本文か(メッセージの基準で通した段落だけを通過とみなす。`known` は、その基準の記録)。
fn judge(
    what: &str,
    text: &str,
    known: &HashSet<String>,
    baseline: Option<&str>,
    message: bool,
) -> Option<String> {
    if is_proxy_post(text) {
        return None;
    }
    let pending = polish::pending(text, baseline, known);
    if pending.is_empty() {
        return None;
    }
    let head: String = pending[0].text.chars().take(40).collect();
    let (basis, command) = if message {
        (
            "メール・メッセージの基準(例文集つき)で",
            "ja-polish --message <そのファイル>",
        )
    } else {
        ("", "ja-polish <そのファイル>")
    };
    // 既存の Issue・PR の本文を直すときは、いまの本文を基点にすると、触っていない項目を書き直さずに済む(F64・F65・F76)。
    let existing = if what.contains("GitHub") {
        "既存の Issue・PR の本文を直すときは、`ja-polish --issue <owner/repo#N> <そのファイル>`(PR は `--pr`)で、いまの本文を基点にすると、触っていない項目を書き直さずに済みます。"
    } else {
        ""
    };
    Some(format!(
        "[ja-polish] {what}に、{basis}書き直しを通していない日本語の段落が {n} 個あります(最初の段落: 「{head}」)。\
本文を scratchpad のファイルに書き、`{command}` で書き直してから、直したファイルの内容を使ってください。{existing}\
`ja-polish` は単体で呼びます(`<`・`>` のリダイレクトや `$(…)` を追加すると sandbox の中に残ってキーに届きません)。\
出力の差分を読み、意味がずれていたら、直したファイルを手で直さず、下書きを直して通し直します(記録は段落の中身で照合します)。\
`ja-polish` が通せなかった段落は素通しとして記録されるので、この検査は通ります。\
本人の文をそのまま代理投稿するときは、本文に `No-Attribution: <理由>` を書いてください。\
設計: docs/agents/ja-polish.md",
        n = pending.len(),
    ))
}

/// Bash のコマンド文字列を判定する。`gh issue|pr edit` は、いまの本文を基点にする。
pub fn decide_bash(cmd: &str, known: &HashSet<String>) -> Option<String> {
    decide_bash_with(cmd, known, &fetch_current_body)
}

/// [`decide_bash`] の、いまの本文の取り方を差し替えられる版(テスト用)。
fn decide_bash_with(
    cmd: &str,
    known: &HashSet<String>,
    fetch: &dyn Fn(&EditTarget) -> Option<String>,
) -> Option<String> {
    first_deny(cmd, is_target_at, |r| {
        let (what, text) = match r.kind {
            Kind::GhBody => (
                "GitHub への投稿の本文",
                join_parts(
                    &BodyFlags::scan(r.tokens).texts,
                    has_heredoc(r.tokens),
                    r.heredoc_bodies,
                )?,
            ),
            Kind::GhApi => (
                "GitHub への投稿の本文",
                join_parts(
                    &ApiBody::scan(r.tokens).texts,
                    has_heredoc(r.tokens),
                    r.heredoc_bodies,
                )?,
            ),
            Kind::GitCommit => (
                "コミットメッセージ",
                join_parts(
                    &commit_messages(r.tokens),
                    has_heredoc(r.tokens),
                    r.heredoc_bodies,
                )?,
            ),
        };
        let reason = judge(what, &text, known, None, false)?;
        // 未通過の段落があるときだけ、いまの本文を引いて、すでにある段落を数えから除外する(通信は拒否の前の 1 回だけ)。
        if r.kind == Kind::GhBody {
            if let Some(base) = edit_target(r.tokens).and_then(|t| fetch(&t)) {
                return judge(what, &text, known, Some(&base), false);
            }
        }
        Some(reason)
    })
}

fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
}

fn str_field<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// MCP ツールの入力から、人が読む本文を取り出す。対象のツールでない・取れないなら `None`。
/// 呼び出しの本文を、(何の本文か, 本文)で返す。ほかの crate(hook-router など)が使う正本。
pub fn mcp_text(tool: &str, input: &Value) -> Option<(&'static str, String)> {
    mcp_draft(tool, input).map(|(what, text, _)| (what, text))
}

/// [`mcp_text`] に、メール・Slack の下書きか(メッセージの基準で通した段落だけを通過とみなす)を追加したもの。
fn mcp_draft(tool: &str, input: &Value) -> Option<(&'static str, String, bool)> {
    let suffix_is = |names: &[&str]| names.iter().any(|n| tool.ends_with(&format!("__{n}")));
    if tool.contains("Gmail")
        && suffix_is(&[
            "create_draft",
            "update_draft",
            "reply",
            "send_message",
            "forward",
        ])
    {
        let body = str_field(input, "body").or_else(|| str_field(input, "htmlBody"))?;
        return Some(("メールの本文", body.to_string(), true));
    }
    if (tool.contains("Slack") || tool.contains("slack"))
        && (tool.contains("draft")
            || suffix_is(&[
                "send_message",
                "reply",
                "schedule_message",
                "post_message",
                "slack_send_message",
                "slack_reply",
                "slack_schedule_message",
                "slack_post_message",
            ]))
    {
        let parts: Vec<&str> = ["message", "text", "body", "content", "markdown"]
            .iter()
            .filter_map(|k| str_field(input, k))
            .collect();
        return (!parts.is_empty()).then(|| ("Slack の本文", parts.join("\n\n"), true));
    }
    if tool.contains("Claude_Docs") && suffix_is(&["create", "update", "batch"]) {
        let mut all = Vec::new();
        collect_strings(input, &mut all);
        return (!all.is_empty()).then(|| ("Claude Docs の本文", all.join("\n\n"), false));
    }
    None
}

/// 1 回に見る staged の文書の数の上限(Stop の関所と同じ。ルータの持ち時間に収める)。
const MAX_STAGED_DOCS: usize = 40;

/// `git commit` を含むコマンドで、commit される(staged の)日本語の文書に、通していない段落があれば、拒否の理由。
/// 文書は index の内容で判定し、基点・記録・見ない場所([`stop::excluded`])は Stop の関所と同じ。`-a` で後から
/// 加わる変更は見ない(その分は Stop の関所が見る)。git が使えない・リポジトリの外では `None`(判定不能を拒否にしない)。
pub fn staged_docs_reason(cmd: &str, cwd: &Path, known: &HashSet<String>) -> Option<String> {
    first_deny(cmd, is_target_at, |r| {
        (r.kind == Kind::GitCommit).then(String::new)
    })?;
    let git = |args: &[&str]| -> Option<Vec<u8>> {
        let mut c = Command::new("git");
        c.arg("-C").arg(cwd).args(args);
        let (status, out) = output_with_timeout(&mut c, FETCH_TIMEOUT, None)?;
        status.success().then_some(out)
    };
    let top = PathBuf::from(
        String::from_utf8_lossy(&git(&["rev-parse", "--show-toplevel"])?)
            .trim()
            .to_string(),
    );
    let names = git(&["diff", "--cached", "--name-only", "-z", "--diff-filter=AMR"])?;
    let mut found: Vec<(String, usize, String)> = Vec::new();
    for name in String::from_utf8_lossy(&names)
        .split('\0')
        .filter(|n| !n.is_empty())
        .take(MAX_STAGED_DOCS)
    {
        let abs = top.join(name);
        if !snapshot::is_doc(&abs) || stop::excluded(&abs) {
            continue;
        }
        let spec = format!(":{name}");
        let Some(blob) = git(&["show", &spec]) else {
            continue;
        };
        let text = String::from_utf8_lossy(&blob).replace("\r\n", "\n");
        let base = baseline::baseline_for(&abs);
        let pending = polish::pending(&text, base.as_deref(), known);
        if let Some(first) = pending.first() {
            found.push((
                name.to_string(),
                pending.len(),
                first.text.chars().take(40).collect(),
            ));
        }
    }
    if found.is_empty() {
        return None;
    }
    let mut msg = String::from(
        "[ja-polish] commit する日本語の文書に、書き直しを通していない段落があります(push のあとで気づくと、積んだ PR の下の段へ戻って commit を足し、上の段を rebase して force push し直すことになります):\n",
    );
    for (name, n, head) in &found {
        msg.push_str(&format!("- {name} ({n} 段落。最初: 「{head}」)\n"));
    }
    msg.push_str(
        "`ja-polish <ファイル>` で書き直し(出力の差分を読む)、`git add` し直してから commit してください。`ja-polish` は単体で呼びます。\
いま通さない文書は、先頭の front matter に `ja-polish: skip` を宣言できます(書き直してはいけない文書だけ)。設計: docs/agents/ja-polish.md",
    );
    Some(msg)
}

/// MCP ツールの呼び出しを判定する。メール・Slack の下書きは、メッセージの基準で通した段落(`known_message`)だけを
/// 通過とみなす。文書の基準で通した段落(`known`)は、例文どおりの言い回しを保つ指示を受けていないので通さない。
pub fn decide_mcp(
    tool: &str,
    input: &Value,
    known: &HashSet<String>,
    known_message: &HashSet<String>,
) -> Option<String> {
    let (what, text, message) = mcp_draft(tool, input)?;
    judge(
        what,
        &text,
        if message { known_message } else { known },
        None,
        message,
    )
}

/// hook 本体(ルータの規則 `ja-polish-gate` が呼ぶ)。
pub fn hook(agent: Agent, raw: &str) -> Option<Outcome> {
    if agent_session::escape::JA_POLISH_GATE
        .active(None, None)
        .is_some()
    {
        return None;
    }
    // 設定ファイルのない機体は、ja-polish を有効にしていない。何も検査しない。
    config::load()?;
    // ja-polish が動けない間(直近の記録がすべて素通し)は、往復を求めても素通しが増えるだけなので、拒否しない。
    if records::unavailable_now() {
        return None;
    }
    let call = ToolCall::parse(agent, raw)?;
    let known = records::records_path()
        .map(|p| records::load(&p))
        .unwrap_or_default();
    let known_message = records::records_path()
        .map(|p| records::load_message(&p))
        .unwrap_or_default();

    let reason = if let Some(cmd) = call.bash_command() {
        decide_bash(&cmd, &known).or_else(|| {
            // `git commit` では、commit される文書(staged)も同じ判定で見る。push してから通していない段落に気づくと、
            // 積んだ PR の下の段へ戻って commit を足し、上の段を rebase して force push し直すことになる(F79)。
            let cwd = call
                .raw
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok())?;
            staged_docs_reason(&cmd, &cwd, &known)
        })
    } else if call.tool.starts_with("mcp__") {
        let key = match agent {
            Agent::Copilot => "toolArgs",
            Agent::Claude | Agent::Codex | Agent::Antigravity => "tool_input",
        };
        decide_mcp(&call.tool, call.raw.get(key)?, &known, &known_message)
    } else {
        None
    }?;
    Outcome::deny(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks;
    use serde_json::json;

    const JP: &str = "翻訳調の文章を直すことができる。";

    fn known(texts: &[&str]) -> HashSet<String> {
        texts.iter().map(|t| blocks::hash(t)).collect()
    }

    fn write(dir: &tempfile::TempDir, name: &str, body: &str) -> String {
        let p = dir.path().join(name);
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn gh_body_with_unpolished_japanese_is_denied_and_polished_passes() {
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", &format!("## 課題\n\n{JP}\n"));
        let cmd = format!("gh pr create -R o/r --title t --body-file {f}");
        let reason = decide_bash(&cmd, &HashSet::new()).expect("deny");
        assert!(
            reason.contains("GitHub への投稿の本文") && reason.contains("1 個"),
            "{reason}"
        );
        assert!(reason.contains("ja-polish <そのファイル>"));
        assert!(
            decide_bash(&cmd, &known(&[JP])).is_none(),
            "記録があれば通る"
        );
    }

    #[test]
    fn a_body_file_with_inline_code_is_still_judged() {
        // 上流の assemble_body_text は、バッククォートを含む本文を「判定不能」にして素通しにする。
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", &format!("{JP} `cargo test` を実行した。\n"));
        let cmd = format!("gh pr create --title t --body-file {f}");
        assert!(decide_bash(&cmd, &HashSet::new()).is_some());
    }

    fn git_in(dir: &std::path::Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }

    #[test]
    fn git_commit_also_judges_the_staged_documents() {
        // F79: commit する文書に未通過の段落があれば、commit の前に止める(push のあとで気づくと、積んだ PR の下の段へ戻る)。
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().canonicalize().unwrap();
        git_in(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("doc.md"), format!("{JP}\n")).unwrap();
        std::fs::create_dir_all(repo.join("tests/cmd/c.in")).unwrap();
        std::fs::write(repo.join("tests/cmd/c.in/plan.md"), format!("{JP}\n")).unwrap();
        std::fs::write(repo.join("code.rs"), "// 日本語のコメントです。\n").unwrap();
        git_in(
            &repo,
            &["add", "doc.md", "tests/cmd/c.in/plan.md", "code.rs"],
        );

        let commit = "git commit -m fix";
        let reason = staged_docs_reason(commit, &repo, &HashSet::new()).expect("deny");
        assert!(reason.contains("doc.md (1 段落"), "{reason}");
        assert!(
            !reason.contains("plan.md"),
            "見ない場所は数えない: {reason}"
        );
        assert!(
            !reason.contains("code.rs"),
            "文書の拡張子だけ見る: {reason}"
        );
        // 記録があれば通る。commit でないコマンドでは見ない。
        assert!(staged_docs_reason(commit, &repo, &known(&[JP])).is_none());
        assert!(staged_docs_reason("git status", &repo, &HashSet::new()).is_none());
        // git のリポジトリでない場所では、判定不能を拒否にしない。
        let outside = tempfile::tempdir().unwrap();
        assert!(staged_docs_reason(commit, outside.path(), &HashSet::new()).is_none());
    }

    #[test]
    fn english_only_and_headings_only_pass() {
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", "## 課題\n\nFix the bug.\n\nCloses #12\n");
        let cmd = format!("gh issue comment 3 --body-file {f}");
        assert!(decide_bash(&cmd, &HashSet::new()).is_none());
    }

    #[test]
    fn no_attribution_is_a_proxy_post_and_passes() {
        let dir = tempfile::tempdir().unwrap();
        let f = write(
            &dir,
            "b.md",
            &format!("{JP}\n\nNo-Attribution: 本人の文の代理投稿\n"),
        );
        let cmd = format!("gh pr comment 1 --body-file {f}");
        assert!(decide_bash(&cmd, &HashSet::new()).is_none());
    }

    #[test]
    fn undeterminable_bodies_pass() {
        // 本文がコマンド置換: 中身が分からない。
        assert!(decide_bash("gh pr comment 1 --body \"$(cat x.md)\"", &HashSet::new()).is_none());
        // 読めない --body-file。
        assert!(decide_bash(
            "gh pr comment 1 --body-file /nonexistent/x.md",
            &HashSet::new()
        )
        .is_none());
        // 本文フラグがない。
        assert!(decide_bash("gh pr view 1", &HashSet::new()).is_none());
        assert!(decide_bash("echo hello", &HashSet::new()).is_none());
    }

    #[test]
    fn inline_body_and_heredoc_are_judged() {
        let cmd = format!("gh pr comment 1 --body '{JP}'");
        assert!(decide_bash(&cmd, &HashSet::new()).is_some());
        let hd = format!("gh pr comment 1 --body \"$(cat <<'EOF'\n{JP}\nEOF\n)\"");
        assert!(decide_bash(&hd, &HashSet::new()).is_some());
        assert!(decide_bash(&hd, &known(&[JP])).is_none());
    }

    #[test]
    fn each_range_is_judged_independently() {
        let dir = tempfile::tempdir().unwrap();
        let a = write(&dir, "a.md", "Plain English body.\n");
        let b = write(&dir, "b.md", &format!("{JP}\n"));
        let cmd = format!("gh pr comment 1 --body-file {a} && gh pr comment 2 --body-file {b}");
        assert!(
            decide_bash(&cmd, &HashSet::new()).is_some(),
            "2 つ目が未通過"
        );
    }

    #[test]
    fn git_commit_messages_are_judged() {
        assert!(decide_bash(&format!("git commit -m '{JP}'"), &HashSet::new()).is_some());
        assert!(decide_bash("git commit -m 'fix: english only'", &HashSet::new()).is_none());
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "m.txt", &format!("feat: x\n\n{JP}\n"));
        assert!(decide_bash(&format!("git commit -F {f}"), &HashSet::new()).is_some());
        assert!(decide_bash(&format!("git commit -F {f}"), &known(&[JP])).is_none());
        // 複数の -m と --message=
        let cmd = format!("git commit -m 'subject' --message='{JP}'");
        assert!(decide_bash(&cmd, &HashSet::new()).is_some());
        // git -C <dir> commit も拾う。commit 以外は拾わない。
        assert!(decide_bash(&format!("git -C /x commit -m '{JP}'"), &HashSet::new()).is_some());
        assert!(decide_bash(&format!("git log --grep '{JP}'"), &HashSet::new()).is_none());
    }

    const OLD: &str = "承認済みの文を、そのまま残している。";
    const NEW: &str = "新しく足した行を、これから通す。";

    fn tokens(cmd: &str) -> Vec<String> {
        command_inspection::parse(cmd).unwrap().tokens
    }

    #[test]
    fn edit_target_reads_number_repo_and_skips_flag_values() {
        let t = |c: &str| edit_target(&tokens(c));
        assert_eq!(
            t("gh issue edit 12 -R o/r --body-file /x"),
            Some(EditTarget {
                noun: "issue",
                target: "12".into(),
                repo: Some("o/r".into())
            })
        );
        // 値フラグの値(数字でも)は、対象と読まない。
        assert_eq!(
            t("gh pr edit --title 5 --repo=o/r 34 --body-file /x"),
            Some(EditTarget {
                noun: "pr",
                target: "34".into(),
                repo: Some("o/r".into())
            })
        );
        // 番号を省いた形(現在のブランチの PR)・edit でない形は、基点なし。
        assert_eq!(t("gh pr edit --body-file /x"), None);
        assert_eq!(t("gh pr comment 3 --body-file /x"), None);
        // 次の文(`&&` の後)の位置引数は、対象と読まない。
        assert_eq!(t("gh issue edit --body-file /x && echo 7"), None);
    }

    #[test]
    fn edit_uses_the_current_body_as_the_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", &format!("{OLD}\n\n{NEW}\n"));
        let cmd = format!("gh issue edit 12 -R o/r --body-file {f}");
        let current = format!("{OLD}\n");
        let fetch = |t: &EditTarget| {
            assert_eq!((t.noun, t.target.as_str()), ("issue", "12"));
            Some(current.clone())
        };
        // 基点なしなら 2 段落が未通過、基点ありなら追加した 1 段落だけ。
        let none = decide_bash_with(&cmd, &HashSet::new(), &|_| None).expect("deny");
        assert!(none.contains("2 個"), "{none}");
        let with = decide_bash_with(&cmd, &HashSet::new(), &fetch).expect("deny");
        assert!(
            with.contains("1 個") && with.contains("新しく足した"),
            "{with}"
        );
        // 追加した段落を通していれば、既存の段落が未記録でも通る。
        assert!(decide_bash_with(&cmd, &known(&[NEW]), &fetch).is_none());
    }

    #[test]
    fn the_current_body_is_not_fetched_when_nothing_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", &format!("{NEW}\n"));
        let cmd = format!("gh issue edit 12 --body-file {f}");
        let boom = |_: &EditTarget| -> Option<String> { panic!("通信してはならない") };
        assert!(decide_bash_with(&cmd, &known(&[NEW]), &boom).is_none());
    }

    #[test]
    fn only_edit_takes_a_baseline() {
        // create・comment は、いまの本文を持たない。引かない。
        let dir = tempfile::tempdir().unwrap();
        let f = write(&dir, "b.md", &format!("{OLD}\n"));
        let boom = |_: &EditTarget| -> Option<String> { panic!("通信してはならない") };
        let cmd = format!("gh issue comment 12 --body-file {f}");
        assert!(decide_bash_with(&cmd, &HashSet::new(), &boom).is_some());
    }

    #[test]
    fn gh_api_body_is_judged() {
        let cmd = format!("gh api repos/o/r/issues/1/comments -f body='{JP}'");
        assert!(decide_bash(&cmd, &HashSet::new()).is_some());
        assert!(decide_bash("gh api repos/o/r/issues/1", &HashSet::new()).is_none());
    }

    #[test]
    fn gmail_draft_prefers_body_then_html_and_ignores_subject() {
        let t = "mcp__claude_ai_Gmail__create_draft";
        let denied = json!({"to": ["a@example.com"], "subject": JP, "body": JP});
        assert!(decide_mcp(t, &denied, &HashSet::new(), &HashSet::new()).is_some());
        // 件名だけが日本語(本文は英語): 件名は対象にしない。
        let subject_only = json!({"subject": JP, "body": "Hello."});
        assert!(decide_mcp(t, &subject_only, &HashSet::new(), &HashSet::new()).is_none());
        // body がなければ htmlBody。
        let html = json!({"htmlBody": format!("<p>{JP}</p>")});
        assert!(decide_mcp(t, &html, &HashSet::new(), &HashSet::new()).is_some());
        // メッセージの基準で通した記録があれば通る。文書の基準で通した記録だけでは通らず、理由に --message を案内する。
        assert!(decide_mcp(t, &denied, &HashSet::new(), &known(&[JP])).is_none());
        let reason = decide_mcp(t, &denied, &known(&[JP]), &HashSet::new()).expect("deny");
        assert!(
            reason.contains("例文集つき") && reason.contains("ja-polish --message <そのファイル>"),
            "{reason}"
        );
        // 検索など、対象でないツールは見ない。
        assert!(decide_mcp(
            "mcp__claude_ai_Gmail__search_threads",
            &json!({"query": JP}),
            &HashSet::new(),
            &HashSet::new()
        )
        .is_none());
    }

    #[test]
    fn slack_and_docs_are_judged() {
        let slack = json!({"channel": "C1", "message": JP});
        assert!(decide_mcp(
            "mcp__claude_ai_Slack__slack_send_message_draft",
            &slack,
            &HashSet::new(),
            &HashSet::new()
        )
        .is_some());
        // Slack の下書きも、メッセージの基準で通した記録だけを通す。
        assert!(decide_mcp(
            "mcp__claude_ai_Slack__slack_send_message_draft",
            &slack,
            &known(&[JP]),
            &HashSet::new()
        )
        .is_some());
        assert!(decide_mcp(
            "mcp__claude_ai_Slack__slack_send_message_draft",
            &slack,
            &HashSet::new(),
            &known(&[JP])
        )
        .is_none());
        assert!(decide_mcp(
            "mcp__claude_ai_Slack__slack_search_public",
            &slack,
            &HashSet::new(),
            &HashSet::new()
        )
        .is_none());
        let docs = json!({"object": "node", "payload": {"markdown": format!("# 題\n\n{JP}")}});
        assert!(decide_mcp(
            "mcp__claude_ai_Claude_Docs__create",
            &docs,
            &HashSet::new(),
            &HashSet::new()
        )
        .is_some());
        // Claude Docs は文書の基準で通した記録でよい。
        assert!(decide_mcp(
            "mcp__claude_ai_Claude_Docs__create",
            &docs,
            &known(&[JP]),
            &HashSet::new()
        )
        .is_none());
        assert!(decide_mcp(
            "mcp__claude_ai_Claude_Docs__read",
            &docs,
            &HashSet::new(),
            &HashSet::new()
        )
        .is_none());
    }
}
