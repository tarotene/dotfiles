//! sandbox-compound-guard — sandbox の外で動かす道具を、別のコマンドと連結した呼び出しを
//! PreToolUse で止め、「単体で呼ぶ」へ案内する判定(設計と根拠は
//! docs/agents/sandbox-compound-guard.md)。
//!
//! Claude Code の `sandbox.excludedCommands`(`gh *`・`git commit *`・`nix build *` など。正本は
//! `home/modules/claude.nix`)は、**呼び出し全体のコマンドが除外パターンに合わないと、全体が
//! sandbox の中に残る**。`gh auth status; echo "exit=$?"` は `gh` が認証できず HTTP 401、
//! `git add x && git commit` は署名が `No secret key`、`nix build … | tail` は `Read-only file
//! system` になる(2026-10-28、vega で実測。#1164)。文章の規範(`config/claude/CLAUDE.md`)は既に
//! あったが、1 セッションで 5 回以上破られた。この検査は、連結を実行前に止める。
//!
//! 検出はトークン単位(`command_inspection`)。クォートされた文字列は 1 トークンになるので、
//! `git commit -m "a; b"` や `echo "gh pr list | head"` には当たらない。heredoc の本文は見ない。
//! `for … do gh …; done` のような予約語の直後もコマンド位置として数える。`bash -c '<script>'`
//! の中身は見ない(それ自体が除外パターンに合わない 1 つのコマンドで、中で何を呼んでも
//! sandbox の中)。トークン化できないコマンドは判定不能として通す(fail-open)。
//!
//! 除外パターンは、実行時に `~/.config/agent-native/claude-permissions.json` の
//! `sandbox.excluded_commands`(home-manager が配備する、設定の正本の写し)から読む。
//! 一覧を持ち込まないので、除外の宣言を変えても、この検査の更新は不要。ファイルがない・
//! 読めない・空なら何も止めない(fail-open)。
//!
//! 文が 1 つの呼び出しでも、先頭の `VAR=value` や `env` を剥がすと除外パターンに当たるのに、
//! Claude Code が剥がす範囲(既知の安全な変数だけ。`SAFE_ENV`)では当たらないものは止める。
//! 前置が除外を打ち消し、`GIT_EDITOR=true git rebase --continue` が sandbox の中で動いて署名が
//! 失敗した(2026-11-05)。案内は「前置せず単体で呼ぶ」「常に必要な変数は設定の `env` に宣言する」。
//!
//! 文が 1 つでも、除外パターンに当たる文の引数にバッククォートか `$(` があると、呼び出し全体が
//! sandbox の中に残る(`git commit -m` の本文のバッククォートで署名が失敗した。2026-11-10 に
//! vega で、引用の種類と heredoc 形を含めて実測した)。これも止めて、`-F <ファイル>` へ案内する。
//!
//! 文が 1 つでも、除外パターンに当たる文に、出力のリダイレクト(`> file`・`>> file`・`2> file`・`>file`)が
//! あると、呼び出し全体が sandbox の中に残る(`gh issue view 1 > out.json` が HTTP 401 で失敗した。
//! 2026-11-18。F72)。向け先が `/dev/null` でも同じで(`gh api user --jq .login > /dev/null`・`2>/dev/null` も
//! HTTP 401。2026-11-20 に実測)、例外はない。これも止めて、道具側の出力の機能(`--jq`)か、結果を読んでから
//! Write で書く形へ案内する。
//!
//! 逃げ道: 連結が必要な正当な理由があるときは、コマンドに `SANDBOX_COMPOUND_GUARD_ALLOW=1` の語を
//! 追加する(呼び出し単位)。人が起動前に `SKIP_SANDBOX_COMPOUND_GUARD=1` を設定してもよい(セッション単位)。`dangerouslyDisableSandbox: true` の呼び出しは、sandbox の外で
//! 動くので止めない。Claude Code の sandbox にだけ当たる検査なので、他のエージェントは対象外。

use agent_session::escape::SANDBOX_COMPOUND_GUARD;
use agent_session::hook::{jq_r_path, ToolCall};
use agent_session::{Agent, Outcome};
use command_inspection::parse;
use command_inspection::shell::is_sep;
use std::path::{Path, PathBuf};

