//! 承認の待受け(段6)。プランのページを `http://127.0.0.1:<port>/<合言葉>/` で配り、ページの承認・差し戻しのボタンと、
//! `PermissionRequest` の hook(`plan-view --decide`)を、つなぐ。
//!
//! 設計と根拠: docs/agents/plan-view.md「ブラウザでの承認」、ADR(`docs/adr/` の、ブラウザでの承認)。
//!
//! ```text
//! PreToolUse の plan-view ─ 起動 ─▶ plan-view --serve(切り離し)─ 配る ─▶ ブラウザの窓(ページの JS が 1 秒ごとに /state)
//!                                         ▲  POST /awaiting・GET /wait(3 秒ごと)        │ POST /decide
//! PermissionRequest の plan-view --decide ┘ ─ 決定を、hook の出力にして返す ◀──────────────┘
//! ```
//!
//! - 段階(`Phase`): `checking`(gate の結果待ち)→ `awaiting`(hook が待っている。承認できる)→ `decided`(ブラウザで決めた)。
//!   別の終わり方が 2 つ: `terminal`(hook がいなくなった = 端末で先に決めた・時間切れ)、`superseded`(新しい版が出た)。
//! - **hook の不在は、長い待ち(`/wait`)の途切れで見張る**: hook は 3 秒ごとに `/wait` を呼び直す。一定時間(既定 8 秒)呼ばれなければ
//!   `terminal` にする。端末で先に決めると、hook は止められる(S0 で実測)ので、ボタンを押しても、決定を受ける相手がいない。
//! - 待受けは `127.0.0.1` だけ。合言葉(128 ビット)がパスに入り、`Host` が `127.0.0.1:<port>` と一致し、`/decide` は
//!   `Origin` が同じオリジンで `Content-Type` が JSON のときだけ受ける(別のページからの送り込み・DNS の書き換えを通さない)。
//!   合言葉は、Chrome の起動引数と状態ファイル(0600)に現れる(単一利用者の機体で許容する。ADR に記録)。
//! - **待受けは、セッションごとに 1 つ**。出し直しは、生きている待受けに `replace` で新しい版を渡す(版が増え、段階は `checking` に戻る)。
//!   窓が開いているか(ページが `/state` を最近読んでいて、`bye` がない)を、`replace` の返事 `alive` で呼び出し側に伝え、
//!   開いていれば、呼び出し側は窓を開かない(ページが、版の違いに気づいて、自分で更新する)。版ごとに窓が増えない。
//! - 決定(`/decide`)は、ページが表示している版が、いまの版と同じときだけ受ける(旧版のページから送られた承認が、新版の承認にならない)。
//! - 決まったあとも、窓が開いている間は残る(次の版を受ける)。窓が閉じて猶予が過ぎるか、30 分の無操作、20 時間の寿命の上限で、自分で終わる。

use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// リクエスト全体(ヘッダ + 本文)の上限。
const MAX_REQUEST: usize = 192 * 1024;
/// 差し戻しの文の上限(文字数)。
pub const MAX_MESSAGE_CHARS: usize = 20_000;
/// 同時に受ける接続の数。
const MAX_CONNS: usize = 16;
/// 操作が何もないまま、待ち続ける上限。
const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);
/// 差し替える(`replace`)ページの大きさの上限。
const MAX_PAGE: u64 = 64 * 1024 * 1024;
/// 承認後のモードとして受ける値(`updatedPermissions` の `setMode`)。実測で効くことを確かめたものだけを入れる
/// (ADR-1794 D4。`default`・`acceptEdits` は最初の S0、`auto` は 2026-11-30 の S0 の追加)。
///
/// 承認は、必ずこのどれかを持つ(`Decision::parse` が、省略・空を受けない。ADR-1794 Amendment 3)。参考: `setMode` を返さないと
/// **Plan に入る前のモードに戻る**(開始が auto の session では auto に戻る。2026-11-30 の実測)が、ページはその選択肢を出さない。
pub const MODES: [&str; 3] = ["default", "acceptEdits", "auto"];

/// 環境変数のミリ秒(テストで時間を縮めるため)。
fn env_ms(name: &str, default_ms: u64) -> Duration {
    let ms = std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default_ms);
    Duration::from_millis(ms)
}

/// 決まったあと、ページが最後の状態を読めるように、待ってから終わる時間。
pub fn final_grace() -> Duration {
    env_ms("PLAN_VIEW_FINAL_GRACE_MS", 8_000)
}

