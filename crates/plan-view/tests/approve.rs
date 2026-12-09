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
        // ページが `/state` を読んでから、窓が開いているとみなす時間(既定は 75 秒)。
        .env("PLAN_VIEW_PAGE_ALIVE_MS", "600")
        .env_remove("SKIP_PLAN_VIEW")
        // テストは herdr のペインの中で走ることがある。本物の herdr を呼ばないよう、ペインの外として動かす
        // (clear context のテストは、偽の herdr とペインの ID を、あとから付ける)。
        .env_remove("HERDR_PANE_ID")
        .env_remove("PLAN_VIEW_HERDR")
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

    /// いまの版(`/state` の `version`)。
    fn version(&self) -> u64 {
        let (_, body) = self.get("state").unwrap();
        serde_json::from_str::<Value>(&body).unwrap()["version"]
            .as_u64()
            .unwrap()
    }

    /// ブラウザのふりをして、いまの版のページから送る(版を付ける)。版を決めたいときは、`body` に `version` を入れる。
    fn browser(&self, mut body: Value) -> (u16, Value) {
        if body.get("version").is_none() {
            body["version"] = json!(self.version());
        }
        self.decide(&body.to_string(), None, "application/json")
    }

    /// 同じ置き場に、新しい版のページを置いて、`replace` する。`(状態コード, 返事)`。
    fn replace_with(&self, name: &str, text: &str) -> (u16, Value) {
        let path = self.dir_path().join(name);
        std::fs::write(&path, format!("<!doctype html><head></head><p>{text}</p>")).unwrap();
        self.replace_path(&path.to_string_lossy())
    }

    fn replace_path(&self, path: &str) -> (u16, Value) {
        let (code, body) = http(
            self.port,
            "POST",
            &format!("/{}/replace", self.token),
            &[],
            Some(&json!({ "html": path }).to_string()),
            Duration::from_secs(3),
        )
        .unwrap();
        (code, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    fn dir_path(&self) -> PathBuf {
        self._dir.path().to_path_buf()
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
        self.spawn_decide_with(&[])
    }

    /// `envs` を足して、hook を起動する(clear context のテストが、偽の herdr とペインの ID を渡す)。
    fn spawn_decide_with(&self, envs: &[(&str, &std::path::Path)]) -> Child {
        self.spawn_decide_input(&self.hook_input(), envs)
    }

    /// 入力を替えて、hook を起動する。
    fn spawn_decide_input(&self, input: &str, envs: &[(&str, &std::path::Path)]) -> Child {
        let mut cmd = Command::new(bin());
        cmd.arg("--decide")
            .env("PLAN_VIEW_DIR", &self.view_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        fast(&mut cmd);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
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
    let ok_body = json!({"action": "approve", "mode": "default", "version": 1}).to_string();
    let (c, v) = srv.decide(&ok_body, None, "application/json");
    assert_eq!(c, 409, "{v}");
    assert_eq!(v["phase"], "checking");
    assert!(v["error"].as_str().unwrap().contains("gate"), "{v}");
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

/// モードのない承認は、決定にならない(ページは「Plan に入る前のモード」の選択肢を出さない。ADR-1794 Amendment 3)。
/// 開始のモード次第で結果が変わる承認を、待受けの側でも作れないようにする。
#[test]
fn approving_without_a_mode_is_refused_and_decides_nothing() {
    let srv = start_server();
    let mut hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    for body in [
        json!({"action": "approve"}),
        json!({"action": "approve", "mode": ""}),
        json!({"action": "approve", "mode": null}),
    ] {
        let (c, v) = srv.browser(body.clone());
        assert_eq!(c, 400, "{body}: {v}");
        assert!(v["error"].as_str().unwrap().contains("モード"), "{v}");
        assert_eq!(srv.phase(), "awaiting", "{body}");
    }
    // 待っている hook は、片づける(ゾンビを残さない)。
    hook.kill().unwrap();
    let _ = hook.wait();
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
    let killed = Instant::now();
    hook.kill().unwrap();
    let _ = hook.wait();
    srv.wait_phase("terminal", 6);
    // hook の pid が消えたことで知る: `/wait` の途切れ(テストでは 1.5 秒)を待たない。
    assert!(
        killed.elapsed() < Duration::from_millis(1200),
        "hook が止められたら、途切れを待たずに terminal になる: {:?}",
        killed.elapsed()
    );
    // もう決定を受ける相手がいないので、ボタンは通さない。
    let (c, v) = srv.browser(json!({"action": "approve", "mode": "default"}));
    assert_eq!(c, 409);
    assert_eq!(v["phase"], "terminal");
    srv.wait_exit();
}

fn state_of(srv: &Server) -> Value {
    let (_, body) = srv.get("state").unwrap();
    serde_json::from_str(&body).unwrap()
}

/// 「押された」と「hook に渡った」は別。hook が決定を受け取ると、`/state` は `delivered: true` を返す(ページは、そう分かってから窓を閉じる)。
#[test]
fn a_decision_is_delivered_once_the_hook_has_received_it() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "auto"}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert!(out.contains("\"allow\""), "{out}");
    let st = state_of(&srv);
    assert_eq!(st["phase"], "decided", "{st}");
    assert_eq!(st["delivered"], true, "{st}");
    srv.wait_exit();
}

/// 受け取る hook がいないのに押された決定は、「決まった」のままにしない: 渡らないまま猶予(テストでは 1.5 秒)を過ぎたら、
/// `terminal` に直す(ページは、窓を閉じずに「端末で決めてください」と出す)。
#[test]
fn a_decision_nobody_received_falls_back_to_terminal() {
    let mut srv = start_server();
    // hook の代わりに、承認を待ち始めた、と伝えるだけで、`/wait` を呼ばない(決定を受け取る相手がいない)。
    let (c, _) = http(
        srv.port,
        "POST",
        &format!("/{}/awaiting", srv.token),
        &[],
        None,
        Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(c, 200);
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "default"}));
    assert_eq!(c, 200);
    let st = state_of(&srv);
    assert_eq!(st["phase"], "decided", "{st}");
    assert_eq!(st["delivered"], false, "{st}");
    srv.wait_phase("terminal", 6);
    let st = state_of(&srv);
    assert!(st.get("action").is_none(), "渡らなかった決定は捨てる: {st}");
    assert!(st.get("delivered").is_none(), "{st}");
    // もう一度は、押せない。
    let (c, v) = srv.browser(json!({"action": "approve", "mode": "default"}));
    assert_eq!(c, 409, "{v}");
    srv.wait_exit();
}

