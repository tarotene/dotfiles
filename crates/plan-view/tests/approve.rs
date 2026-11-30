//! 承認の経路(段6): 実際の `plan-view --serve`(待受け)と `plan-view --decide`(hook)のプロセスを、loopback の TCP でつなぐ。
//! 時間は、環境変数で縮める(待ちの 1 回 300ms、hook の途切れ 1.5 秒、決まったあとの猶予 0.4 秒)。

use plan_view::serve::{http, state_path};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_plan-view"))
}

struct Server {
    child: Child,
    port: u16,
    token: String,
    view_dir: PathBuf,
    state: PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fast(c: &mut Command) -> &mut Command {
    c.env("PLAN_VIEW_WAIT_SLICE_MS", "300")
        .env("PLAN_VIEW_WAIT_GRACE_MS", "1500")
        .env("PLAN_VIEW_FINAL_GRACE_MS", "400")
        .env_remove("SKIP_PLAN_VIEW")
}

fn start_server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let view_dir = dir.path().join("views");
    std::fs::create_dir_all(view_dir.join("serve")).unwrap();
    let html = dir.path().join("page.html");
    std::fs::write(&html, "<!doctype html><title>t</title><p>PAGE-MARKER</p>").unwrap();
    let state = state_path(&view_dir, "sess-a");
    let mut cmd = Command::new(bin());
    cmd.arg("--serve")
        .arg(&html)
        .arg(&state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fast(&mut cmd);
    let child = cmd.spawn().unwrap();
    let start = Instant::now();
    let (port, token) = loop {
        if let Some(s) = plan_view::serve::read_state(&state) {
            break s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "待受けが起動しない"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    Server {
        child,
        port,
        token,
        view_dir,
        state,
        _dir: dir,
    }
}

impl Server {
    fn get(&self, tail: &str) -> Option<(u16, String)> {
        http(
            self.port,
            "GET",
            &format!("/{}/{tail}", self.token),
            &[],
            None,
            Duration::from_secs(3),
        )
    }

    fn phase(&self) -> String {
        let (_, body) = self.get("state").unwrap();
        serde_json::from_str::<Value>(&body).unwrap()["phase"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn wait_phase(&self, want: &str, secs: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            if self.phase() == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!("phase が {want} にならない(いま {})", self.phase());
    }

    /// ブラウザのふりをして、`/decide` に送る。
    fn decide(&self, body: &str, origin: Option<&str>, ctype: &str) -> (u16, Value) {
        let want = format!("http://127.0.0.1:{}", self.port);
        let origin = origin.map_or(want, str::to_string);
        let (code, body) = http(
            self.port,
            "POST",
            &format!("/{}/decide", self.token),
            &[("Origin", &origin), ("Content-Type", ctype)],
            Some(body),
            Duration::from_secs(3),
        )
        .unwrap();
        (code, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    fn browser(&self, body: Value) -> (u16, Value) {
        self.decide(&body.to_string(), None, "application/json")
    }

    /// 終わる(決まったあとの猶予ののち)のを待つ。状態ファイルも消える。
    fn wait_exit(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if self.child.try_wait().unwrap().is_some() {
                assert!(!self.state.exists(), "状態ファイルが消える");
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        panic!("待受けが終わらない");
    }

    fn hook_input(&self) -> String {
        json!({
            "session_id": "sess-a",
            "hook_event_name": "PermissionRequest",
            "tool_name": "ExitPlanMode",
            "tool_input": {"plan": "# P\n\n- x", "planFilePath": "/tmp/p.md"},
        })
        .to_string()
    }

    fn spawn_decide(&self) -> Child {
        let mut cmd = Command::new(bin());
        cmd.arg("--decide")
            .env("PLAN_VIEW_DIR", &self.view_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        fast(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(self.hook_input().as_bytes()).unwrap();
        drop(stdin);
        child
    }
}

fn stdout_of(child: Child) -> (bool, String) {
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// 生のリクエストを送り、レスポンス全体(ヘッダ込み)を読む。
fn raw(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn the_page_is_served_with_a_strict_csp_and_the_routes_are_guarded() {
    let srv = start_server();
    let page = raw(
        srv.port,
        &format!(
            "GET /{}/ HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            srv.token, srv.port
        ),
    );
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("PAGE-MARKER"));
    // ページの外への通信を止める(プランの中身を、どこにも送らない)。
    let csp = page
        .lines()
        .find(|l| l.starts_with("Content-Security-Policy:"))
        .expect("CSP");
    assert!(
        csp.contains("default-src 'none'") && csp.contains("connect-src 'self'"),
        "{csp}"
    );
    assert!(page.contains("Cache-Control: no-store"));

    // 合言葉が違う・Host が違う(DNS の書き換え)は、通さない。
    let (c, _) = http(
        srv.port,
        "GET",
        "/0123456789abcdef0123456789abcdef/",
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 404);
    let bad_host = raw(
        srv.port,
        &format!(
            "GET /{}/state HTTP/1.1\r\nHost: evil.example:{}\r\nConnection: close\r\n\r\n",
            srv.token, srv.port
        ),
    );
    assert!(bad_host.starts_with("HTTP/1.1 400"), "{bad_host}");

    // /decide: まだ承認できない(checking)・Origin が違う・Content-Type が JSON でない・本文が読めない。
    let ok_body = json!({"action": "approve"}).to_string();
    let (c, v) = srv.decide(&ok_body, None, "application/json");
    assert_eq!(c, 409, "{v}");
    assert_eq!(v["phase"], "checking");
    let (c, _) = srv.decide(&ok_body, Some("http://evil.example"), "application/json");
    assert_eq!(c, 403);
    let (c, _) = srv.decide(&ok_body, None, "text/plain");
    assert_eq!(c, 415);
    let (c, _) = srv.decide("{nope", None, "application/json");
    assert_eq!(c, 400);
    let (c, v) = srv.decide(
        &json!({"action": "reject", "message": " "}).to_string(),
        None,
        "application/json",
    );
    assert_eq!(c, 400);
    assert!(v["error"].as_str().unwrap().contains("空"));
    assert_eq!(srv.phase(), "checking", "拒否された要求で、状態は動かない");
}

#[test]
fn approving_in_the_browser_reaches_the_hook_output_with_the_chosen_mode() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5); // hook が待ち始めた = 検査を通った
    let (c, v) = srv.browser(json!({"action": "approve", "mode": "acceptEdits"}));
    assert_eq!(c, 200, "{v}");
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(
        v,
        json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {
            "behavior": "allow",
            "updatedInput": {"plan": "# P\n\n- x", "planFilePath": "/tmp/p.md"},
            "updatedPermissions": [{"type": "setMode", "mode": "acceptEdits", "destination": "session"}]
        }}})
    );
    assert_eq!(srv.phase(), "decided");
    // 2 回目の決定は、通さない。
    let (c, v) = srv.browser(json!({"action": "reject", "message": "後から"}));
    assert_eq!(c, 409);
    assert_eq!(v["error"], "すでに決まっています");
    srv.wait_exit();
}

#[test]
fn rejecting_in_the_browser_sends_the_message_back_as_a_deny() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) =
        srv.browser(json!({"action": "reject", "message": "プランへのフィードバック: D2 は NG"}));
    assert_eq!(c, 200);
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(
        v,
        json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {
            "behavior": "deny", "message": "プランへのフィードバック: D2 は NG"
        }}})
    );
    srv.wait_exit();
}

/// モードを選ばない承認(ページの「Plan に入る前のモードに戻す」)は、`setMode` を返さない。
#[test]
fn approving_without_a_mode_returns_no_set_mode() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    srv.browser(json!({"action": "approve", "mode": ""}));
    let (_, out) = stdout_of(hook);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["hookSpecificOutput"]["decision"]["behavior"], "allow");
    assert!(v["hookSpecificOutput"]["decision"]
        .get("updatedPermissions")
        .is_none());
    srv.wait_exit();
}