/// `/wait` の 1 回の長さ(hook は、これごとに呼び直す)。
pub fn wait_slice() -> Duration {
    env_ms("PLAN_VIEW_WAIT_SLICE_MS", 3_000)
}

/// hook の呼び直しがこれだけ途切れたら、hook がいなくなったとみなす。
pub fn wait_grace() -> Duration {
    env_ms("PLAN_VIEW_WAIT_GRACE_MS", 8_000)
}

/// ページが `/state` を読んでから、これだけ過ぎるまでは、窓が開いているとみなす。ページは 1 秒ごとに読む(終わったあとは 3 秒ごと)が、
/// 見えない窓のタイマーは、ブラウザに間隔を延ばされる(最大で 1 分ごと)ので、余裕を持たせる。窓を閉じたときは、ページが `bye` で
/// 知らせるので、この時間を待たずに「閉じた」と分かる。
pub fn page_alive_window() -> Duration {
    env_ms("PLAN_VIEW_PAGE_ALIVE_MS", 75_000)
}

// ── 段階と決定 ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Checking,
    Awaiting,
    Decided,
    Terminal,
    Superseded,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Checking => "checking",
            Phase::Awaiting => "awaiting",
            Phase::Decided => "decided",
            Phase::Terminal => "terminal",
            Phase::Superseded => "superseded",
        }
    }

    fn is_final(self) -> bool {
        matches!(self, Phase::Decided | Phase::Terminal | Phase::Superseded)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Approve,
    Reject,
}

/// ブラウザで決めたこと。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub action: Action,
    /// 承認後のモード(`MODES` のどれか)。承認のときは必ず `Some`(`parse` が保証する)。差し戻しは `None`。
    /// `Option` なのは、`agent_session::Reply` の署名(`None` = `setMode` を返さない)に合わせるため。
    pub mode: Option<String>,
    /// 差し戻しの文。差し戻しのときだけ(空でない)。
    pub message: Option<String>,
}

impl Decision {
    pub fn to_json(&self) -> Value {
        json!({
            "action": match self.action { Action::Approve => "approve", Action::Reject => "reject" },
            "mode": self.mode,
            "message": self.message,
        })
    }

    /// `/decide` の本文(JSON)から作る。誤りは、画面に出せる理由の文字列。
    pub fn parse(body: &[u8]) -> Result<Decision, String> {
        let v: Value =
            serde_json::from_slice(body).map_err(|_| "本文が JSON ではありません".to_string())?;
        match v.get("action").and_then(Value::as_str) {
            Some("approve") => {
                // 承認は、必ず承認後のモードを持つ。省略・空を受けない(ページが「どのモードで進めるか」を言わない承認は、
                // 開始のモード次第で結果が変わる。ADR-1794 Amendment 3)。
                let mode = match v.get("mode").and_then(Value::as_str) {
                    Some(m) if MODES.contains(&m) => m.to_string(),
                    Some("") | None => {
                        return Err("承認後のモードを選んでください".to_string());
                    }
                    Some(m) => return Err(format!("承認後のモードが読めません: {m}")),
                };
                Ok(Decision {
                    action: Action::Approve,
                    mode: Some(mode),
                    message: None,
                })
            }
            Some("reject") => {
                let msg = v
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if msg.is_empty() {
                    return Err(
                        "差し戻しの文が空です(「フィードバックの文」を書いてください)".into(),
                    );
                }
                if msg.chars().count() > MAX_MESSAGE_CHARS {
                    return Err(format!(
                        "差し戻しの文が長すぎます({MAX_MESSAGE_CHARS} 文字まで)"
                    ));
                }
                Ok(Decision {
                    action: Action::Reject,
                    mode: None,
                    message: Some(msg.to_string()),
                })
            }
            _ => Err("action は approve か reject です".into()),
        }
    }
}

// ── 共有の状態 ────────────────────────────────────────────────────────────────

struct Inner {
    phase: Phase,
    decision: Option<Decision>,
    /// 配っているページの版(1 から。`replace` のたびに増える)。決定は、ページが表示している版と同じときだけ受ける。
    version: u64,
    /// ブラウザで決めた決定を、hook が `/wait` で受け取ったか。受け取る前は、決定は「押された」だけで、Claude Code に渡っていない。
    delivered: bool,
    /// 承認を待っている hook のプロセス ID(`/awaiting` の本文で受ける)。端末で先に決められて hook が止められたことを、
    /// `/wait` の途切れ(`wait_grace`)を待たずに知るため。分からないとき(古い呼び出し)は、`None`。
    hook_pid: Option<u32>,
    /// hook が最後に `/wait` を呼んだ(または閉じた)時刻。
    last_wait: Instant,
    /// 何かが最後に操作した時刻(無操作の見張り)。
    last_seen: Instant,
    /// ページ(窓)が最後に `GET /`・`/state` した時刻。窓が閉じた(`bye`)ら `None`。
    last_page: Option<Instant>,
    final_at: Option<Instant>,
}