/// 新しい版(`replace`)は、前の版の「渡った」を引き継がない。
#[test]
fn replacing_forgets_that_the_previous_decision_was_delivered() {
    let srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    srv.browser(json!({"action": "reject", "message": "D1 は NG"}));
    let _ = stdout_of(hook);
    assert_eq!(state_of(&srv)["delivered"], true);
    srv.get("state").unwrap();
    assert_eq!(srv.replace_with("p2.html", "V2").0, 200);
    let st = state_of(&srv);
    assert_eq!(st["phase"], "checking", "{st}");
    assert!(st.get("delivered").is_none(), "{st}");
}

/// `supersede` は、この待受けを終わらせる(テストの片づけ・手での停止)。待っている hook は、何も出さずに手を引く。
#[test]
fn superseding_ends_the_server_and_the_waiting_hook_withdraws_silently() {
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

/// 新しい版(`replace`)で、ページと版が替わり、前の版を待っていた hook は、何も出さずに手を引く。待受けは、終わらない(同じ窓を更新する)。
#[test]
fn replacing_swaps_the_page_and_the_version_and_the_old_hook_withdraws_silently() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    assert_eq!(srv.version(), 1);
    let (c, v) = srv.replace_with("page2.html", "PAGE-V2");
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["version"], 2);
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    assert_eq!(out, "", "前の版を待っていた hook は、何も出さずに手を引く");
    // 段階は checking に戻り、新しいページが、新しい版つきで配られる。
    assert_eq!(srv.phase(), "checking");
    let page = raw(
        srv.port,
        &format!(
            "GET /{}/ HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            srv.token, srv.port
        ),
    );
    assert!(
        page.contains("PAGE-V2") && !page.contains("PAGE-MARKER"),
        "{page}"
    );
    assert!(
        page.contains("<meta name=\"plan-view-version\" content=\"2\">"),
        "ページが、自分の版を読める: {page}"
    );
    // 新しい版の hook は、新しい版を待って、決定を受け取れる。
    let hook2 = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "default"}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook2);
    assert!(out.contains("\"allow\""), "{out}");
    srv.wait_exit();
}

