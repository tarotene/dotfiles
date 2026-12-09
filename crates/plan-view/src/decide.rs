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
//!
//! **端末で決めても、hook は止められない**(2026-12-09 の実測。Claude Code 2.1.322、使い捨てのペインで、`exec` で起動した hook でも)。
//! 以前の S0 の記録(「端末で先に決めると、hook は止められる」)と食い違う。止められるのは、clear context を選んだとき(会話が作り直される)
//! だけだった。そのため、端末での決定は、会話記録(入力の `transcript_path`)で見張る: 待ち始めに、結果のまだない最後の ExitPlanMode の
//! 呼び出し(`tool_use`)の ID を覚え、その ID の `tool_result` が書かれたら、端末で決まったとみなして手を引く。手を引くと、待受けは
//! プロセスがなくなったことで、すぐ `terminal` にし、ページが窓を閉じる。`PermissionRequest` の入力には `tool_use_id` がない
//! (2.1.322 の `executePermissionRequestHooks` は、共通の項目に `tool_name`・`tool_input`・`permission_suggestions` を足すだけ)。
//!
//! **clear context**(端末の「Yes, clear context (N% used) and …」)は、hook の出力では選べない(2.1.322 の `PermissionRequest` の
//! `allow` は `updatedInput`・`updatedPermissions` しか持たず、clear context はダイアログの画面処理の中にある)。そこで、herdr の
//! ペインで動いているときは、hook が端末のダイアログを読んで(`herdr pane read`)選択肢の文言をページに渡し、ページで選ばれたら、
//! ダイアログのカーソルを先頭へ動かして Enter を押す(`herdr pane send-keys`)。2026-12-09 の実測(使い捨てのペイン): 数字キーは
//! 「Tell Claude what to change」の入力欄に入ってしまい、上矢印は先頭から末尾へ回り込む。だから、カーソルの位置を読んでから、
//! 必要な回数だけ上矢印を送り、先頭に来たことを読み戻してから Enter を押す。Enter で、hook は止められる(TERM)。

use crate::serve::{self, Action, Decision};
use crate::Config;
use agent_session::{Agent, HookEvent, Reply};
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// hook の待ちの上限。`agents.nix` の `timeout`(86400 秒 = 1 日)より少し短くして、先に自分で手を引く(時間切れの hook は、出力が
/// 捨てられる)。実際には、待受けの寿命の上限(`serve::MAX_LIFETIME`、20 時間)が先に来る。本人が放っておいても、ページの承認が
/// 無効にならないようにする(ADR-1794 Amendment 4)。
const GIVE_UP: Duration = Duration::from_secs(86_100);

/// 決定を、`PermissionRequest` の hook の出力(JSON の文字列)にする。封筒の形は `agent_session::Reply` が持つ。
/// `tool_input` は、そのまま返す(公式文書: ExitPlanMode は `allow` に `updatedInput` が要る。入力の全体を置き換える)。
/// clear context は、出力を持たない(`None`。hook は端末のダイアログを押し、出力は出さない)。
pub fn decision_output(tool_input: &Value, d: &Decision) -> Option<String> {
    match d.action {
        // モードがなければ、`setMode` を返さない(Plan に入る前のモードに戻る)。`default` も、返す: 開始が auto の session で、
        // `setMode` なしは auto に戻り、`default` を返すと default になる(2026-11-30 の S0)。省いてよいのは「元のモードでよい」だけ。
        Action::Approve => Some(Reply::render_permission_allow(
            tool_input,
            d.mode.as_deref(),
        )),
        Action::Reject => Some(
            Reply::deny(d.message.clone().unwrap_or_default())
                .render(Agent::Claude, HookEvent::PermissionRequest),
        ),
        Action::ClearContext => None,
    }
}

// ── 端末の承認ダイアログ(herdr) ────────────────────────────────────────────────

// ── 会話記録(端末での決定の見張り) ──────────────────────────────────────────────

