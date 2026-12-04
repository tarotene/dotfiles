//! 文書ファイルの関所(Stop)。`ja-polish stop-gate` が標準入力の Stop の入力を読んで呼ぶ。
//!
//! セッションの終わりに、触れた日本語の文書ファイルに、通していない日本語の段落が残っていないかを
//! 見る。LLM は呼ばず、記録を引くだけ。
//!
//! 見るファイル(拡張子 `.md` `.markdown` `.txt`)は 2 つの和集合:
//! - このセッションで `Write` / `Edit` / `MultiEdit` した文書([`crate::snapshot::touched`])
//! - cwd の git の作業ツリーで、origin の既定ブランチとの merge-base から変わった、または
//!   未追跡の文書
//!
//! 各ファイルは、基点([`crate::baseline::baseline_for`])にない(追加・変更した)日本語の段落のうち、
//! 記録にないものを数える。1 つでもあれば `{"decision":"block"}` を出し、`ja-polish <ファイル>`
//! に通すよう促す。
//!
//! 無限に止めない: `stop_hook_active`(block の直後の再呼び出し)では黙る。通せなかった段落は
//! `ja-polish` が素通しとして記録するので、直そうとして直せない状態でも止まり続けない。

use crate::{baseline, config, polish, records, snapshot};
use agent_session::{Reentry, StopInput, StopOutcome, StopResult};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// 1 回に見るファイル数の上限(ブランチが大きいとき、Stop の持ち時間を使い切らないため)。
const MAX_FILES: usize = 40;

/// 通していない段落を持つ文書 1 つ分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpolished {
    pub path: PathBuf,
    pub count: usize,
    /// 最初の段落の先頭(40 字)。
    pub head: String,
}

/// Stop の関所が見ない場所(ADR-1387 D22)。書き直しても読まれない、または書き直すと意味が壊れる文書。
///
/// - `.claude/plans/` の計画ファイル: 承認されたあとは読まれない中間文書(2026-11-20 の裁定を、4 回の
///   再発で改めた。同じ指摘が `F66`・`F91`・`F114`・`F127`)。
/// - Claude Code の scratchpad(`claude-…/…/scratchpad/`): 保存した第三者の原文や、担当への指示書。
///   投稿の本文は、投稿の関所(PreToolUse)が本文そのものを見るので、ここで外しても素通りしない。
/// - `tests/cmd/*.in/`: trycmd のテストの入力。書き直すと、検査する書式の意味が変わる。
///
/// 生成区間(`<!-- BEGIN GENERATED … -->`)は、場所でなく文書の中身で外す([`crate::blocks`])。
/// 明示の `ja-polish <ファイル>` は、この除外を見ない(本人が名指しした文書は書き直す)。
pub fn excluded(path: &Path) -> bool {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if comps
        .windows(2)
        .any(|w| w[0] == ".claude" && w[1] == "plans")
    {
        return true;
    }
    if let Some(i) = comps.iter().position(|c| c == "scratchpad") {
        if comps[..i].iter().any(|c| c.starts_with("claude-")) {
            return true;
        }
    }
    comps
        .windows(3)
        .any(|w| w[0] == "tests" && w[1] == "cmd" && w[2].ends_with(".in"))
}

/// 見る候補のファイル: 触れた文書と、git の変更。文書の拡張子で絞り、実在するものを、重複なく。
/// 関所が見ない場所([`excluded`])は外す。
fn candidates(cwd: &Path, session_id: &str) -> Vec<PathBuf> {
    let mut all = snapshot::touched(session_id);
    all.extend(baseline::git_changed_files(cwd));
    let mut seen = std::collections::BTreeSet::new();
    all.into_iter()
        .filter(|p| snapshot::is_doc(p) && !excluded(p) && p.is_file())
        .filter(|p| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())))
        .take(MAX_FILES)
        .collect()
}

/// 通していない段落を持つ文書の一覧。
pub fn unpolished(
    cwd: &Path,
    session_id: &str,
    known: &std::collections::HashSet<String>,
) -> Vec<Unpolished> {
    candidates(cwd, session_id)
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let base = baseline::baseline_for(&path);
            let pending = polish::pending(&text, base.as_deref(), known);
            let first = pending.first()?;
            Some(Unpolished {
                head: first.text.chars().take(40).collect(),
                count: pending.len(),
                path,
            })
        })
        .collect()
}

fn reason(cwd: &Path, files: &[Unpolished]) -> String {
    let mut s =
        String::from("[ja-polish] 日本語の文書に、書き直しを通していない段落が残っています:\n");
    for f in files {
        let shown = f.path.strip_prefix(cwd).unwrap_or(&f.path);
        s.push_str(&format!(
            "- {} ({} 段落。最初: 「{}」)\n",
            shown.display(),
            f.count,
            f.head
        ));
    }
    s.push_str(
        "`ja-polish <ファイル>` で書き直してください(追加・変更した段落だけが対象で、ファイルはその場で書き直されます)。\
`ja-polish` は単体で呼びます(リダイレクトや `$(…)` を追加すると sandbox の中に残ってキーに届きません)。\
出力の差分を読み、意味がずれていたら、直したファイルでなく元の文を直して通し直します。\
`ja-polish` が通せなかった段落は素通しとして記録されるので、この検査は通ります。設計: docs/agents/ja-polish.md",
    );
    s
}

/// block の直後の再呼び出しでは黙る(無限 block 対策)。入口(`StopSpec`)がこの宣言を適用する。
pub const REENTRY: Reentry = Reentry::Quiet;

/// Stop の入力(JSON)を判定する。止めるときは `Block`、通すときは `None`。
pub fn hook(input: &StopInput) -> StopResult {
    Ok(check(input.raw()))
}

fn check(raw: &str) -> Option<StopOutcome> {
    if agent_session::escape::JA_POLISH_GATE
        .active(None, None)
        .is_some()
    {
        return None;
    }
    config::load()?;
    // ja-polish が動けない間は、往復を求めても素通しが増えるだけなので、止めない(投稿の関所と同じ)。
    if records::unavailable_now() {
        return None;
    }
    let input: Value = serde_json::from_str(raw).ok()?;
    let cwd = input
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;
    let session_id = input
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let known = records::records_path()
        .map(|p| records::load(&p))
        .unwrap_or_default();
    let files = unpolished(&cwd, session_id, &known);
    if files.is_empty() {
        return None;
    }
    Some(StopOutcome::block(reason(&cwd, &files)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_files_scratchpad_and_trycmd_inputs_are_excluded() {
        for p in [
            "/home/u/.claude/plans/quiet-gliding-wave.md",
            "/tmp/claude-1000/-home-u-proj/abc/scratchpad/cleanup/brief.md",
            "/tmp/claude-1000/-home-u-proj/abc/scratchpad/x.md",
            "crates/plan-scope-gate/tests/cmd/check-missing-file.in/plan.md",
        ] {
            assert!(excluded(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn ordinary_documents_are_not_excluded() {
        for p in [
            "docs/agents/ja-polish.md",
            "/home/u/.ghr/github.com/o/r/README.md",
            // `scratchpad` という名前だけでは外さない(claude-… の下でない)。
            "/home/u/notes/scratchpad/memo.md",
            // `plans` だけ、`.claude` だけでは外さない。
            "/home/u/plans/q.md",
            "/home/u/.claude/CLAUDE.md",
            // `tests/cmd` でも `.in` でなければ文書。
            "crates/x/tests/cmd/README.md",
        ] {
            assert!(!excluded(Path::new(p)), "{p}");
        }
    }
}
