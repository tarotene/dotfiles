//! `plan-view --decide`(`PermissionRequest` / `ExitPlanMode` の hook。段6)。
//!
//! gate を全部通ったあと(= 承認の確認を出す直前)に呼ばれ、ブラウザのページ(手元の待受け。`serve.rs`)で本人が決めるのを
//! 待ち、決まったら、その決定を hook の出力にして返す。**出力するのは、本人が画面のボタンを押したときだけ**。それ以外
//! (待受けがない・端末で先に決めた・時間切れ・逃げ道・入力が読めない)は、**何も出さずに exit 0** で、通常の承認の確認に進む。
//!
//! S0 の実測(Claude Code 2.1.322、2026-11-30。`docs/agents/plan-view.md`):
//! - `allow` + `updatedInput`(`tool_input` をそのまま)で承認になり、確認は出ない。`updatedPermissions` の `setMode` で、
//!   承認後のモード(`default`・`acceptEdits`、2026-11-30 の S0 で `auto` も)を選べる。`setMode` を返さなければ、Plan に入る前のモードに戻る。
//! - `deny` + `message` は、Claude に届き、plan mode に残って、直して出し直す。
//! - hook が待っている間も、端末の承認の確認は出ている。端末で先に決めると、hook は止められる(出力は読まれない)。
//!   確認が出ているところへ、hook が `allow` を返すと、確認は消えて承認される。

use crate::serve::{self, Action, Decision};
use crate::Config;
use agent_session::{Agent, HookEvent, Reply};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// hook の待ちの上限。`agents.nix` の `timeout`(900 秒)より少し短くして、先に自分で手を引く(時間切れの hook は、出力が捨てられる)。
const GIVE_UP: Duration = Duration::from_secs(870);

/// 決定を、`PermissionRequest` の hook の出力(JSON の文字列)にする。封筒の形は `agent_session::Reply` が持つ。
/// `tool_input` は、そのまま返す(公式文書: ExitPlanMode は `allow` に `updatedInput` が要る。入力の全体を置き換える)。
pub fn decision_output(tool_input: &Value, d: &Decision) -> String {
    match d.action {
        // モードがなければ、`setMode` を返さない(Plan に入る前のモードに戻る)。`default` も、返す: 開始が auto の session で、
        // `setMode` なしは auto に戻り、`default` を返すと default になる(2026-11-30 の S0)。省いてよいのは「元のモードでよい」だけ。
        Action::Approve => Reply::render_permission_allow(tool_input, d.mode.as_deref()),
        Action::Reject => Reply::deny(d.message.clone().unwrap_or_default())
            .render(Agent::Claude, HookEvent::PermissionRequest),
    }
}

/// 待受けの `/wait` の返事(JSON)から、決定を取る。決まっていなければ `None`。
fn decision_from_wait(v: &Value) -> Option<Decision> {
    if v.get("phase").and_then(Value::as_str) != Some("decided") {
        return None;
    }
    let body = json!({
        "action": v.get("action")?,
        "mode": v.get("mode").cloned().unwrap_or(Value::Null),
        "message": v.get("message").cloned().unwrap_or(Value::Null),
    });
    Decision::parse(body.to_string().as_bytes()).ok()
}

/// `plan-view --decide` の本体。標準出力に書くのは、決定があったときの 1 行(JSON)だけ。
pub fn run_decide(cfg: &Config, stdin: &str) {
    run_decide_with(cfg, stdin, GIVE_UP, &mut std::io::stdout());
}