/// 会話記録の 1 行から、ExitPlanMode の呼び出しの ID と、結果(`tool_result`)の ID を取り出す。
fn transcript_ids(line: &str) -> (Vec<String>, Vec<String>) {
    let mut calls = Vec::new();
    let mut results = Vec::new();
    // 速く読み飛ばす: どちらの語もない行は、JSON として読まない。
    if !line.contains("ExitPlanMode") && !line.contains("tool_result") {
        return (calls, results);
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return (calls, results);
    };
    let Some(items) = v.pointer("/message/content").and_then(Value::as_array) else {
        return (calls, results);
    };
    for c in items {
        match c.get("type").and_then(Value::as_str) {
            Some("tool_use") if c.get("name").and_then(Value::as_str) == Some("ExitPlanMode") => {
                if let Some(id) = c.get("id").and_then(Value::as_str) {
                    calls.push(id.to_string());
                }
            }
            Some("tool_result") => {
                if let Some(id) = c.get("tool_use_id").and_then(Value::as_str) {
                    results.push(id.to_string());
                }
            }
            _ => {}
        }
    }
    (calls, results)
}

/// 会話記録の全文から、結果のまだない最後の ExitPlanMode の呼び出しの ID。
pub fn pending_exit_plan(transcript: &str) -> Option<String> {
    let mut calls = Vec::new();
    let mut done = std::collections::HashSet::new();
    for line in transcript.lines() {
        let (c, r) = transcript_ids(line);
        calls.extend(c);
        done.extend(r);
    }
    calls.into_iter().rev().find(|id| !done.contains(id))
}

/// 会話記録を見張る。`offset` から先の、改行で終わった行だけを読む(書きかけの行は、次に読む)。
struct TranscriptWatch {
    path: std::path::PathBuf,
    /// 結果を待つ ExitPlanMode の呼び出しの ID。まだ書かれていなければ `None`(呼び直すたびに、全文から探し直す)。
    pending: Option<String>,
    offset: u64,
}

impl TranscriptWatch {
    fn new(path: std::path::PathBuf) -> TranscriptWatch {
        TranscriptWatch {
            path,
            pending: None,
            offset: 0,
        }
    }

    /// 端末で決まった(待っている呼び出しの結果が書かれた)なら `true`。読めないときは `false`(見張れないだけで、待ちは続ける)。
    fn settled(&mut self) -> bool {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return false;
        };
        let Some(id) = self.pending.clone() else {
            let mut all = String::new();
            if f.read_to_string(&mut all).is_err() {
                return false;
            }
            self.pending = pending_exit_plan(&all);
            // 読んだところまでを、次の読み始めにする(書きかけの行は、次に読む)。
            self.offset = all.rfind('\n').map_or(0, |i| i as u64 + 1);
            return false;
        };
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return false;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return false;
        }
        let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
            return false;
        };
        self.offset += end as u64 + 1;
        String::from_utf8_lossy(&buf[..=end])
            .lines()
            .any(|l| transcript_ids(l).1.contains(&id))
    }
}

/// 端末の承認ダイアログ(ExitPlanMode)の読み取り結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// 1 番目の選択肢「Yes, clear context (N% used) and …」の文言(折り返しを 1 行に戻したもの)。
    pub clear_label: String,
    /// カーソル(`❯`)がある選択肢の番号(1 から)。
    pub cursor: usize,
}

/// 選択肢の行なら `(カーソルがあるか, 番号, 文言)`。`" ❯ 1. Yes, …"`・`"   2. Yes, …"` の形。
fn option_line(line: &str) -> Option<(bool, usize, &str)> {
    let t = line.trim_start();
    let (cursor, rest) = match t.strip_prefix('❯') {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let dot = rest.find(". ")?;
    let n: usize = rest[..dot].parse().ok()?;
    Some((cursor, n, rest[dot + 2..].trim()))
}

/// ペインの画面の文字から、最後の承認ダイアログを読む。1 番目が clear context の選択肢で、カーソルが見つかるときだけ `Some`。
/// ダイアログは自分で折り返す(`… and use auto` / `mode`)ので、選択肢の行に続く字下げの行を、同じ選択肢の続きとして足す。
pub fn parse_dialog(text: &str) -> Option<Dialog> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .rposition(|l| l.contains("Would you like to proceed?"))?;
    let mut cursor = None;
    let mut first: Option<String> = None;
    let mut current = 0usize;
    for line in &lines[start + 1..] {
        if let Some((here, n, label)) = option_line(line) {
            current = n;
            if here {
                cursor = Some(n);
            }
            if n == 1 {
                first = Some(label.to_string());
            }
        } else if line.trim().is_empty() {
            if current > 0 {
                break; // 選択肢の並びが終わった。
            }
        } else if current == 1 {
            if let Some(f) = first.as_mut() {
                f.push(' ');
                f.push_str(line.trim());
            }
        }
    }
    let clear_label = first.filter(|f| f.starts_with("Yes, clear context"))?;
    Some(Dialog {
        clear_label,
        cursor: cursor?,
    })
}