struct Shared {
    inner: Mutex<Inner>,
    cv: Condvar,
    token: String,
    port: u16,
    /// 配るページ(`replace` で差し替わる)。
    page: Mutex<Vec<u8>>,
    /// 最初のページのあるディレクトリ(正規化済み)。`replace` が受けるのは、この直下のファイルだけ。
    html_dir: PathBuf,
    /// 起動した時刻(寿命の上限)。
    started: Instant,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 窓が開いているか(ページが最近 `/state` を読んでいて、`bye` がない)。
    fn page_alive(&self, g: &Inner) -> bool {
        g.last_page
            .is_some_and(|t| t.elapsed() < page_alive_window())
    }

    /// 終わりの段階に移す(すでに終わっていれば、何もしない)。
    fn finish(&self, g: &mut Inner, phase: Phase) {
        if !g.phase.is_final() {
            g.phase = phase;
            g.final_at = Some(Instant::now());
            self.cv.notify_all();
        }
    }

    fn state_json(&self, g: &Inner) -> Value {
        let mut v = json!({ "phase": g.phase.name(), "version": g.version });
        if let (Phase::Decided, Some(d)) = (g.phase, &g.decision) {
            v["action"] = d.to_json()["action"].clone();
            // 「押された」と「hook に渡った」は別。ページは、渡ったと分かってから、窓を閉じる。
            v["delivered"] = json!(g.delivered);
        }
        v
    }
}

// ── HTTP(最小) ───────────────────────────────────────────────────────────────

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(e) = find_header_end(&buf) {
            break e;
        }
        if buf.len() > MAX_REQUEST {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    if head_end + len > MAX_REQUEST {
        return None;
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        415 => "Unsupported Media Type",
        _ => "Error",
    }
}