/// 3 つのモードは、どれも `setMode`(`destination: session`)になる。`default` も省かない(開始が auto の session で、省くと auto に戻る)。
#[test]
fn each_chosen_mode_reaches_the_hook_as_a_set_mode() {
    for mode in ["default", "acceptEdits", "auto"] {
        let mut srv = start_server();
        let hook = srv.spawn_decide();
        srv.wait_phase("awaiting", 5);
        let (c, v) = srv.browser(json!({"action": "approve", "mode": mode}));
        assert_eq!(c, 200, "{mode}: {v}");
        let (_, out) = stdout_of(hook);
        let v: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(
            v["hookSpecificOutput"]["decision"]["updatedPermissions"],
            json!([{"type": "setMode", "mode": mode, "destination": "session"}]),
            "{mode}"
        );
        srv.wait_exit();
    }
}

/// 実測していないモードは、決定にならない(閉語彙。ADR-1794 D4)。
#[test]
fn a_mode_outside_the_closed_set_is_refused_and_decides_nothing() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    for mode in ["bypassPermissions", "plan", "dontAsk"] {
        let (c, _) = srv.browser(json!({"action": "approve", "mode": mode}));
        assert_eq!(c, 400, "{mode}");
        assert_eq!(srv.phase(), "awaiting", "{mode}");
    }
    // 閉語彙の中のモードなら、そのあとでも通る。
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "auto"}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert!(out.contains("\"auto\""));
    srv.wait_exit();
}

