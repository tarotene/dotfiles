//! 最終報告の「再開用プロンプト」の検査(Stop で、`last_assistant_message` を読む)。
//!
//! 最終報告で「あなたの番」が「ありません」のとき、報告の末尾に、仕切り直したセッションに貼る
//! 再開用プロンプト(コードブロック 1 つ)か、`再開するものはありません` の 1 行があるかを見て、
//! 無ければ 1 回だけ差し戻す。
//!
//! **推測しない。** 「作業の終わりか」を本文から推定する案は退けられている(`docs/agents/retro.md`、
//! ADR-478 D1)。ここが読むのは、固定の見出し(`あなたの番`・`再開用プロンプト`)と、決まった 1 行の
//! 有無だけである。見出しの無い発言は報告でないものとして素通りする(検出のみ。見出しを書かない
//! 報告は抜ける)。設計と根拠は `docs/agents/resume-prompt-gate.md`。

use agent_session::SessionLedger;
use std::fs;
use std::path::{Path, PathBuf};

/// セッション単位の block の上限(retro・pr-gate と同じカウンタ方式)。
pub const MAX_BLOCKS: u64 = 3;

const TURN: &str = "あなたの番";
const PROMPT: &str = "再開用プロンプト";
const NOTHING: &str = "再開するものはありません";
/// 「あなたの番」の節がこれで始まるとき、本人の番は無い。
const NO_TURN: &str = "ありません";
/// 報告の節の見出し(長い語を先に置く。接頭辞の取り違えを避ける)。
const LABELS: &[&str] = &["未確認・保留", "済んだこと", "結論", "未確認", TURN, PROMPT];
/// セッション限りの一時パス。次のセッションには無いので、プロンプトに書いてはならない
/// (`config/agents/AGENTS.md` の「人に依頼する手順は…」、#1579)。
const SCRATCH: &str = "/tmp/claude-";

/// 本文の判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judgement {
    /// 「あなたの番」の見出しが無い。報告でない発言なので検査しない。
    NotAReport,
    /// 本人の番がある。再開用プロンプトは要らない。
    UserHasTurn,
    /// 本人の番は無く、再開用プロンプトか「再開するものはありません」がある。
    Satisfied,
    /// 本人の番は無いのに、足りないものがある。
    Missing(Problem),
}

/// 足りないものの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// 再開用プロンプトも「再開するものはありません」も無い。
    NoPrompt,
    /// 見出しの後のコードブロックが空。
    EmptyBlock,
    /// プロンプトにセッション限りの一時パスが入っている。
    ScratchPath,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fence {
    Outside,
    /// コードのフェンス(バッククォート 3 つ)の行(開き・閉じ)。
    Marker,
    Inside,
}

struct Line<'a> {
    text: &'a str,
    fence: Fence,
}

fn scan(message: &str) -> Vec<Line<'_>> {
    let mut inside = false;
    message
        .lines()
        .map(|text| {
            let fence = if text.trim_start().starts_with("```") {
                inside = !inside;
                Fence::Marker
            } else if inside {
                Fence::Inside
            } else {
                Fence::Outside
            };
            Line { text, fence }
        })
        .collect()
}

fn is_lead(c: char) -> bool {
    matches!(c, '#' | '-' | '*' | '>' | ' ' | '\t' | '\u{3000}')
}

fn is_sep(c: char) -> bool {
    matches!(c, '*' | ':' | '：' | ' ' | '\t' | '\u{3000}')
}

/// 行が節の見出しなら、(見出しの語, 同じ行の残りの本文)。コードブロックの中は見ない。
fn label_of<'a>(line: &Line<'a>) -> Option<(&'static str, &'a str)> {
    if line.fence != Fence::Outside {
        return None;
    }
    let t = line.text.trim_start_matches(is_lead);
    LABELS.iter().find_map(|&label| {
        let rest = t.strip_prefix(label)?;
        (rest.is_empty() || rest.starts_with(is_sep))
            .then(|| (label, rest.trim_start_matches(is_sep).trim_end()))
    })
}

fn is_heading(line: &Line<'_>) -> bool {
    line.fence == Fence::Outside && line.text.trim_start().starts_with('#')
}

/// 箇条書き・強調の記号を落とした、行の本文。
fn plain<'a>(line: &Line<'a>) -> &'a str {
    line.text.trim_start_matches(is_lead).trim_end()
}