/// `replace` が受けるのは、最初のページと同じ置き場の、実在するファイルだけ(外のファイルを読ませない)。
#[test]
fn replace_refuses_files_outside_the_pages_directory() {
    let srv = start_server();
    // 置き場の外(絶対パス・`..`・外を指すシンボリックリンク)。
    let (c, _) = srv.replace_path("/etc/hostname");
    assert_eq!(c, 403);
    let via_dotdot = srv.dir_path().join("views/../page.html");
    // `..` を含んでも、正規化すれば同じ置き場の page.html。これは通る(置き場の外ではない)。
    let (c, _) = srv.replace_path(&via_dotdot.to_string_lossy());
    assert_eq!(c, 200);
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.html");
    std::fs::write(&secret, "SECRET").unwrap();
    let link = srv.dir_path().join("link.html");
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    let (c, _) = srv.replace_path(&link.to_string_lossy());
    assert_eq!(c, 403, "外を指すシンボリックリンクは、正規化して外と分かる");
    let (c, _) = srv.replace_path(&srv.dir_path().join("nowhere.html").to_string_lossy());
    assert_eq!(c, 404);
    // ディレクトリ(ファイルでない)・html の欠けた本文。
    let (c, _) = srv.replace_path(&srv.dir_path().to_string_lossy());
    assert_eq!(c, 403, "置き場そのものは、置き場の直下のファイルではない");
    let (c, _) = http(
        srv.port,
        "POST",
        &format!("/{}/replace", srv.token),
        &[],
        Some("{}"),
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 400);
    // 合言葉が違えば、届かない。
    let (c, _) = http(
        srv.port,
        "POST",
        "/0123456789abcdef0123456789abcdef/replace",
        &[],
        Some(&json!({"html": srv.dir_path().join("page.html")}).to_string()),
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 404);
}

/// 旧版のページから送った決定は、新版が承認を待っていても、通さない(版が `/wait` だけにあると、読んでいない新版が承認される)。
/// `replace` の前に送った決定は、新版に持ち越さない。どちらの順序でも、決定は、ページが表示している版にだけ効く。
#[test]
fn a_decision_from_an_older_page_never_approves_a_newer_version() {
    // (a) replace のあとに、旧版のページから届く。新版は、承認を待っている。
    let mut srv = start_server();
    assert_eq!(srv.replace_with("page2.html", "PAGE-V2").0, 200);
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, v) = srv.browser(json!({"action": "approve", "mode": "default", "version": 1}));
    assert_eq!(c, 409, "{v}");
    assert_eq!(v["version"], 2);
    assert_eq!(srv.phase(), "awaiting", "旧版の要求で、決まらない");
    // 版のない本文も、受けない。
    let (c, _) = srv.decide(
        &json!({"action": "approve", "mode": "default"}).to_string(),
        None,
        "application/json",
    );
    assert_eq!(c, 409);
    assert_eq!(srv.phase(), "awaiting");
    // いまの版のページからなら、通る。
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "default", "version": 2}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert!(out.contains("\"allow\""), "{out}");
    srv.wait_exit();

    // (b) 決定のあとに replace する。決定は新版に持ち越さず、旧版のページからの再送も通らない。
    let srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = srv.browser(json!({"action": "reject", "message": "D1 は NG", "version": 1}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert!(out.contains("\"deny\""), "{out}");
    assert_eq!(srv.replace_with("page2.html", "PAGE-V2").0, 200);
    let (_, state) = srv.get("state").unwrap();
    let state: Value = serde_json::from_str(&state).unwrap();
    assert_eq!(state["phase"], "checking", "新版は、前の決定を引き継がない");
    assert!(state.get("action").is_none(), "{state}");
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "default", "version": 1}));
    assert_eq!(c, 409, "旧版のページの再送は、通らない");
    assert_eq!(srv.phase(), "checking");
}