fn respond(stream: &mut TcpStream, code: u16, ctype: &str, body: &[u8], page: bool) {
    let mut head = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
        status_text(code),
        body.len()
    );
    if page {
        // ページの外への通信を、全部止める(プランの中身を、どこにも送らない)。iframe(モック)は、自分の CSP と
        // `sandbox` を持つ。`connect-src 'self'` は、この待受けへの fetch だけ。
        head.push_str("Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; frame-src about: data:; connect-src 'self'; base-uri 'none'; form-action 'none'\r\n");
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn respond_json(stream: &mut TcpStream, code: u16, v: &Value) {
    respond(
        stream,
        code,
        "application/json; charset=utf-8",
        v.to_string().as_bytes(),
        false,
    );
}

// ── ルート ────────────────────────────────────────────────────────────────────

fn handle(mut stream: TcpStream, sh: &Shared) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(req) = read_request(&mut stream) else {
        respond_json(
            &mut stream,
            400,
            &json!({"error": "リクエストを読めません"}),
        );
        return;
    };
    // DNS の書き換え(別の名前が 127.0.0.1 を指す)を通さない。
    let want_host = format!("127.0.0.1:{}", sh.port);
    if req.header("host") != Some(want_host.as_str()) {
        respond_json(&mut stream, 400, &json!({"error": "Host が違います"}));
        return;
    }
    let (path, query) = {
        let p = req.path.split('#').next().unwrap_or("");
        p.split_once('?').unwrap_or((p, ""))
    };
    let Some((token, tail)) = path.strip_prefix('/').and_then(|p| p.split_once('/')) else {
        respond_json(&mut stream, 404, &json!({"error": "ありません"}));
        return;
    };
    if token != sh.token {
        respond_json(&mut stream, 404, &json!({"error": "ありません"}));
        return;
    }
    match (req.method.as_str(), tail) {
        ("GET", "") => {
            let version = {
                let mut g = sh.lock();
                let now = Instant::now();
                g.last_seen = now;
                g.last_page = Some(now);
                g.version
            };
            let page = {
                let p = sh.page.lock().unwrap_or_else(|e| e.into_inner());
                page_with_version(&p, version)
            };
            respond(&mut stream, 200, "text/html; charset=utf-8", &page, true);
        }
        ("GET", "state") => {
            let mut g = sh.lock();
            let now = Instant::now();
            g.last_seen = now;
            g.last_page = Some(now);
            let v = sh.state_json(&g);
            drop(g);
            respond_json(&mut stream, 200, &v);
        }
        // ページ(窓)が閉じられるとき(`pagehide` の `sendBeacon`)の合図。窓が閉じたと、すぐ分かる。
        ("POST", "bye") => {
            sh.lock().last_page = None;
            respond_json(&mut stream, 200, &json!({"ok": true}));
        }
        // hook(`--decide`)から: 承認を待ち始めた。
        ("POST", "awaiting") => {
            // 本文 `{"pid": N}`(hook 自身のプロセス ID)は、あれば受ける(なくても動く)。0・1 や i32 に収まらない値は、
            // `kill(pid, 0)` が別のプロセス(グループ)を指しうるので、受けない。
            let pid = serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| v.get("pid").and_then(Value::as_u64))
                .and_then(|p| u32::try_from(p).ok())
                .filter(|p| *p > 1 && i32::try_from(*p).is_ok());
            let mut g = sh.lock();
            let now = Instant::now();
            g.last_wait = now;
            g.last_seen = now;
            if pid.is_some() {
                g.hook_pid = pid;
            }
            if g.phase == Phase::Checking {
                g.phase = Phase::Awaiting;
                sh.cv.notify_all();
            }
            let v = sh.state_json(&g);
            drop(g);
            respond_json(&mut stream, 200, &v);
        }
        // hook から: 決定を待つ(1 回は `wait_slice()`。決まれば、すぐ返す)。`v` は、hook が待ち始めたときの版で、
        // 版が替わった(`replace` された)ら、`superseded` を返して、待っていた hook が手を引く。
        ("GET", "wait") => {
            let wanted: Option<u64> = query_param(query, "v").and_then(|s| s.parse().ok());
            let slice = wait_slice();
            let started = Instant::now();
            let mut g = sh.lock();
            g.last_wait = started;
            g.last_seen = started;
            loop {
                if g.phase.is_final() || wanted.is_some_and(|w| w != g.version) {
                    break;
                }
                let left = slice.saturating_sub(started.elapsed());
                if left.is_zero() {
                    break;
                }
                g = sh
                    .cv
                    .wait_timeout(g, left)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            g.last_wait = Instant::now();
            let v = if wanted.is_some_and(|w| w != g.version) {
                json!({"phase": "superseded", "version": g.version})
            } else {
                match (g.phase, g.decision.clone()) {
                    (Phase::Decided, Some(d)) => {
                        // hook が決定を受け取った。ここから先は、ページが窓を閉じてよい(渡っていない決定では閉じない)。
                        g.delivered = true;
                        let mut v = d.to_json();
                        v["phase"] = json!("decided");
                        v["version"] = json!(g.version);
                        v
                    }
                    _ => sh.state_json(&g),
                }
            };
            drop(g);
            respond_json(&mut stream, 200, &v);
        }
        // 新しい版の plan-view から: 配るページを、同じ置き場の新しいファイルに差し替える。版が増え、段階は `checking` に戻る
        // (前の版の決定は捨てる)。窓が開いていれば(`alive`)、ページが自分で更新するので、呼び出し側は窓を開かない。
        ("POST", "replace") => {
            let Some(path) = serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| v.get("html").and_then(Value::as_str).map(PathBuf::from))
            else {
                respond_json(&mut stream, 400, &json!({"error": "html が読めません"}));
                return;
            };
            // 最初のページと同じディレクトリの、実在するファイルだけ(`..` やシンボリックリンクで外へ出さない)。
            let Ok(real) = fs::canonicalize(&path) else {
                respond_json(&mut stream, 404, &json!({"error": "ファイルがありません"}));
                return;
            };
            if real.parent() != Some(sh.html_dir.as_path()) {
                respond_json(
                    &mut stream,
                    403,
                    &json!({"error": "この置き場のファイルではありません"}),
                );
                return;
            }
            let bytes = match fs::metadata(&real) {
                Ok(m) if m.is_file() && m.len() <= MAX_PAGE => fs::read(&real).ok(),
                _ => None,
            };
            let Some(bytes) = bytes else {
                respond_json(&mut stream, 400, &json!({"error": "ファイルを読めません"}));
                return;
            };
            *sh.page.lock().unwrap_or_else(|e| e.into_inner()) = bytes;
            let mut g = sh.lock();
            let now = Instant::now();
            g.version += 1;
            g.phase = Phase::Checking;
            g.decision = None;
            g.delivered = false;
            g.hook_pid = None;
            g.final_at = None;
            g.last_wait = now;
            g.last_seen = now;
            let reply = json!({"ok": true, "version": g.version, "alive": sh.page_alive(&g)});
            sh.cv.notify_all();
            drop(g);
            respond_json(&mut stream, 200, &reply);
        }
        // この待受けを終わらせる(テストの片づけと、手での停止用)。
        ("POST", "supersede") => {
            let mut g = sh.lock();
            g.last_page = None; // 窓が開いていても、終わる(窓が開いている間は残る、という規則の例外)。
            sh.finish(&mut g, Phase::Superseded);
            let v = sh.state_json(&g);
            drop(g);
            respond_json(&mut stream, 200, &v);
        }
        // ブラウザから: 承認・差し戻し。
        ("POST", "decide") => {
            let want_origin = format!("http://127.0.0.1:{}", sh.port);
            if req.header("origin") != Some(want_origin.as_str()) {
                respond_json(&mut stream, 403, &json!({"error": "Origin が違います"}));
                return;
            }
            if !req
                .header("content-type")
                .is_some_and(|c| c.to_ascii_lowercase().starts_with("application/json"))
            {
                respond_json(
                    &mut stream,
                    415,
                    &json!({"error": "Content-Type は application/json です"}),
                );
                return;
            }
            let decision = match Decision::parse(&req.body) {
                Ok(d) => d,
                Err(e) => {
                    respond_json(&mut stream, 400, &json!({"error": e}));
                    return;
                }
            };
            // ページが表示している版が、いまの版と同じときだけ受ける。旧版のページから送られた承認が、読んでいない新版の
            // 承認として受理されないように(版のない本文も、受けない)。
            let sent: Option<u64> = serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| v.get("version").and_then(Value::as_u64));
            let mut g = sh.lock();
            g.last_seen = Instant::now();
            if sent != Some(g.version) {
                let v = json!({
                    "error": "新しい版が出ました(ページが古い版です。窓の更新を待つか、開き直してください)",
                    "phase": g.phase.name(),
                    "version": g.version,
                });
                drop(g);
                respond_json(&mut stream, 409, &v);
                return;
            }
            if g.phase != Phase::Awaiting {
                let msg = match g.phase {
                    Phase::Checking => "まだ承認できません(gate の検査の結果を待っています)",
                    Phase::Decided => "すでに決まっています",
                    Phase::Terminal => "端末で決まったか、時間切れです",
                    Phase::Superseded => "新しい版が出ました",
                    Phase::Awaiting => unreachable!(),
                };
                let v = json!({"error": msg, "phase": g.phase.name()});
                drop(g);
                respond_json(&mut stream, 409, &v);
                return;
            }
            g.decision = Some(decision);
            sh.finish(&mut g, Phase::Decided);
            drop(g);
            respond_json(&mut stream, 200, &json!({"ok": true, "phase": "decided"}));
        }
        _ => respond_json(&mut stream, 404, &json!({"error": "ありません"})),
    }
}