/// 最終報告の本文を判定する(純関数)。
pub fn judge(message: &str) -> Judgement {
    let lines = scan(message);
    let Some(turn) = lines
        .iter()
        .rposition(|l| label_of(l).is_some_and(|(label, _)| label == TURN))
    else {
        return Judgement::NotAReport;
    };

    // 「あなたの番」の節: 同じ行の残りと、次の見出しまでの行。最初の空でない 1 句が「ありません」か。
    let inline = label_of(&lines[turn]).map_or("", |(_, rest)| rest);
    let first = if inline.is_empty() {
        lines[turn + 1..]
            .iter()
            .take_while(|l| label_of(l).is_none() && !is_heading(l))
            .filter(|l| l.fence == Fence::Outside)
            .map(plain)
            .find(|t| !t.is_empty())
            .unwrap_or("")
    } else {
        inline
    };
    if !first.starts_with(NO_TURN) {
        return Judgement::UserHasTurn;
    }

    // 続きが無い、と 1 行で書いてある。
    if lines[turn..]
        .iter()
        .any(|l| l.fence == Fence::Outside && plain(l).starts_with(NOTHING))
    {
        return Judgement::Satisfied;
    }

    // 見出し `再開用プロンプト` の後の、最初のコードブロック。
    let Some(prompt) = lines
        .iter()
        .enumerate()
        .skip(turn + 1)
        .find_map(|(i, l)| label_of(l).filter(|(label, _)| *label == PROMPT).map(|_| i))
    else {
        return Judgement::Missing(Problem::NoPrompt);
    };
    let Some(open) = lines[prompt + 1..]
        .iter()
        .position(|l| l.fence == Fence::Marker)
        .map(|i| prompt + 1 + i)
    else {
        return Judgement::Missing(Problem::NoPrompt);
    };
    let body: Vec<&str> = lines[open + 1..]
        .iter()
        .take_while(|l| l.fence == Fence::Inside)
        .map(|l| l.text)
        .collect();
    if body.iter().all(|l| l.trim().is_empty()) {
        return Judgement::Missing(Problem::EmptyBlock);
    }
    if body.iter().any(|l| l.contains(SCRATCH)) {
        return Judgement::Missing(Problem::ScratchPath);
    }
    Judgement::Satisfied
}

/// 差し戻しの指示文。共有の作業規約が全文届くとは限らない(Codex)ので、仕様をここで自足させる。
pub fn reason(problem: Problem) -> String {
    let what = match problem {
        Problem::NoPrompt => format!(
            "it has neither a `{PROMPT}` heading with a code block nor the line `{NOTHING}`"
        ),
        Problem::EmptyBlock => format!("the code block under `{PROMPT}` is empty"),
        Problem::ScratchPath => format!(
            "the prompt mentions a session-only temp path (`{SCRATCH}…` / a scratchpad), which will not exist in the next session"
        ),
    };
    format!(
        "<hook-directive source=\"resume-prompt-gate\" kind=\"resume-prompt\">\n\
         Your final report says `{TURN}: {NO_TURN}` (the user has nothing to do now), but {what}.\n\
         Send the final report again as your last message, and end it with ONE of:\n\
         \x20 1. a single line `{NOTHING}`, when nothing is left to continue;\n\
         \x20 2. a `{PROMPT}` heading followed by exactly ONE fenced code block that the user can paste\n\
         \x20    into a fresh session (the user copies it with `/copy`). The block holds: the repository\n\
         \x20    (owner/repo) and the working branch; URLs of the PR / Issue (URLs, not bare numbers);\n\
         \x20    the current state in 1-2 lines; the single next step; how to tell that it is done.\n\
         \x20    It must make sense in an EMPTY context and must not contain session-only temp paths\n\
         \x20    (`{SCRATCH}…`, scratchpad).\n\
         Keep the report short and put nothing after the code block.\n\
         </hook-directive>"
    )
}

// ---------------------------------------------------------------------------
// 状態(セッション単位のカウンタと、直近に差し戻した本文の指紋)

/// 状態の置き場。`WRAPUP_RESUME_PROMPT_DIR` で上書きできる(試験・別の置き場用)。
pub fn state_dir() -> PathBuf {
    if let Some(d) = process_env::var_nonempty("WRAPUP_RESUME_PROMPT_DIR") {
        return PathBuf::from(d);
    }
    process_env::Xdg::State
        .resolve_lossy()
        .join("claude/wrapup/resume-prompt")
}

fn marker(dir: &Path, sid: &str, ext: &str) -> PathBuf {
    SessionLedger::new(dir, ext).path(sid)
}

fn read(dir: &Path, sid: &str, ext: &str) -> Option<String> {
    fs::read_to_string(marker(dir, sid, ext))
        .ok()
        .map(|s| s.trim().to_owned())
}