/// 窓が開いているか(`alive`)は、ページが `/state` を読んでいることと、`bye`(窓が閉じた合図)がないことで決まる。
#[test]
fn replace_tells_whether_a_window_is_open() {
    let srv = start_server();
    // ページが読んでいる間は、窓がある。
    srv.get("state").unwrap();
    assert_eq!(srv.replace_with("p2.html", "V2").1["alive"], true);
    // 読みが途切れて、窓が開いているとみなす時間(テストでは 0.6 秒)を過ぎると、窓はない。
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(srv.replace_with("p3.html", "V3").1["alive"], false);
    // 窓が閉じた合図(`bye`)があれば、読みの直後でも、窓はない。
    srv.get("state").unwrap();
    let (c, _) = http(
        srv.port,
        "POST",
        &format!("/{}/bye", srv.token),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 200);
    assert_eq!(srv.replace_with("p4.html", "V4").1["alive"], false);
    // もう一度読めば、窓がある(窓を再読み込みした)。
    srv.get("state").unwrap();
    assert_eq!(srv.replace_with("p5.html", "V5").1["alive"], true);
}

/// 決まったあとも、窓が開いている間は、待受けは残る(次の版を、同じ窓で受ける)。窓が閉じれば、猶予のあとに終わる。
#[test]
fn after_a_decision_the_server_stays_while_a_window_is_open_and_ends_when_it_is_gone() {
    let mut srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = srv.browser(json!({"action": "reject", "message": "D2 は NG"}));
    assert_eq!(c, 200);
    let _ = stdout_of(hook);
    // 窓が読み続けている間(猶予 0.4 秒より長く)は、終わらない。
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1800) {
        srv.get("state").unwrap();
        assert!(
            srv.child.try_wait().unwrap().is_none(),
            "窓が開いている間は残る"
        );
        std::thread::sleep(Duration::from_millis(150));
    }
    // 窓が消えれば(読みが止まれば)、猶予のあとに終わる。
    srv.wait_exit();
}

/// 差し戻しが渡ったあと、窓は自分で閉じる手順に入る。閉じ終わる(`bye`)前に直した版が来ても、同じ待受けで受け、窓は「ない」と答えて、
/// 新しい窓を開かせる(閉じかけの窓を「開いている」とみなすと、直した版の窓が開かない。2026-12-09 の実測)。
#[test]
fn the_revised_plan_after_a_rejection_goes_to_the_same_server_and_a_new_window() {
    let srv = start_server();
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    let (c, _) = srv.browser(json!({"action": "reject", "message": "D2 は NG"}));
    assert_eq!(c, 200);
    let _ = stdout_of(hook);
    srv.get("state").unwrap(); // 窓は、まだ閉じ終わっていない
    let (c, v) = srv.replace_with("page2.html", "PAGE-REVISED");
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["alive"], false, "閉じかけの窓は使わず、新しい窓で開く");
    assert_eq!(v["version"], 2);
    assert_eq!(srv.phase(), "checking");
    // 新しい窓が読めば、その窓は「開いている」。次の版(gate の差し戻しなど)は、その窓が自分で更新する。
    srv.get("state").unwrap();
    let (_, v) = srv.replace_with("page3.html", "PAGE-3");
    assert_eq!(v["alive"], true, "{v}");
}