#[test]
fn when_the_hook_goes_away_the_page_learns_it_was_decided_in_the_terminal() {
    let mut srv = start_server();
    let mut hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    // 端末で先に決めると、hook は止められる(S0 の実測)。
    hook.kill().unwrap();
    let _ = hook.wait();
    srv.wait_phase("terminal", 6);
    // もう決定を受ける相手がいないので、ボタンは通さない。
    let (c, v) = srv.browser(json!({"action": "approve"}));
    assert_eq!(c, 409);
    assert_eq!(v["phase"], "terminal");
    srv.wait_exit();
}

#[test]
fn a_newer_version_supersedes_and_the_waiting_hook_withdraws_silently() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = http(
        srv.port,
        "POST",
        &format!("/{}/supersede", srv.token),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 200);
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    assert_eq!(out, "", "手を引くときは、何も出さない(通常の確認へ)");
    srv.wait_phase("superseded", 3);
    srv.wait_exit();
}

#[test]
fn decide_prints_nothing_without_a_server_or_for_other_tools_or_with_the_hatch() {
    let dir = tempfile::tempdir().unwrap();
    let run = |stdin: &str, skip: bool| {
        let mut cmd = Command::new(bin());
        cmd.arg("--decide")
            .env("PLAN_VIEW_DIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        fast(&mut cmd);
        if skip {
            cmd.env("SKIP_PLAN_VIEW", "1");
        }
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        stdout_of(child)
    };
    let input = json!({"session_id": "no-server", "tool_name": "ExitPlanMode", "tool_input": {"plan": "x"}}).to_string();
    // 待受けがない。
    assert_eq!(run(&input, false), (true, String::new()));
    // 壊れた入力・別の道具。
    assert_eq!(run("not json", false), (true, String::new()));
    let other =
        json!({"session_id": "no-server", "tool_name": "Bash", "tool_input": {}}).to_string();
    assert_eq!(run(&other, false), (true, String::new()));
    // 逃げ道(`SKIP_PLAN_VIEW=1`)があっても、待受けを呼ばない。
    let srv = start_server();
    let mut cmd = Command::new(bin());
    cmd.arg("--decide")
        .env("PLAN_VIEW_DIR", &srv.view_dir)
        .env("SKIP_PLAN_VIEW", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(srv.hook_input().as_bytes())
        .unwrap();
    assert_eq!(stdout_of(child), (true, String::new()));
    assert_eq!(
        srv.phase(),
        "checking",
        "逃げ道のとき、hook は待受けに触れない"
    );
}