/// [`run_decide`] の、出力先と待ちの上限を替えられる版(テスト用)。
pub fn run_decide_with(cfg: &Config, stdin: &str, give_up: Duration, out: &mut dyn std::io::Write) {
    // エスケープハッチ(`plan-view` と同じ。skip ファイルか `SKIP_PLAN_VIEW=1`)。
    if agent_session::escape::PLAN_VIEW
        .active(Some(&cfg.view_dir), None)
        .is_some()
    {
        return;
    }
    let Some(input) = agent_session::HookInput::parse(stdin) else {
        return;
    };
    if input.tool_name != "ExitPlanMode" || input.session_id.is_empty() {
        return;
    }
    let key = crate::versions::safe_key(&agent_session::ledger::sanitize_session_id(
        &input.session_id,
    ));
    let Some((port, token)) = serve::read_state(&serve::state_path(&cfg.view_dir, &key)) else {
        return; // 待受けがない(ページを配っていない)。通常の承認の確認へ。
    };
    let slice = serve::wait_slice();
    let io_timeout = slice + Duration::from_secs(3);
    // 待ち始めた、と待受けに伝える。ここで、ページの承認のボタンが有効になる。
    // 自分のプロセス ID を伝える: 端末で先に決められて止められたとき、待受けが `/wait` の途切れを待たずに気づく。
    let pid_body = json!({ "pid": std::process::id() }).to_string();
    let Some((200, awaiting)) = serve::http(
        port,
        "POST",
        &format!("/{token}/awaiting"),
        &[],
        Some(&pid_body),
        Duration::from_secs(2),
    ) else {
        return;
    };
    // 待ち始めたときの版。以後の `/wait` に付け、版が替わったら(新しい版が出たら)、待受けが `superseded` を返して、手を引く。
    let wait_path = match serde_json::from_str::<Value>(&awaiting)
        .ok()
        .and_then(|v| v.get("version").and_then(Value::as_u64))
    {
        Some(version) => format!("/{token}/wait?v={version}"),
        None => format!("/{token}/wait"),
    };
    let started = Instant::now();
    while started.elapsed() < give_up {
        let Some((200, body)) = serve::http(port, "GET", &wait_path, &[], None, io_timeout) else {
            return; // 待受けがいなくなった。通常の承認の確認へ。
        };
        let Ok(v) = serde_json::from_str::<Value>(&body) else {
            return;
        };
        match v.get("phase").and_then(Value::as_str) {
            Some("decided") => {
                if let Some(d) = decision_from_wait(&v) {
                    let _ = write!(out, "{}", decision_output(&input.tool_input, &d));
                }
                return;
            }
            // 端末で決まった・新しい版が出た・時間切れ: 何も出さずに手を引く。
            Some("terminal") | Some("superseded") => return,
            _ => {} // awaiting(まだ決まっていない)。呼び直す。
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> Value {
        json!({"plan": "# P\n\n- x", "planFilePath": "/tmp/p.md"})
    }

    /// 決定の出力(JSON の文字列)を、値にして返す。
    fn out(d: &Decision) -> Value {
        serde_json::from_str(&decision_output(&input(), d)).unwrap()
    }

    #[test]
    fn approve_echoes_the_whole_input_and_sets_no_mode_when_none_is_chosen() {
        // `Decision::parse` は、モードのない承認を作らない(ページは出さない)。出力の側は、`None` なら `setMode` を返さない
        // (`agent_session::Reply` の契約。Plan に入る前のモードに戻る)ことを、直接つくった値で確かめておく。
        let d = Decision {
            action: Action::Approve,
            mode: None,
            message: None,
        };
        assert_eq!(
            out(&d),
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {
                "behavior": "allow",
                "updatedInput": {"plan": "# P\n\n- x", "planFilePath": "/tmp/p.md"}
            }}})
        );
    }

    /// `default` は、省かずに返す。開始が auto の session で、省くと auto に戻り、返すと default になる(2026-11-30 の S0)。
    #[test]
    fn approve_with_default_mode_sets_it_explicitly() {
        let d = Decision::parse(br#"{"action":"approve","mode":"default"}"#).unwrap();
        assert_eq!(
            out(&d)["hookSpecificOutput"]["decision"]["updatedPermissions"],
            json!([{"type": "setMode", "mode": "default", "destination": "session"}])
        );
    }

    #[test]
    fn approve_with_auto_mode_sets_the_session_mode() {
        let d = Decision::parse(br#"{"action":"approve","mode":"auto"}"#).unwrap();
        let dec = &out(&d)["hookSpecificOutput"]["decision"];
        assert_eq!(dec["behavior"], "allow");
        assert_eq!(
            dec["updatedPermissions"],
            json!([{"type": "setMode", "mode": "auto", "destination": "session"}])
        );
    }

    #[test]
    fn approve_with_accept_edits_sets_the_session_mode() {
        let d = Decision::parse(br#"{"action":"approve","mode":"acceptEdits"}"#).unwrap();
        let dec = &out(&d)["hookSpecificOutput"]["decision"];
        assert_eq!(dec["behavior"], "allow");
        assert_eq!(
            dec["updatedPermissions"],
            json!([{"type": "setMode", "mode": "acceptEdits", "destination": "session"}])
        );
    }

    #[test]
    fn reject_carries_the_message_and_no_input() {
        let d = Decision::parse(r#"{"action":"reject","message":"D2 は NG"}"#.as_bytes()).unwrap();
        assert_eq!(
            out(&d),
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {
                "behavior": "deny", "message": "D2 は NG"
            }}})
        );
    }

    #[test]
    fn wait_reply_becomes_a_decision_only_when_decided() {
        assert_eq!(decision_from_wait(&json!({"phase": "awaiting"})), None);
        assert_eq!(decision_from_wait(&json!({"phase": "terminal"})), None);
        let d = decision_from_wait(&json!({"phase": "decided", "action": "approve", "mode": "acceptEdits", "message": null})).unwrap();
        assert_eq!(d.action, Action::Approve);
        assert_eq!(d.mode.as_deref(), Some("acceptEdits"));
        let r = decision_from_wait(
            &json!({"phase": "decided", "action": "reject", "mode": null, "message": "直して"}),
        )
        .unwrap();
        assert_eq!(r.message.as_deref(), Some("直して"));
        // 決まったと言いながら読めない返事は、決定にしない(何も出さずに、通常の確認へ)。
        assert_eq!(
            decision_from_wait(&json!({"phase": "decided", "action": "weird"})),
            None
        );
    }
}
