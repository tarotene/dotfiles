//! 最終報告の再開用プロンプトの検査(`resume-prompt-gate`)を、Stop の入口(`session-wrapup stop`)から通す。
//!
//! 判定そのものの表は `crates/resume-prompt-gate` の単体テストが持つ。ここでは、入口の配線(最終メッセージを読む、
//! 振り返りとの順序、`stop_hook_active` でも検査する、輸送が JSON の block である)だけを確かめる。
//! 状態の置き場は、`Env` が隔離した `HOME` の下(実機の state を汚さない)。

mod common;

use common::*;
use serde_json::{json, Value};
use std::path::Path;

const SID: &str = "rp1";

const NO_PROMPT: &str = "## 結論\n済んだ。\n\n## あなたの番\nありません。\n";
const WITH_PROMPT: &str = "## 結論\n済んだ。\n\n## あなたの番\nありません。\n\n## 再開用プロンプト\n```\nリポジトリ: acme/x\nブランチ: feat/y\nPR: https://github.com/acme/x/pull/5\n次の一手: レビューを読む\n```\n";

fn input(cwd: &Path, active: bool, message: Option<&str>) -> String {
    let mut v = json!({
        "cwd": cwd.display().to_string(),
        "session_id": SID,
        "stop_hook_active": active,
    });
    if let Some(m) = message {
        v["last_assistant_message"] = json!(m);
    }
    v.to_string()
}

fn stop(e: &Env, p: &Path, active: bool, message: Option<&str>) -> Run {
    run_raw(e.gate(), &input(p, active, message))
}

fn project(e: &Env) -> std::path::PathBuf {
    repo(
        &e.path().join("proj"),
        Some("https://github.com/acme/x.git"),
    )
}

/// Claude への差し戻しは、`hook error` の通知を出さない `additionalContext` で届く。
fn block_reason(r: &Run) -> String {
    let v: Value = serde_json::from_str(&r.stdout).unwrap_or_else(|_| panic!("{}", r.stdout));
    assert!(v.get("decision").is_none(), "{}", r.stdout);
    assert_eq!(
        v["hookSpecificOutput"]["hookEventName"], "Stop",
        "{}",
        r.stdout
    );
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_report_without_a_resume_prompt_is_sent_back_as_additional_context() {
    let e = Env::new();
    let p = project(&e);
    let r = stop(&e, &p, false, Some(NO_PROMPT));
    assert_eq!(r.code, 0, "{}", r.stderr);
    let reason = block_reason(&r);
    assert!(reason.contains("resume-prompt-gate"), "{reason}");
    assert!(reason.contains("再開用プロンプト"), "{reason}");
}

#[test]
fn the_same_message_is_not_blocked_twice() {
    let e = Env::new();
    let p = project(&e);
    assert!(stop(&e, &p, false, Some(NO_PROMPT))
        .stdout
        .contains("additionalContext"));
    let again = stop(&e, &p, false, Some(NO_PROMPT));
    assert_eq!(
        (again.code, again.stdout.as_str()),
        (0, ""),
        "{}",
        again.stderr
    );
}

#[test]
fn the_check_runs_even_when_stop_hook_is_active() {
    // 振り返りの差し戻しで続けさせられたターンの、出し直された報告を検査するため。
    let e = Env::new();
    let p = project(&e);
    let r = stop(&e, &p, true, Some(NO_PROMPT));
    assert!(block_reason(&r).contains("resume-prompt-gate"));
}

#[test]
fn a_report_with_a_resume_prompt_passes() {
    let e = Env::new();
    let p = project(&e);
    let r = stop(&e, &p, false, Some(WITH_PROMPT));
    assert_eq!((r.code, r.stdout.as_str()), (0, ""), "{}", r.stderr);
}

#[test]
fn nothing_to_continue_passes_with_one_line() {
    let e = Env::new();
    let p = project(&e);
    let m = "## あなたの番\nありません\n\n再開するものはありません\n";
    let r = stop(&e, &p, false, Some(m));
    assert_eq!((r.code, r.stdout.as_str()), (0, ""), "{}", r.stderr);
}

#[test]
fn a_turn_for_the_user_or_a_plain_reply_passes() {
    let e = Env::new();
    let p = project(&e);
    for m in [
        Some("## あなたの番\nPR を確認してください。\n"),
        Some("はい、直しました。"),
        None,
    ] {
        let r = stop(&e, &p, false, m);
        assert_eq!((r.code, r.stdout.as_str()), (0, ""), "{m:?}: {}", r.stderr);
    }
}

#[test]
fn the_retro_comes_first_and_the_report_is_checked_after_it() {
    // PR を作ったセッション: 最初の Stop は振り返りを差し戻す(報告は、その後の出し直しで検査される)。
    let e = Env::new();
    let p = project(&e);
    let ledger = e.home().join(".claude/gh-edit-allow/state/rp1.ledger");
    std::fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    std::fs::write(ledger, "pr acme/x 5\n").unwrap();

    let first = stop(&e, &p, false, Some(NO_PROMPT));
    let reason = block_reason(&first);
    assert!(reason.contains("kind=\"retro\""), "{reason}");
    assert!(!reason.contains("resume-prompt-gate"), "{reason}");

    // 振り返りの上限(3 回)を使い切るまで、振り返りが先に来る。報告の検査の状態は消費されていない。
    let count = e
        .home()
        .join(".local/state/claude/wrapup/resume-prompt/rp1.count");
    assert!(!count.exists(), "{}", count.display());
}

#[test]
fn codex_still_gets_a_decision_block() {
    // Codex が Stop の `additionalContext` を読む記録は無い(未確認)ので、従来どおり block で運ぶ。
    // Codex は同じコマンドを `WRAPUP_TRIAL_AGENT=codex` つきで呼ぶ(`home/modules/agents.nix`)。
    let e = Env::new();
    let p = project(&e);
    let mut c = e.gate();
    c.env("WRAPUP_TRIAL_AGENT", "codex");
    let r = run_raw(c, &input(&p, false, Some(NO_PROMPT)));
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: Value = serde_json::from_str(&r.stdout).unwrap_or_else(|_| panic!("{}", r.stdout));
    assert_eq!(v["decision"], "block", "{}", r.stdout);
    assert!(v["reason"].as_str().unwrap().contains("resume-prompt-gate"));
    assert!(v.get("hookSpecificOutput").is_none(), "{}", r.stdout);
}

#[test]
fn the_retro_is_sent_back_the_same_quiet_way() {
    let e = Env::new();
    let p = project(&e);
    let ledger = e.home().join(".claude/gh-edit-allow/state/rp1.ledger");
    std::fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    std::fs::write(ledger, "pr acme/x 5\n").unwrap();
    let r = stop(&e, &p, false, Some(WITH_PROMPT));
    assert!(block_reason(&r).contains("kind=\"retro\""), "{}", r.stdout);
}