/// 端末で決まったら(hook がいなくなったら)、窓は閉じる手順に入る。直した版は、新しい窓で開く。
#[test]
fn after_a_decision_in_the_terminal_the_revised_plan_opens_a_new_window() {
    let srv = start_server();
    let mut hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    hook.kill().unwrap();
    let _ = hook.wait();
    srv.wait_phase("terminal", 5); // ページは、ここで窓を閉じる
    let (_, v) = srv.replace_with("page2.html", "PAGE-REVISED");
    assert_eq!(v["alive"], false, "{v}");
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

// ── clear context(端末のダイアログを、偽の herdr で押す) ─────────────────────────

/// 偽の herdr。`pane read` は、承認ダイアログ(カーソルは `cursor` のファイルの番号)を出し、`pane send-keys` は、キーを `keys` に
/// 書き足して、`up` でカーソルを上へ(先頭から末尾へ回り込む。2026-12-09 の実測のとおり)、`enter` でダイアログを消す。
/// `fail-keys` のファイルがあれば、`send-keys` は失敗する。
struct FakeHerdr {
    dir: tempfile::TempDir,
}

impl FakeHerdr {
    fn new(cursor: u32) -> FakeHerdr {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("cursor"), format!("{cursor}\n")).unwrap();
        let script = format!(
            r#"#!/bin/sh
d='{dir}'
case "$1 $2" in
"pane read")
  if [ -f "$d/gone" ]; then printf '❯ \n  auto mode on\n'; exit 0; fi
  c=$(cat "$d/cursor")
  printf ' Claude has written up a plan and is ready to\n execute. Would you like to proceed?\n\n'
  for i in 1 2 3 4; do
    m='  '; [ "$i" = "$c" ] && m='❯ '
    case $i in
      1) t='Yes, clear context (4% used) and use auto';;
      2) t='Yes, and use auto mode';;
      3) t='Yes, manually approve edits';;
      4) t='Tell Claude what to change';;
    esac
    printf ' %s%s. %s\n' "$m" "$i" "$t"
    [ "$i" = 1 ] && printf '      mode\n'
  done
  printf '\n ctrl+g to edit in Vim\n'
  ;;
"pane send-keys")
  [ -f "$d/fail-keys" ] && exit 1
  shift 3
  for k in "$@"; do
    echo "$k" >> "$d/keys"
    c=$(cat "$d/cursor")
    case $k in
      up) c=$((c-1)); [ "$c" -lt 1 ] && c=4; echo "$c" > "$d/cursor";;
      enter) : > "$d/gone";;
    esac
  done
  ;;