/// 除外パターンの一覧を差し替える環境変数(テスト用。値はファイルのパス)。
pub const SPEC_ENV: &str = "SANDBOX_COMPOUND_GUARD_SPEC";

/// 直後の語がコマンド位置になる予約語(`do gh pr list`、`! gh auth status` など)。
const TRANSPARENT: &[&str] = &[
    "do", "then", "else", "elif", "if", "while", "until", "!", "time", "exec", "{", "(",
];

/// 除外パターンの一覧の置き場所。
fn spec_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(SPEC_ENV).filter(|p| !p.is_empty()) {
        return Some(p.into());
    }
    let home = std::env::var_os("HOME")?;
    Some(Path::new(&home).join(".config/agent-native/claude-permissions.json"))
}

/// `sandbox.excluded_commands`。読めない・形が違うときは空(= 何も止めない)。
pub fn excluded_patterns() -> Vec<String> {
    spec_path().map_or_else(Vec::new, |path| excluded_patterns_at(&path))
}

/// `path` の `sandbox.excluded_commands`。読めない・形が違うときは空(= 何も止めない)。
pub fn excluded_patterns_at(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    patterns_from_json(&text)
}

fn patterns_from_json(text: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    v.pointer("/sandbox/excluded_commands")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Claude Code が、権限規則の照合の前に剥がす「既知の安全な環境変数」の前置。一覧は公開されて
/// いない。Claude Code 2.1.285 の実行ファイルにある集合を写した(取得 2026-11-05。同じ実行
/// ファイルは、この集合の外の前置を "an environment variable prefix outside the safe list" と
/// 呼ぶ)。文書は「`NODE_ENV=test npm test` は `Bash(npm test *)` に合うが、allow 規則は他の変数の
/// 前置を越えて合わない」と書く(Anthropic, "Configure permissions"、Wrappers の節)。この外の
/// 前置は、除外パターンの照合でも剥がされないと推論する(下の `prefix_defeats_exclusion`)。
const SAFE_ENV: &[&str] = &[
    "GOEXPERIMENT",
    "GOOS",
    "GOARCH",
    "CGO_ENABLED",
    "GO111MODULE",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "NODE_ENV",
    "PYTHONUNBUFFERED",
    "PYTHONDONTWRITEBYTECODE",
    "PYTEST_DISABLE_PLUGIN_AUTOLOAD",
    "PYTEST_DEBUG",
    "ANTHROPIC_API_KEY",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_TIME",
    "CHARSET",
    "TERM",
    "COLORTERM",
    "NO_COLOR",
    "FORCE_COLOR",
    "TZ",
    "LS_COLORS",
    "LSCOLORS",
    "GREP_COLOR",
    "GREP_COLORS",
    "GCC_COLORS",
    "TIME_STYLE",
    "BLOCK_SIZE",
    "BLOCKSIZE",
    "COLUMNS",
    "LINES",
    "CLICOLOR",
    "CLICOLOR_FORCE",
    "CI",
    "DEBIAN_FRONTEND",
    "GIT_TERMINAL_PROMPT",
];

/// `NAME=value` の NAME が、安全な変数か。
fn is_safe_assignment(w: &str) -> bool {
    w.split_once('=')
        .is_some_and(|(name, _)| SAFE_ENV.contains(&name))
}

/// 文の先頭から、パターンと突き合わせるコマンドの語を取り出す。予約語は常に読み飛ばす。
/// `strip_all` なら、先頭の `VAR=value` と `env` も読み飛ばす(実際に動くコマンドを見る)。
/// そうでなければ、Claude Code が照合の前に剥がす安全な変数の前置だけを読み飛ばす
/// (Claude Code が見るコマンドの形)。
fn command_words(statement: &[String], strip_all: bool) -> Vec<&str> {
    let mut words = statement.iter().map(String::as_str).peekable();
    while let Some(w) = words.peek() {
        let skip = TRANSPARENT.contains(w)
            || (is_assignment(w) && (strip_all || is_safe_assignment(w)))
            || (strip_all && *w == "env");
        if !skip {
            break;
        }
        words.next();
    }
    words.collect()
}

/// 1 つの文(区切りの間のトークン列)が、除外パターンに当たるか。
///
/// パターンは空白区切りの語。末尾が `*` なら、それより前の語が文の先頭と一致すれば当たる
/// (`gh *` は `gh pr list` に、`git commit *` は `git commit -m x` に当たる)。`*` で
/// 終わらないパターンは、文全体の完全一致。先頭の `VAR=value`、`env`、予約語は読み飛ばす。
fn statement_is_excluded(statement: &[String], patterns: &[String]) -> bool {
    words_match(&command_words(statement, true), patterns)
}

/// 先頭の前置を剥がせば除外パターンに当たるが、Claude Code が剥がす範囲(安全な変数だけ)では
/// 当たらない文か。前置のせいで、その呼び出しは sandbox の中に残る(`GIT_EDITOR=true git rebase
/// --continue` は署名が `No secret key` で失敗した)。単体の呼び出しでも起きる。
fn prefix_defeats_exclusion(statement: &[String], patterns: &[String]) -> bool {
    statement_is_excluded(statement, patterns)
        && !words_match(&command_words(statement, false), patterns)
}

fn words_match(words: &[&str], patterns: &[String]) -> bool {
    if words.is_empty() {
        return false;
    }
    patterns.iter().any(|pattern| {
        let want: Vec<&str> = pattern.split_whitespace().collect();
        match want.split_last() {
            Some((&"*", prefix)) => {
                !prefix.is_empty()
                    && words.len() >= prefix.len()
                    && words.iter().zip(prefix).all(|(w, p)| w == p)
            }
            Some(_) => words == want,
            None => false,
        }
    })
}

/// `NAME=value`(先頭が英字か `_` の名前 + `=`)。
fn is_assignment(w: &str) -> bool {
    let Some((name, _)) = w.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !name.as_bytes()[0].is_ascii_digit()
}

/// 区切りで分けた文の列。空の文は捨てる。
fn statements(tokens: &[String]) -> Vec<&[String]> {
    tokens
        .split(|t| is_sep(t))
        .filter(|s| !s.is_empty())
        .collect()
}

fn hint(tool: &str) -> String {
    format!(
        "`{tool}` は sandbox の外で動かす道具(sandbox.excludedCommands)ですが、別のコマンドと連結すると、\
呼び出し全体が除外パターンに合わず、sandbox の中に残ります(`gh` は HTTP 401、`git commit` は署名が \
`No secret key`、`nix` は `Read-only file system` で失敗します。#1164)。\
`;`・`&&`・`||`・`|`・ループ・改行で並べず、単体で呼んでください。\
出力の加工が必要なときは `gh … --jq` のように道具側の機能を使い、複数のコマンドは別々の Bash 呼び出しに分けます\
(プロジェクトのディレクトリと追加したディレクトリの中では、`cd <dir> &&` は不要です。シェルの cwd が呼び出しをまたいで保たれるからです。\
それらの外の worktree では cwd が呼び出しごとに戻るので、承認を得て `dangerouslyDisableSandbox` で `cd <dir> && …` と呼びます)。\
{how_to}",
        how_to = SANDBOX_COMPOUND_GUARD.how_to().unwrap_or_default()
    )
}

/// 前置の拒否文。`prefix` は、剥がされない前置の語(`GIT_EDITOR=true`、`env`)。
fn prefix_hint(tool: &str, prefix: &str) -> String {
    format!(
        "`{prefix}` の前置は、Claude Code が除外パターンの照合の前に剥がす範囲(既知の安全な変数だけ)の外です。\
`{tool}` は sandbox の外で動かす道具(sandbox.excludedCommands)ですが、前置があると呼び出し全体が除外パターンに\
合わず、sandbox の中に残ります(`git rebase` の署名は `No secret key`、`gh` は HTTP 401 で失敗します。#1164)。\
前置せず、単体で呼んでください。常に必要な変数は、前置でなく設定の `env` に宣言します\
(`dotfiles.claudePermissions.env`、docs/agents/agent-permissions.md。`GIT_EDITOR=true` は Claude Code が既に入れています)。\
`git -c core.editor=true rebase` のように `-c` で渡す形も、`git rebase *` に合わないので同じく sandbox の中に残ると考えられます(未実測)。\
{how_to}",
        how_to = SANDBOX_COMPOUND_GUARD.how_to().unwrap_or_default()
    )
}

/// 文のどこかに、バッククォートか `$(` があるか。引用の中でも、単引用符の中でも数える
/// (2026-11-10、vega で `gh api user` を使って実測: どちらの引用でも、`$(echo hi)` でも
/// `$(cat <<'EOF' …)` でも、呼び出し全体が sandbox の中に残り HTTP 401 になった。
/// `$VAR` と、二重引用符の中のバックスラッシュは、sandbox の外で動いた)。
/// 引用の外の `$(` は `(` で区切られ、直前のトークンが `$` で終わる。
fn has_substitution(statement: &[String]) -> bool {
    statement
        .iter()
        .any(|t| t.contains('`') || t.contains("$("))
        || statement
            .windows(2)
            .any(|w| w[0].ends_with('$') && w[1] == "(")
}

/// コマンド置換の拒否文。`tool` は除外対象のコマンドの語。
fn substitution_hint(tool: &str) -> String {
    format!(
        "`{tool}` は sandbox の外で動かす道具(sandbox.excludedCommands)ですが、引数の中にバッククォートか \
`$(` があると、呼び出し全体が除外パターンに合わず、sandbox の中に残ります(`git commit` は署名が \
`No secret key`、`gh` は HTTP 401 で失敗します。引用の中でも、`$(cat <<'EOF' …)` の形でも同じです。\
2026-11-10、vega で実測)。本文は Write でファイルにして `git commit -F <絶対パス>` や \
`gh … --body-file <絶対パス>` で渡し、パスや値は、コマンド置換でなく、先に読んだ文字列を直接書いてください。\
{how_to}",
        how_to = SANDBOX_COMPOUND_GUARD.how_to().unwrap_or_default()
    )
}

/// 出力のリダイレクトのトークンか: `>`・`>>`・`2>`・`>file`・`2>>file` の形。空白を含むトークンは、
/// クォートされた文章(`> 引用`)であってリダイレクトではない。
fn is_output_redirect(tok: &str) -> bool {
    let t = tok.trim_start_matches(|c: char| c.is_ascii_digit());
    t.strip_prefix(">>")
        .or_else(|| t.strip_prefix('>'))
        .is_some_and(|rest| !rest.chars().any(char::is_whitespace))
}

/// 文に、出力のリダイレクトがあるか(F72)。向け先が `/dev/null` でも同じ(実測)。トークン化はクォートの痕跡を
/// 残さないので、引数として渡した `">"` 1 文字は、リダイレクトと区別できない(その誤検出は、
/// `SANDBOX_COMPOUND_GUARD_ALLOW=1` で通す)。
fn has_output_redirect(statement: &[String]) -> bool {
    statement.iter().any(|t| is_output_redirect(t))
}

/// 出力のリダイレクトの拒否文。`tool` は除外対象のコマンドの語。
fn redirect_hint(tool: &str) -> String {
    format!(
        "`{tool}` は sandbox の外で動かす道具(sandbox.excludedCommands)ですが、出力のリダイレクト(`> ファイル`)があると、\
呼び出し全体が除外パターンに合わず、sandbox の中に残ります(`gh` は HTTP 401 で失敗します。2026-11-18 に \
`gh issue view` の出力を `>` でファイルに書いて実測。#1164)。出力の加工は `gh … --jq` のように道具側の機能で行い、\
ファイルに残したいときは、結果を読んでから Write ツールで書いてください。\
{how_to}",
        how_to = SANDBOX_COMPOUND_GUARD.how_to().unwrap_or_default()
    )
}

/// 文の先頭にある、剥がされない前置の語(安全でない `VAR=value` と `env`)。
fn unstripped_prefix(statement: &[String]) -> String {
    let mut prefix = Vec::new();
    for w in statement.iter().map(String::as_str) {
        if is_assignment(w) || w == "env" {
            if w == "env" || !is_safe_assignment(w) {
                prefix.push(w);
            }
        } else if !TRANSPARENT.contains(&w) {
            break;
        }
    }
    prefix.join(" ")
}

/// コマンド文字列全体を判定する。deny なら理由を返す。
pub fn decide(cmd: &str, patterns: &[String], allow: bool) -> Option<String> {
    if allow || patterns.is_empty() {
        return None;
    }
    let parsed = parse(cmd)?;
    if SANDBOX_COMPOUND_GUARD
        .judge(None, false, Some(&parsed.tokens))
        .is_some()
    {
        return None;
    }
    let statements = statements(&parsed.tokens);
    if let [only] = statements.as_slice() {
        // 文が 1 つなら連結ではないが、前置や引数の中のコマンド置換が除外を打ち消すことがある。
        if prefix_defeats_exclusion(only, patterns) {
            return Some(prefix_hint(&display_name(only), &unstripped_prefix(only)));
        }
        if !statement_is_excluded(only, patterns) {
            return None;
        }
        if has_substitution(only) {
            return Some(substitution_hint(&display_name(only)));
        }
        return has_output_redirect(only).then(|| redirect_hint(&display_name(only)));
    }
    if statements.len() < 2 {
        return None;
    }
    statements
        .iter()
        .find(|s| statement_is_excluded(s, patterns))
        .map(|s| hint(&display_name(s)))
}

/// 拒否の文に出す、除外対象のコマンドの語(`gh`、`git commit` など)。
fn display_name(statement: &[String]) -> String {
    let words: Vec<&str> = statement
        .iter()
        .map(String::as_str)
        .skip_while(|w| TRANSPARENT.contains(w) || is_assignment(w) || *w == "env")
        .take(2)
        .collect();
    match words.as_slice() {
        ["git", sub] | ["nix", sub] => format!("{} {sub}", words[0]),
        [first, ..] => (*first).to_owned(),
        [] => String::new(),
    }
}

/// `dangerouslyDisableSandbox: true` の呼び出しか(sandbox の外で動くので、連結してよい)。
fn runs_outside_sandbox(call: &ToolCall) -> bool {
    jq_r_path(&call.raw, &["tool_input", "dangerouslyDisableSandbox"])
        .ok()
        .flatten()
        .is_some_and(|v| v == "true")
}

/// hook 本体。`hook-router` が同じ関数を呼ぶ。入力が読めない・対象外の tool などは `None`。
pub fn hook(agent: Agent, raw: &str) -> Option<Outcome> {
    hook_with_patterns(agent, raw, &excluded_patterns())
}

/// [`hook`] の、除外パターンを引数で受け取る形。テストがプロセスの環境変数(`SPEC_ENV`)を書き換えずに
/// 済むよう分けた(#1929)。
pub fn hook_with_patterns(agent: Agent, raw: &str, patterns: &[String]) -> Option<Outcome> {
    if agent != Agent::Claude {
        return None;
    }
    let call = ToolCall::parse(agent, raw)?;
    let cmd = call.bash_command()?;
    if runs_outside_sandbox(&call) {
        return None;
    }
    decide(
        &cmd,
        patterns,
        SANDBOX_COMPOUND_GUARD.active(None, None).is_some(),
    )
    .map(Outcome::Deny)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns() -> Vec<String> {
        [
            "gh *",
            "git commit *",
            "git push *",
            "git add *",
            "git fetch *",
            "git rebase *",
            "nix build *",
            "nix fmt *",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn denies_a_single_call_whose_prefix_defeats_the_exclusion() {
        // 2026-11-05: `GIT_EDITOR=true git rebase --continue` が sandbox の中で動き、署名が失敗した。
        for (c, prefix) in [
            ("GIT_EDITOR=true git rebase --continue", "`GIT_EDITOR=true`"),
            ("JUST_TEMPDIR=/x gh pr list", "`JUST_TEMPDIR=/x`"),
            ("env FOO=1 git push origin b", "`env FOO=1`"),
            // 安全な変数は剥がされるので、安全でない方だけを名指す。
            (
                "LANG=C GIT_EDITOR=true git rebase main",
                "`GIT_EDITOR=true`",
            ),
            ("! GIT_EDITOR=true git add x", "`GIT_EDITOR=true`"),
        ] {
            let r = reason(c).unwrap_or_else(|| panic!("{c}"));
            assert!(r.contains(prefix), "{c}: {r}");
            assert!(r.contains("前置せず、単体で呼んでください"), "{c}");
            assert!(r.contains("設定の `env` に宣言"), "{c}");
            assert!(r.contains("git -c core.editor=true rebase"), "{c}");
        }
        assert!(reason("GIT_EDITOR=true git rebase --continue")
            .unwrap()
            .contains("`git rebase` は sandbox の外"));
    }

    #[test]
    fn passes_a_prefix_that_changes_nothing() {
        for c in [
            // 安全な変数は Claude Code が剥がすので、除外はそのまま効く。
            "LANG=C git rebase main",
            "CI=1 gh pr list",
            "NODE_ENV=test TZ=UTC git fetch origin",
            // 前置があっても、除外対象のコマンドでなければ関係ない。
            "GIT_EDITOR=true git status",
            "JUST_TEMPDIR=/x just ci",
            "UV_TOOL_DIR=/x uvx ruff --version",
            "env FOO=1 ls",
            // 前置のない単体の呼び出し。
            "git rebase --continue",
            // 逃げ道。
            "SANDBOX_COMPOUND_GUARD_ALLOW=1 GIT_EDITOR=true git rebase --continue",
        ] {
            assert_eq!(reason(c), None, "{c}");
        }
    }

    fn reason(cmd: &str) -> Option<String> {
        decide(cmd, &patterns(), false)
    }

    #[test]
    fn denies_the_forms_that_failed_on_2026_10_28() {
        for c in [
            // #1164 の実測と、1 セッションで繰り返された形
            "gh auth status; echo \"exit=$?\"",
            "gh issue list -R o/r --json number | sort",
            "git add crates/x && git commit -m msg",
            "cd crates && gh pr list",
            "nix build .#x --no-link 2>&1 | tail -5",
            "for n in 1 2 3; do gh pr view $n; done",
            "gh issue view 5 ; git switch -c b",
            "git fetch origin\ngit rebase origin/main",
            "FOO=1 git push origin b && echo done",
            "true || gh pr checks 12",
        ] {
            let r = reason(c);
            assert!(r.is_some(), "{c}");
            assert!(r.unwrap().contains("単体で呼んでください"), "{c}");
        }
    }

    #[test]
    fn names_the_excluded_command_in_the_reason() {
        assert!(reason("gh auth status; echo x").unwrap().contains("`gh`"));
        assert!(reason("git add a && git commit -m m")
            .unwrap()
            .contains("`git add`"));
        assert!(reason("echo a; nix build .#x")
            .unwrap()
            .contains("`nix build`"));
    }

    #[test]
    fn passes_single_commands_and_unrelated_compounds() {
        for c in [
            "gh auth status",
            "gh issue list -R o/r --json number --jq '.[].number'",
            "git commit -m \"a; b && c | d\"",
            "echo \"gh pr list | head\"",
            "cargo test -p x && cargo clippy",
            "git status | head",
            "ls; pwd",
            "git log --oneline -3 | cat",
            "git -C /tmp/x log | head",
        ] {
            assert_eq!(reason(c), None, "{c}");
        }
    }

    #[test]
    fn denies_command_substitution_in_an_excluded_command() {
        // 引用の中でも、heredoc 形でも、sandbox の中に残る(実測)。
        for c in [
            "git commit -m \"fix: use `foo`\"",
            "git commit -m 'fix: use `foo`'",
            "git commit -m \"$(cat <<'EOF'\nfix: x; y\nEOF\n)\"",
            "gh api user -H \"X: $(echo hi)\"",
            "gh api user -H 'X: $(x)'",
        ] {
            let r = reason(c).unwrap_or_else(|| panic!("通ってしまった: {c}"));
            assert!(r.contains("バッククォートか `$(`"), "{c}: {r}");
        }
        // 除外パターンに当たらないコマンドの引数は、関係しない。
        assert_eq!(reason("echo `date`"), None);
        // `$VAR` と本文のファイル渡しは、sandbox の外で動く。
        for c in [
            "gh api user -H 'X: $HOME'",
            "git commit -F /tmp/msg.txt",
            "gh pr create --body-file /tmp/b.md --title t",
        ] {
            assert_eq!(reason(c), None, "{c}");
        }
    }

    #[test]
    fn denies_an_output_redirect_in_an_excluded_command() {
        // F72: `gh issue view 1 > out.json` は、呼び出し全体が sandbox の中に残り、HTTP 401 で失敗した(2026-11-18)。
        for c in [
            "gh issue view 1 > out.json",
            "gh issue view 1 >out.json",
            "gh issue view 1 >> out.json",
            "gh api user 2> err.txt",
            "gh api user 2>err.txt",
            "git commit -F /tmp/m.txt > /tmp/log.txt",
        ] {
            let r = reason(c).unwrap_or_else(|| panic!("通ってしまった: {c}"));
            assert!(r.contains("出力のリダイレクト"), "{c}: {r}");
            assert!(r.contains("--jq"), "{c}: {r}");
        }
        // `/dev/null` への向け先も同じ(2026-11-20 の実測: `gh api user --jq .login > /dev/null` も `2>/dev/null` も HTTP 401)。
        for c in [
            "gh pr list > /dev/null",
            "gh pr list >/dev/null",
            "gh api user 2>/dev/null",
            "gh api user 2> /dev/null",
        ] {
            let r = reason(c).unwrap_or_else(|| panic!("通ってしまった: {c}"));
            assert!(r.contains("出力のリダイレクト"), "{c}: {r}");
        }
        // 引数の文字列の中の `>`(空白を含むクォートされた文章、`--jq` の式)は、リダイレクトでない。
        for c in [
            "gh pr comment 1 --body '> 引用された行'",
            "gh pr comment 1 --body \"a > b\"",
            "gh pr list --jq '.[] | select(.n>1)'",
            "git commit -m \"->\"",
        ] {
            assert_eq!(reason(c), None, "{c}");
        }
        // 除外パターンに当たらないコマンドのリダイレクトは、関係しない。
        assert_eq!(reason("echo hi > out.txt"), None);
        // 逃げ道は、これまでどおり効く。
        assert_eq!(
            reason("SANDBOX_COMPOUND_GUARD_ALLOW=1 gh issue view 1 > out.json"),
            None
        );
    }

    #[test]
    fn exact_patterns_need_a_full_match() {
        let p = vec!["nix flake check".to_owned()];
        assert!(decide("nix flake check; echo x", &p, false).is_some());
        assert!(decide("nix flake check --all; echo x", &p, false).is_none());
    }

    #[test]
    fn escape_hatches() {
        assert_eq!(reason("SANDBOX_COMPOUND_GUARD_ALLOW=1 gh a; echo x"), None);
        assert_eq!(
            decide("gh auth status; echo x", &patterns(), true),
            None,
            "env"
        );
        assert_eq!(decide("gh a; echo x", &[], false), None, "no patterns");
    }

    #[test]
    fn unparsable_commands_pass() {
        assert_eq!(reason("gh pr list; echo \"unterminated"), None);
    }

    #[test]
    fn reads_patterns_from_the_deployed_spec() {
        let json = r#"{"sandbox":{"excluded_commands":["gh *","git commit *"],"enabled":true}}"#;
        assert_eq!(patterns_from_json(json), ["gh *", "git commit *"]);
        for bad in [
            "",
            "{",
            r#"{"sandbox":{}}"#,
            r#"{"sandbox":{"excluded_commands":"x"}}"#,
        ] {
            assert!(patterns_from_json(bad).is_empty(), "{bad}");
        }
    }

    fn call(command: &str, extra: &str) -> String {
        format!(
            r#"{{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{{"command":{}{extra}}},"cwd":"/"}}"#,
            serde_json::to_string(command).unwrap()
        )
    }

    #[test]
    fn hook_reads_the_spec_and_honours_dangerously_disable_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let spec = dir.path().join("claude-permissions.json");
        std::fs::write(&spec, r#"{"sandbox":{"excluded_commands":["gh *"]}}"#).unwrap();
        let patterns = excluded_patterns_at(&spec);
        let compound = call("gh auth status; echo x", "");
        let outcome = hook_with_patterns(Agent::Claude, &compound, &patterns);
        assert!(matches!(outcome, Some(Outcome::Deny(_))));
        // sandbox の外で動く呼び出しは止めない。
        let outside = call(
            "gh auth status; echo x",
            r#","dangerouslyDisableSandbox":true"#,
        );
        assert!(hook_with_patterns(Agent::Claude, &outside, &patterns).is_none());
        // Claude Code の sandbox にだけ当たる。
        assert!(hook_with_patterns(Agent::Codex, &compound, &patterns).is_none());
        // 単体の呼び出しは通る。
        assert!(
            hook_with_patterns(Agent::Claude, &call("gh auth status", ""), &patterns).is_none()
        );
        // ファイルがなければ止めない(fail-open)。
        let absent = excluded_patterns_at(&dir.path().join("absent.json"));
        assert!(absent.is_empty());
        assert!(hook_with_patterns(Agent::Claude, &compound, &absent).is_none());
    }
}