/// 本文の指紋(FNV-1a 64 bit)。同じ本文を 2 回続けて差し戻さないための印で、暗号学的な強さは要らない。
fn fingerprint(message: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in message.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Stop 時の判定。差し戻すなら指示文を返す。判定不能・上限到達・同じ本文の再送は、黙って通す。
///
/// - 差し戻すのは、本人の番が無いのに再開用プロンプトが無い報告だけ(上の [`judge`])。
/// - 同じ本文を続けて差し戻さない(出し直さずに再送された場合に、無限に差し戻さない)。
/// - 上限は [`MAX_BLOCKS`]。到達したら標準エラーに 1 行だけ出して通す。
pub fn stop_check_in(dir: &Path, sid: &str, message: &str) -> Option<String> {
    if sid.is_empty() || sid == "unknown" {
        return None;
    }
    let Judgement::Missing(problem) = judge(message) else {
        return None;
    };
    let n: u64 = read(dir, sid, "count")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if n >= MAX_BLOCKS {
        if !marker(dir, sid, "escalated").is_file() {
            let _ = fs::create_dir_all(dir);
            let _ = fs::write(marker(dir, sid, "escalated"), "");
            eprintln!(
                "resume-prompt-gate: blocked {MAX_BLOCKS} times without a resume prompt; letting this Stop through. Ask the user whether a resume prompt is wanted."
            );
        }
        return None;
    }
    let fp = fingerprint(message);
    if read(dir, sid, "last").as_deref() == Some(fp.as_str()) {
        return None;
    }
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(marker(dir, sid, "count"), (n + 1).to_string());
    let _ = fs::write(marker(dir, sid, "last"), &fp);
    Some(reason(problem))
}

/// [`stop_check_in`] の、状態の置き場を既定にしたもの。
pub fn stop_check(sid: &str, message: &str) -> Option<String> {
    stop_check_in(&state_dir(), sid, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT_OK: &str = "## 結論\n済んだ。\n\n## あなたの番\nありません。\n\n## 再開用プロンプト\n```\nリポジトリ: tarotene/dotfiles\nブランチ: feat/x\nPR: https://github.com/tarotene/dotfiles/pull/1\n次の一手: レビューを読む\n```\n";

    fn j(s: &str) -> Judgement {
        judge(s)
    }

    #[test]
    fn a_message_without_the_turn_heading_is_not_a_report() {
        for m in [
            "",
            "はい、直しました。",
            "結論: 済んだ。\n済んだこと: 1 件。",
            "あなたの番は私ではありません。", // 見出しでなく文の途中
        ] {
            assert_eq!(j(m), Judgement::NotAReport, "{m:?}");
        }
    }

    #[test]
    fn a_turn_for_the_user_needs_no_resume_prompt() {
        for m in [
            "**結論**: 止まっている。\n**あなたの番**: PR を確認してください。",
            "## あなたの番\n- OK / NG で答えてください\n",
            "あなたの番:\n\n手順 1 を実行してください。",
        ] {
            assert_eq!(j(m), Judgement::UserHasTurn, "{m:?}");
        }
    }

    #[test]
    fn no_turn_and_nothing_to_continue_is_satisfied_by_one_line() {
        for m in [
            "**あなたの番**: ありません\n\n再開するものはありません",
            "## あなたの番\nありません。\n\n- 再開するものはありません。",
        ] {
            assert_eq!(j(m), Judgement::Satisfied, "{m:?}");
        }
    }

    #[test]
    fn no_turn_with_a_prompt_block_is_satisfied() {
        assert_eq!(j(PROMPT_OK), Judgement::Satisfied);
        // 太字・箇条書きの書き方でも同じ。
        let m = "- **あなたの番**: ありません\n- **再開用プロンプト**:\n\n```text\nリポジトリ: a/b\n次の一手: x\n```";
        assert_eq!(j(m), Judgement::Satisfied);
    }

    #[test]
    fn no_turn_without_a_prompt_is_missing() {
        for m in [
            "**あなたの番**: ありません",
            "## あなたの番\nありません。\n## 済んだこと\n- 1 件",
            // コードブロックはあるが、見出しの前(再開用プロンプトではない)
            "## あなたの番\nありません\n```\nコマンド\n```\n",
            // 見出しだけで、ブロックが無い
            "## あなたの番\nありません\n## 再開用プロンプト\n次は X です。",
        ] {
            assert_eq!(j(m), Judgement::Missing(Problem::NoPrompt), "{m:?}");
        }
    }

    #[test]
    fn an_empty_block_is_missing() {
        let m = "## あなたの番\nありません\n## 再開用プロンプト\n```\n\n```\n";
        assert_eq!(j(m), Judgement::Missing(Problem::EmptyBlock));
    }

    #[test]
    fn a_scratchpad_path_in_the_prompt_is_missing() {
        let m = "## あなたの番\nありません\n## 再開用プロンプト\n```\n/tmp/claude-1000/x/scratchpad/plan.md を読んで続ける\n```\n";
        assert_eq!(j(m), Judgement::Missing(Problem::ScratchPath));
        // ブロックの外の言及は、プロンプトの中身ではない。
        let outside = "## あなたの番\nありません\n作業用の /tmp/claude-1000 は消えます。\n## 再開用プロンプト\n```\nリポジトリ: a/b\n```\n";
        assert_eq!(j(outside), Judgement::Satisfied);
    }

    #[test]
    fn headings_inside_a_code_block_are_not_headings() {
        // 報告の本文でなく、コードブロックの中に書かれた見出しは数えない。
        let m = "説明です。\n```\n## あなたの番\nありません\n```\n";
        assert_eq!(j(m), Judgement::NotAReport);
    }

    #[test]
    fn the_last_turn_heading_decides() {
        let m = "## あなたの番\nありません\n(訂正)\n## あなたの番\nOK か NG で答えてください\n";
        assert_eq!(j(m), Judgement::UserHasTurn);
    }

    #[test]
    fn the_nothing_line_counts_wherever_it_sits_after_the_turn_heading() {
        // 「あなたの番」より後なら、どの節の中でも数える(位置は問わない)。前にあるものは数えない。
        let after = "## あなたの番\nありません\n## 未確認・保留\n- 再開するものはありません\n";
        assert_eq!(j(after), Judgement::Satisfied);
        let before = "再開するものはありません\n## あなたの番\nありません\n";
        assert_eq!(j(before), Judgement::Missing(Problem::NoPrompt));
    }

    #[test]
    fn reasons_carry_the_whole_spec() {
        for p in [Problem::NoPrompt, Problem::EmptyBlock, Problem::ScratchPath] {
            let r = reason(p);
            assert!(r.starts_with("<hook-directive source=\"resume-prompt-gate\""));
            assert!(r.contains("再開するものはありません"), "{p:?}");
            assert!(r.contains("再開用プロンプト"), "{p:?}");
            assert!(r.contains("/copy"), "{p:?}");
            assert!(r.ends_with("</hook-directive>"), "{p:?}");
        }
    }

    const MISSING: &str = "## あなたの番\nありません\n";

    #[test]
    fn a_missing_prompt_blocks_once_per_distinct_message() {
        let d = tempfile::tempdir().unwrap();
        let first = stop_check_in(d.path(), "s1", MISSING);
        assert!(first.is_some());
        // 出し直さずに同じ本文が来ても、続けて差し戻さない。
        assert_eq!(stop_check_in(d.path(), "s1", MISSING), None);
        // 別の本文(まだ足りない)は、もう一度差し戻す。
        let again = format!("{MISSING}\n(補足)");
        assert!(stop_check_in(d.path(), "s1", &again).is_some());
        // 出し直した本文が満たしていれば通る。
        assert_eq!(stop_check_in(d.path(), "s1", PROMPT_OK), None);
    }

    #[test]
    fn the_cap_lets_the_stop_through() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..MAX_BLOCKS {
            let m = format!("{MISSING}\n{i}");
            assert!(stop_check_in(d.path(), "s2", &m).is_some(), "{i}");
        }
        let m = format!("{MISSING}\nlast");
        assert_eq!(stop_check_in(d.path(), "s2", &m), None);
        assert!(marker(d.path(), "s2", "escalated").is_file());
    }

    #[test]
    fn state_is_per_session() {
        let d = tempfile::tempdir().unwrap();
        assert!(stop_check_in(d.path(), "a", MISSING).is_some());
        assert!(stop_check_in(d.path(), "b", MISSING).is_some());
    }

    #[test]
    fn an_unknown_session_is_never_checked() {
        let d = tempfile::tempdir().unwrap();
        for sid in ["", "unknown"] {
            assert_eq!(stop_check_in(d.path(), sid, MISSING), None);
        }
    }

    #[test]
    fn satisfied_or_unrelated_messages_leave_no_state() {
        let d = tempfile::tempdir().unwrap();
        for m in [
            PROMPT_OK,
            "ただの返答です。",
            "## あなたの番\n確認してください",
        ] {
            assert_eq!(stop_check_in(d.path(), "s3", m), None);
        }
        assert!(!marker(d.path(), "s3", "count").exists());
    }
}