*) exit 2;;
esac
"#,
            dir = d.display()
        );
        let bin = d.join("herdr");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        FakeHerdr { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn keys(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("keys"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn spawn(&self, srv: &Server) -> Child {
        let bin = self.path("herdr");
        srv.spawn_decide_with(&[
            ("PLAN_VIEW_HERDR", bin.as_path()),
            ("HERDR_PANE_ID", std::path::Path::new("w1:p1")),
        ])
    }
}

/// `/state` に `clearOption` が載るまで待つ。
fn wait_clear_option(srv: &Server) -> Value {
    let start = Instant::now();
    loop {
        let st = state_of(srv);
        if st.get("clearOption").is_some() {
            return st;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "clearOption が載らない: {st}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn clear_context_is_offered_with_the_terminal_wording_and_pressed_in_the_terminal() {
    let mut srv = start_server();
    let fake = FakeHerdr::new(3);
    let hook = fake.spawn(&srv);
    srv.wait_phase("awaiting", 5);
    let st = wait_clear_option(&srv);
    // 折り返された文言を、1 行に戻して出す。
    assert_eq!(
        st["clearOption"], "Yes, clear context (4% used) and use auto mode",
        "{st}"
    );
    let (c, v) = srv.browser(json!({"action": "clear-context"}));
    assert_eq!(c, 200, "{v}");
    // ページのふりをして `/state` を読み続ける(窓が開いている間は、待受けが残る)。押せたと hook が知らせると、渡ったになる。
    let start = Instant::now();
    let st = loop {
        let st = state_of(&srv);
        if st["delivered"] == true {
            break st;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "渡ったにならない: {st}"
        );
        std::thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(st["phase"], "decided", "{st}");
    assert_eq!(st["action"], "clear-context", "{st}");
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    // hook は、出力を出さない(clear context は、端末のダイアログで決まる)。
    assert_eq!(out, "", "{out}");
    // カーソル(3)から先頭まで上へ 2 回、読み戻してから Enter。
    assert_eq!(fake.keys(), ["up", "up", "enter"]);
    srv.wait_exit();
}

#[test]
fn clear_context_is_refused_unless_the_terminal_offers_it() {
    let mut srv = start_server();
    // herdr の外の hook(ペインの ID がない)。端末の選択肢を読めないので、clear context は出さず、受けもしない。
    let hook = srv.spawn_decide();
    srv.wait_phase("awaiting", 5);
    assert!(state_of(&srv).get("clearOption").is_none());
    let (c, v) = srv.browser(json!({"action": "clear-context"}));
    assert_eq!(c, 400, "{v}");
    assert_eq!(srv.phase(), "awaiting");
    // 通常の承認は、そのまま通る。
    let (c, _) = srv.browser(json!({"action": "approve", "mode": "default"}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert!(out.contains("\"allow\""), "{out}");
    srv.wait_exit();
}

#[test]
fn when_the_terminal_dialog_cannot_be_pressed_the_page_is_told_to_use_the_terminal() {
    let mut srv = start_server();
    let fake = FakeHerdr::new(2);
    std::fs::write(fake.path("fail-keys"), "").unwrap();
    let hook = fake.spawn(&srv);
    srv.wait_phase("awaiting", 5);
    wait_clear_option(&srv);
    let (c, _) = srv.browser(json!({"action": "clear-context"}));
    assert_eq!(c, 200);
    let (_, out) = stdout_of(hook);
    assert_eq!(out, "");
    srv.wait_phase("terminal", 5);
    let st = state_of(&srv);
    assert_eq!(st["reason"], "clear-failed", "{st}");
    assert!(st.get("delivered").is_none(), "{st}");
    srv.wait_exit();
}

/// 端末で決めても、hook は止められない(2026-12-09 の実測)。hook は会話記録を見張り、待っている ExitPlanMode の呼び出しに結果が
/// 書かれたら、端末で決まったとみなして、何も出さずに手を引く。待受けは、すぐ `terminal` にする(ページは、窓を閉じる)。
#[test]
fn a_decision_in_the_terminal_is_seen_in_the_transcript_and_the_hook_withdraws() {
    let mut srv = start_server();
    let transcript = srv.dir_path().join("t.jsonl");
    let call = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": "toolu_x", "name": "ExitPlanMode", "input": {}}
    ]}});
    std::fs::write(&transcript, format!("{call}\n")).unwrap();
    let mut input: Value = serde_json::from_str(&srv.hook_input()).unwrap();
    input["transcript_path"] = json!(transcript);
    let hook = srv.spawn_decide_input(&input.to_string(), &[]);
    srv.wait_phase("awaiting", 5);
    // しばらくは、待ち続ける(結果がまだない)。
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(srv.phase(), "awaiting");
    let result = json!({"type": "user", "message": {"content": [
        {"type": "tool_result", "tool_use_id": "toolu_x", "content": "User has approved your plan."}
    ]}});
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    writeln!(f, "{result}").unwrap();
    drop(f);
    let decided = Instant::now();
    let (ok, out) = stdout_of(hook);
    assert!(ok);
    assert_eq!(out, "", "端末で決まったときは、何も出さない");
    assert!(
        decided.elapsed() < Duration::from_secs(2),
        "次の呼び直し(テストでは 0.3 秒)までに気づく: {:?}",
        decided.elapsed()
    );
    srv.wait_phase("terminal", 3);
    srv.wait_exit();
}