/// herdr のペインの中で動いていれば、そのペインの ID。
fn herdr_pane() -> Option<String> {
    std::env::var("HERDR_PANE_ID")
        .ok()
        .filter(|p| !p.is_empty())
}

/// herdr の CLI(テストは `PLAN_VIEW_HERDR` で偽物に替える。なければ `HERDR_BIN_PATH`、それもなければ PATH の `herdr`)。
fn herdr_bin() -> String {
    ["PLAN_VIEW_HERDR", "HERDR_BIN_PATH"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "herdr".to_string())
}

/// ペインの画面を読む(`herdr pane read`)。ダイアログは画面の下にあるので、末尾の 60 行で足りる。
fn read_pane(pane: &str) -> Option<String> {
    let out = Command::new(herdr_bin())
        .args([
            "pane",
            "read",
            pane,
            "--source",
            "recent-unwrapped",
            "--lines",
            "60",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// ペインにキーを送る(`herdr pane send-keys`)。
fn send_keys(pane: &str, keys: &[&str]) -> bool {
    Command::new(herdr_bin())
        .args(["pane", "send-keys", pane])
        .args(keys)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// 待受けに、clear context を押せたかを知らせる。
fn clear_done(port: u16, token: &str, ok: bool) {
    let _ = serve::http(
        port,
        "POST",
        &format!("/{token}/clear-done"),
        &[],
        Some(&json!({ "ok": ok }).to_string()),
        Duration::from_secs(2),
    );
}

/// 端末の承認ダイアログで、clear context を押す。カーソルを先頭へ動かし、先頭に来たことを読み戻してから、待受けに「渡った」と
/// 知らせて Enter を押す(Enter で、この hook は止められる)。押せなければ、待受けに「押せなかった」と知らせる。
fn press_clear_context(port: u16, token: &str, pane: &str) {
    let pause = Duration::from_millis(300);
    let Some(d) = read_pane(pane).as_deref().and_then(parse_dialog) else {
        return clear_done(port, token, false);
    };
    if d.cursor > 1 {
        let ups = vec!["up"; d.cursor - 1];
        if !send_keys(pane, &ups) {
            return clear_done(port, token, false);
        }
        std::thread::sleep(pause);
    }
    if read_pane(pane)
        .as_deref()
        .and_then(parse_dialog)
        .map(|d| d.cursor)
        != Some(1)
    {
        return clear_done(port, token, false);
    }
    clear_done(port, token, true);
    if !send_keys(pane, &["enter"]) {
        return clear_done(port, token, false);
    }
    // ふつうは、ここで止められる。止められずにダイアログが残っていれば、押せなかった。
    std::thread::sleep(Duration::from_secs(3));
    if read_pane(pane).as_deref().and_then(parse_dialog).is_some() {
        clear_done(port, token, false);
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
    // herdr のペインで動いていれば、端末のダイアログの clear context の文言を探して、待受けに渡す(見つかるまで、呼び直すたびに)。
    let pane = herdr_pane();
    let mut clear_reported = false;
    // 端末での決定は、会話記録で見張る(hook は、端末で決めても止められない。上の説明)。
    let mut watch = serde_json::from_str::<Value>(stdin)
        .ok()
        .and_then(|v| {
            v.get("transcript_path")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from)
        })
        .map(TranscriptWatch::new);
    let started = Instant::now();
    while started.elapsed() < give_up {
        if watch.as_mut().is_some_and(TranscriptWatch::settled) {
            return; // 端末で決まった。手を引く(待受けは、プロセスがなくなったことで `terminal` にする)。
        }
        if let (Some(p), false) = (pane.as_deref(), clear_reported) {
            if let Some(d) = read_pane(p).as_deref().and_then(parse_dialog) {
                let body = json!({ "label": d.clear_label }).to_string();
                clear_reported = matches!(
                    serve::http(
                        port,
                        "POST",
                        &format!("/{token}/clear-option"),
                        &[],
                        Some(&body),
                        Duration::from_secs(2),
                    ),
                    Some((200, _))
                );
            }
        }
        let Some((200, body)) = serve::http(port, "GET", &wait_path, &[], None, io_timeout) else {
            return; // 待受けがいなくなった。通常の承認の確認へ。
        };
        let Ok(v) = serde_json::from_str::<Value>(&body) else {
            return;
        };
        match v.get("phase").and_then(Value::as_str) {
            Some("decided") => {
                let Some(d) = decision_from_wait(&v) else {
                    return;
                };
                match decision_output(&input.tool_input, &d) {
                    Some(o) => {
                        let _ = write!(out, "{o}");
                    }
                    // clear context: 出力は出さず、端末のダイアログを押す。
                    None => match pane.as_deref() {
                        Some(p) => press_clear_context(port, &token, p),
                        None => clear_done(port, &token, false),
                    },
                }
                return;
            }
            // 端末で決まった・新しい版が出た: 何も出さずに手を引く。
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
        serde_json::from_str(&decision_output(&input(), d).unwrap()).unwrap()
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

    fn tool_use(id: &str, name: &str) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": {}}]}})
            .to_string()
    }

    fn tool_result(id: &str) -> String {
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": "User has approved your plan."}]}})
            .to_string()
    }

    #[test]
    fn the_pending_exit_plan_call_is_the_last_one_without_a_result() {
        let t = [
            tool_use("a", "ExitPlanMode"),
            tool_result("a"),
            tool_use("w", "Write"),
            tool_use("b", "ExitPlanMode"),
            tool_result("w"),
        ]
        .join("\n");
        assert_eq!(pending_exit_plan(&t).as_deref(), Some("b"));
        assert_eq!(pending_exit_plan(&(t + "\n" + &tool_result("b"))), None);
        assert_eq!(pending_exit_plan("not json\n{}"), None);
    }

    #[test]
    fn the_watch_settles_once_the_result_of_the_pending_call_is_appended() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, tool_use("b", "ExitPlanMode") + "\n").unwrap();
        let mut w = TranscriptWatch::new(path.clone());
        assert!(!w.settled()); // 呼び出しを覚える。
        assert_eq!(w.pending.as_deref(), Some("b"));
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        // 書きかけの行(改行がない)は、まだ読まない。
        write!(f, "{}", &tool_result("b")[..10]).unwrap();
        assert!(!w.settled());
        writeln!(f, "{}", &tool_result("b")[10..]).unwrap();
        assert!(w.settled());
    }

    #[test]
    fn clear_context_has_no_hook_output() {
        let d = Decision::parse(br#"{"action":"clear-context"}"#).unwrap();
        assert_eq!(decision_output(&input(), &d), None);
    }

    /// 2026-12-09 に使い捨てのペインで読んだ画面(`herdr pane read --source recent-unwrapped`)の形。
    const DIALOG: &str = r"❯ Plan: create a file
 ───────────
 Claude has written up a plan and is ready to
 execute. Would you like to proceed?

   1. Yes, clear context (4% used) and use auto
      mode
   2. Yes, and use auto mode
 ❯ 3. Yes, manually approve edits
   4. Tell Claude what to change
      shift+tab to approve with this feedback

 ctrl+g to edit in Vim · ~/.claude/plans/plan-
 create-a-file-cosmic-yao.md
";

    #[test]
    fn the_dialog_gives_the_unwrapped_clear_label_and_the_cursor() {
        assert_eq!(
            parse_dialog(DIALOG),
            Some(Dialog {
                clear_label: "Yes, clear context (4% used) and use auto mode".into(),
                cursor: 3,
            })
        );
        let top = DIALOG
            .replace(" ❯ 3.", "   3.")
            .replace("   1. Yes", " ❯ 1. Yes");
        assert_eq!(parse_dialog(&top).map(|d| d.cursor), Some(1));
    }

    #[test]
    fn no_dialog_or_no_clear_option_reads_as_none() {
        assert_eq!(parse_dialog("❯ \n  ⏵⏵ auto mode on\n"), None);
        // clear context の選択肢がない(`showClearContextOnPlanAccept` が偽)ダイアログ。
        let without = " Would you like to proceed?\n\n ❯ 1. Yes, and use auto mode\n   2. Yes, manually approve edits\n";
        assert_eq!(parse_dialog(without), None);
        // カーソルが読めない画面。
        assert_eq!(parse_dialog(&DIALOG.replace('❯', " ")), None);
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