// ── サーバーの本体 ────────────────────────────────────────────────────────────

/// 128 ビットの合言葉(`/dev/urandom` から)。
fn random_token() -> Option<String> {
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut b)
        .ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// 状態ファイル(`{port, token, pid}`)を、書きかけを読まれないよう、置き換えで書く(0600)。
fn write_state(path: &Path, port: u16, token: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let body = json!({"port": port, "token": token, "pid": std::process::id()}).to_string();
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(body.as_bytes())?;
    }
    fs::rename(&tmp, path)
}

/// 状態ファイルを読む(`(port, token)`)。
pub fn read_state(path: &Path) -> Option<(u16, String)> {
    let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let port = u16::try_from(v.get("port")?.as_u64()?).ok()?;
    let token = v.get("token")?.as_str()?.to_string();
    (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some((port, token))
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 自分の状態ファイルを消す(別の版が書き換えていれば、触らない)。
fn remove_own_state(path: &Path, token: &str) {
    if read_state(path).is_some_and(|(_, t)| t == token) {
        let _ = fs::remove_file(path);
    }
}

/// クエリ文字列(`a=1&v=2`)から、キーの値を取る。
fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

/// 配るページに、いまの版を差し込む(`<meta name="plan-view-version">`。ページ内の JS が、自分の版として読む)。
/// ページが表示している版そのもの(`/state` の最初の値では、差し替えと前後すると取り違える)。`<head>` がなければ、そのまま返す。
fn page_with_version(page: &[u8], version: u64) -> Vec<u8> {
    let tag = b"<head>";
    let Some(i) = page.windows(tag.len()).position(|w| w == tag) else {
        return page.to_vec();
    };
    let at = i + tag.len();
    let meta = format!("<meta name=\"plan-view-version\" content=\"{version}\">");
    let mut out = Vec::with_capacity(page.len() + meta.len());
    out.extend_from_slice(&page[..at]);
    out.extend_from_slice(meta.as_bytes());
    out.extend_from_slice(&page[at..]);
    out
}

/// 待受けの寿命の上限。窓を開けたままでも、状態ファイルの掃除(1 日)より前に終わる。
const MAX_LIFETIME: Duration = Duration::from_secs(20 * 3600);

/// そのプロセスが、まだ存在するか(`kill(pid, 0)`。シグナルは送らない)。権限がなくて届かない(`EPERM`)ときも、存在はしている。
/// `/wait` の途切れ(`wait_grace`)を待たずに、端末で先に決められて止められた hook を知るために使う。
fn pid_alive(pid: u32) -> bool {
    let Ok(p) = i32::try_from(pid) else {
        return true; // 見方が分からないものは、いることにする(`wait_grace` の見張りに任せる)。
    };
    // SAFETY: シグナル 0 は、存在と権限の確認だけで、何も送らない。
    let r = unsafe { libc::kill(p, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// 見張り: 1 回分。終わるべきなら `true`。
fn tick(sh: &Shared, grace: Duration) -> bool {
    let mut g = sh.lock();
    let hook_gone = g.hook_pid.is_some_and(|p| !pid_alive(p));
    if g.phase == Phase::Awaiting && (hook_gone || g.last_wait.elapsed() > grace) {
        sh.finish(&mut g, Phase::Terminal);
    }
    // ブラウザで決めたのに、hook が受け取らないまま(= 端末で先に決められて、hook が止められた)。決定は Claude Code に渡って
    // いないので、「決まった」のままにしない。ページは、閉じずに「端末で決めてください」と出す。
    if g.phase == Phase::Decided
        && !g.delivered
        && (hook_gone || g.final_at.is_some_and(|at| at.elapsed() > grace))
    {
        g.phase = Phase::Terminal;
        g.decision = None;
        g.final_at = Some(Instant::now());
        sh.cv.notify_all();
    }
    if sh.started.elapsed() > MAX_LIFETIME {
        return true;
    }
    if let Some(at) = g.final_at {
        // 決まったあと(承認・差し戻し・端末で決めた・終了)も、窓が開いている間は残る: 次の版が出たら、`replace` で受けて、
        // 同じ窓が更新される(版ごとに新しい窓を開かない)。窓が閉じていれば、最後の状態を読める猶予のあとに終わる。
        if sh.page_alive(&g) {
            return g.last_seen.elapsed() > IDLE_LIMIT;
        }
        return at.elapsed() > final_grace();
    }
    g.last_seen.elapsed() > IDLE_LIMIT
}

/// `plan-view --serve <html> <状態ファイル>`。窓が閉じて決まる(または無操作が続く)まで動き、終わると 0 で戻る。
pub fn run_server(html: &Path, state_path: &Path) -> i32 {
    let Ok(page) = fs::read(html) else { return 1 };
    let Some(html_dir) = fs::canonicalize(html)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    else {
        return 1;
    };
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return 1;
    };
    let Ok(addr) = listener.local_addr() else {
        return 1;
    };
    let Some(token) = random_token() else {
        return 1;
    };
    if listener.set_nonblocking(true).is_err() {
        return 1;
    }
    let now = Instant::now();
    let sh = Arc::new(Shared {
        inner: Mutex::new(Inner {
            phase: Phase::Checking,
            decision: None,
            version: 1,
            delivered: false,
            hook_pid: None,
            last_wait: now,
            last_seen: now,
            last_page: None,
            final_at: None,
        }),
        cv: Condvar::new(),
        token: token.clone(),
        port: addr.port(),
        page: Mutex::new(page),
        html_dir,
        started: now,
    });
    if write_state(state_path, addr.port(), &token).is_err() {
        return 1;
    }
    let grace = wait_grace();
    let conns = Arc::new(AtomicUsize::new(0));
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if conns.load(Ordering::SeqCst) >= MAX_CONNS {
                    drop(stream);
                } else {
                    conns.fetch_add(1, Ordering::SeqCst);
                    let guard = ConnGuard(conns.clone());
                    let sh = sh.clone();
                    std::thread::spawn(move || {
                        let _guard = guard;
                        handle(stream, &sh);
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
        if tick(&sh, grace) {
            break;
        }
    }
    remove_own_state(state_path, &token);
    0
}

// ── クライアント(hook・親の plan-view・テストが使う) ──────────────────────────

/// 手元の待受けに、1 回リクエストする。`(状態コード, 本文)`。失敗(接続できない・時間切れ)は `None`。
pub fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    timeout: Duration,
) -> Option<(u16, String)> {
    let mut s =
        TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().ok()?, timeout).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    match body {
        Some(b) => req.push_str(&format!("Content-Length: {}\r\n\r\n{b}", b.len())),
        None => req.push_str("\r\n"),
    }
    s.write_all(req.as_bytes()).ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n")?;
    let code: u16 = head.split(' ').nth(1)?.parse().ok()?;
    Some((code, body.to_string()))
}

/// 状態ファイルの置き場(`<view_dir>/serve/<key>.json`)。
pub fn state_path(view_dir: &Path, key: &str) -> PathBuf {
    view_dir.join("serve").join(format!("{key}.json"))
}

/// `serve/` の状態ファイルのうち、`older_than` より古いものを消す(待受けは 30 分で止まるので、それ以上古いものは残骸)。
pub fn prune_state(view_dir: &Path, older_than: Duration) {
    let Ok(rd) = fs::read_dir(view_dir.join("serve")) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(mtime) = meta.modified() else { continue };
        if now.duration_since(mtime).unwrap_or(Duration::ZERO) > older_than {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// 手元の待受けでページを出した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// ページの URL(`http://127.0.0.1:<port>/<合言葉>/`)。
    pub url: String,
    /// 新しく窓を開く必要があるか。すでに窓が開いていれば `false`(その窓が、ページ自身の更新で、新しい版を見せる)。
    pub open_window: bool,
}

/// 同じセッションの待受けが生きていれば、新しい版を渡す(`replace`)。窓が開いていれば、窓は開かない。
/// 待受けがなければ(または届かなければ)、切り離して起動し、窓を開く。
/// 起動できなければ `None`(呼び出し側は、`file://` で開く)。
pub fn start(view_dir: &Path, html: &Path, key: &str) -> Option<Shown> {
    let state = state_path(view_dir, key);
    fs::create_dir_all(state.parent()?).ok()?;
    let _ = fs::set_permissions(state.parent()?, fs::Permissions::from_mode(0o700));
    if let Some((port, token)) = read_state(&state) {
        let real = fs::canonicalize(html).unwrap_or_else(|_| html.to_path_buf());
        let body = json!({ "html": real }).to_string();
        if let Some((200, reply)) = http(
            port,
            "POST",
            &format!("/{token}/replace"),
            &[],
            Some(&body),
            Duration::from_secs(3),
        ) {
            let alive = serde_json::from_str::<Value>(&reply)
                .ok()
                .and_then(|v| v.get("alive").and_then(Value::as_bool))
                .unwrap_or(false);
            return Some(Shown {
                url: format!("http://127.0.0.1:{port}/{token}/"),
                open_window: !alive,
            });
        }
    }
    let _ = fs::remove_file(&state);
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--serve")
        .arg(html)
        .arg(&state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // hook が終わったあとも生きるよう、新しいセッションに切り離す(S0: setsid したプロセスは、hook の正常終了のあと 60 秒後も生きた)。
    // SAFETY: setsid は引数も副作用もなく、fork 後・exec 前に呼んでよい(async-signal-safe)。
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Some((port, token)) = read_state(&state) {
            return Some(Shown {
                url: format!("http://127.0.0.1:{port}/{token}/"),
                open_window: true,
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_state_removes_only_the_old_state_files() {
        let dir = std::env::temp_dir().join(format!("plan-view-prune-{}", std::process::id()));
        let serve = dir.join("serve");
        fs::create_dir_all(&serve).unwrap();
        let old = serve.join("old.json");
        let fresh = serve.join("fresh.json");
        fs::write(&old, "{}").unwrap();
        fs::write(&fresh, "{}").unwrap();
        let two_days = std::time::SystemTime::now() - Duration::from_secs(2 * 86400);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(two_days)
            .unwrap();
        prune_state(&dir, Duration::from_secs(86400));
        assert!(!old.exists());
        assert!(fresh.exists());
        // `serve/` がなくても落ちない。
        prune_state(&dir.join("nowhere"), Duration::from_secs(86400));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn decision_parse_accepts_the_two_actions() {
        let a = Decision::parse(br#"{"action":"approve","mode":"acceptEdits"}"#).unwrap();
        assert_eq!(a.action, Action::Approve);
        assert_eq!(a.mode.as_deref(), Some("acceptEdits"));
        assert_eq!(a.message, None);
        assert_eq!(
            Decision::parse(br#"{"action":"approve","mode":"default"}"#)
                .unwrap()
                .mode
                .as_deref(),
            Some("default")
        );
        // 2026-11-30 の S0 で、hook の `setMode: auto` が効くことを実測した。
        assert_eq!(
            Decision::parse(br#"{"action":"approve","mode":"auto"}"#)
                .unwrap()
                .mode
                .as_deref(),
            Some("auto")
        );
        let r =
            Decision::parse(r#"{"action":"reject","message":"  D2 は NG  "}"#.as_bytes()).unwrap();
        assert_eq!(r.action, Action::Reject);
        assert_eq!(r.message.as_deref(), Some("D2 は NG"));
        assert_eq!(r.mode, None);
    }

    #[test]
    fn decision_parse_rejects_what_it_cannot_read() {
        for bad in [
            &b"not json"[..],
            br#"{}"#,
            br#"{"action":"nope"}"#,
            // 承認は、モードを必ず持つ(省略・空は、開始のモード次第で結果が変わるので受けない。ADR-1794 Amendment 3)。
            br#"{"action":"approve"}"#,
            br#"{"action":"approve","mode":""}"#,
            br#"{"action":"approve","mode":null}"#,
            // 実測していないモードは、送れない(閉語彙。ADR-1794 D4)。
            br#"{"action":"approve","mode":"bypassPermissions"}"#,
            br#"{"action":"approve","mode":"plan"}"#,
            br#"{"action":"approve","mode":"dontAsk"}"#,
            br#"{"action":"reject"}"#,
            br#"{"action":"reject","message":"   "}"#,
        ] {
            assert!(
                Decision::parse(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let long = format!(
            r#"{{"action":"reject","message":"{}"}}"#,
            "あ".repeat(MAX_MESSAGE_CHARS + 1)
        );
        assert!(Decision::parse(long.as_bytes()).is_err());
        let ok = format!(
            r#"{{"action":"reject","message":"{}"}}"#,
            "あ".repeat(MAX_MESSAGE_CHARS)
        );
        assert!(Decision::parse(ok.as_bytes()).is_ok());
    }

    #[test]
    fn phase_names_and_finality() {
        assert_eq!(Phase::Checking.name(), "checking");
        assert!(!Phase::Checking.is_final() && !Phase::Awaiting.is_final());
        assert!(
            Phase::Decided.is_final() && Phase::Terminal.is_final() && Phase::Superseded.is_final()
        );
    }

    #[test]
    fn token_is_128_bit_hex_and_state_round_trips() {
        let t = random_token().unwrap();
        assert_eq!(t.len(), 32);
        assert!(t.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(t, random_token().unwrap());
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        write_state(&p, 4321, &t).unwrap();
        assert_eq!(read_state(&p), Some((4321, t.clone())));
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // 壊れた・合言葉の形でない状態ファイルは、読まない。
        fs::write(&p, r#"{"port":1,"token":"short"}"#).unwrap();
        assert_eq!(read_state(&p), None);
        fs::write(&p, "{").unwrap();
        assert_eq!(read_state(&p), None);
        // 別の版が書き換えた状態ファイルは、消さない。
        write_state(&p, 1, &t).unwrap();
        remove_own_state(&p, &random_token().unwrap());
        assert!(p.exists());
        remove_own_state(&p, &t);
        assert!(!p.exists());
    }

    #[test]
    fn pid_alive_sees_a_running_process_and_a_reaped_one() {
        assert!(pid_alive(std::process::id()));
        // 終わって回収したプロセスは、いない(端末で先に決められて止められた hook と同じ)。
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!pid_alive(pid));
    }

    #[test]
    fn state_path_is_under_serve() {
        assert_eq!(
            state_path(Path::new("/v"), "sess-1"),
            Path::new("/v/serve/sess-1.json")
        );
    }
}
