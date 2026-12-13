#![forbid(unsafe_code)]
//! 手元(`127.0.0.1`)でページを配る、小さな HTTP サーバーの下回り。`plan-view`(承認の待受け)と `verdict-view`
//! (裁定ページの待受け)が共有する。
//!
//! 持つもの(どちらの待受けも同じ安全の定めで閉じる。設計と根拠: docs/agents/plan-view.md「ブラウザでの承認」、
//! docs/adr/1794-plan-view-browser-approval.md D3):
//!
//! - 最小の HTTP/1.1(`Connection: close`、接続ごとにスレッド、同時接続の上限)。依存は `std::net` だけ。
//! - 128 ビットの合言葉(`/dev/urandom`)。URL は `http://127.0.0.1:<port>/<合言葉>/`。
//! - `Host` が `127.0.0.1:<port>` と一致すること、合言葉がパスに入っていること(`route`)。
//! - ブラウザからの POST は、`Origin` が同じオリジンで、`Content-Type` が JSON のときだけ受ける(`post_from_page`)。
//! - ページの CSP(外への通信を全部止める。`connect-src 'self'` だけ)。
//! - 状態ファイル(`{port, token, pid}`、0600)と、そのクライアント(`http`)。
//!
//! 持たないもの: 何を配り、どんな決定を受けるか(段階・決定の語彙・待ち方)。それは、各待受けが持つ。

use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// リクエスト全体(ヘッダ + 本文)の上限。
pub const MAX_REQUEST: usize = 192 * 1024;
/// 同時に受ける接続の数。
pub const MAX_CONNS: usize = 16;

/// ページに付ける CSP。ページの外への通信を止める(中身を、どこにも送らない)。フォント CDN(Google Fonts・Bunny Fonts・Typekit)からの
/// スタイルシートと書体読み込みは許可する(ADR-1888 D1)。iframe(モック)は、自分の CSP と `sandbox` を持つ。`connect-src 'self'` は、この待受けへの fetch だけ。
pub const PAGE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline' https://fonts.googleapis.com https://fonts.bunny.net https://use.typekit.net; img-src data:; font-src data: https://fonts.gstatic.com https://fonts.bunny.net https://use.typekit.net; frame-src about: data:; connect-src 'self'; base-uri 'none'; form-action 'none'";

// ── HTTP(最小) ───────────────────────────────────────────────────────────────

pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// ヘッダの値(名前は小文字で渡す)。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

pub fn read_request(stream: &mut TcpStream) -> Option<Request> {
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

/// 応答を書く。`page` が真なら、ページの CSP(`PAGE_CSP`)を付ける。
pub fn respond(stream: &mut TcpStream, code: u16, ctype: &str, body: &[u8], page: bool) {
    let mut head = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n",
        status_text(code),
        body.len()
    );
    if page {
        head.push_str(&format!("Content-Security-Policy: {PAGE_CSP}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

pub fn respond_json(stream: &mut TcpStream, code: u16, v: &Value) {
    respond(
        stream,
        code,
        "application/json; charset=utf-8",
        v.to_string().as_bytes(),
        false,
    );
}

// ── ルート ────────────────────────────────────────────────────────────────────

/// 検査を通ったリクエスト。`tail` は合言葉より後のパス(`""`・`state`・`decide` など)、`query` は `?` より後。
pub struct Routed {
    pub req: Request,
    pub tail: String,
    pub query: String,
}

/// 接続を 1 つ受けて、読み、Host と合言葉を検査する。通らなければ、その理由を応えて `None`(呼び出し側は、何もしない)。
pub fn route(stream: &mut TcpStream, port: u16, token: &str) -> Option<Routed> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(req) = read_request(stream) else {
        respond_json(stream, 400, &json!({"error": "リクエストを読めません"}));
        return None;
    };
    // DNS の書き換え(別の名前が 127.0.0.1 を指す)を通さない。
    let want_host = format!("127.0.0.1:{port}");
    if req.header("host") != Some(want_host.as_str()) {
        respond_json(stream, 400, &json!({"error": "Host が違います"}));
        return None;
    }
    let (path, query) = {
        let p = req.path.split('#').next().unwrap_or("");
        p.split_once('?').unwrap_or((p, ""))
    };
    let Some((got, tail)) = path.strip_prefix('/').and_then(|p| p.split_once('/')) else {
        respond_json(stream, 404, &json!({"error": "ありません"}));
        return None;
    };
    if got != token {
        respond_json(stream, 404, &json!({"error": "ありません"}));
        return None;
    }
    let (tail, query) = (tail.to_string(), query.to_string());
    Some(Routed { req, tail, query })
}

/// ブラウザ(ページ)からの POST かを検査する: `Origin` が同じオリジンで、`Content-Type` が JSON。別のページからの送り込みを通さない。
/// 通らなければ、その理由を応えて `false`。
pub fn post_from_page(stream: &mut TcpStream, req: &Request, port: u16) -> bool {
    let want_origin = format!("http://127.0.0.1:{port}");
    if req.header("origin") != Some(want_origin.as_str()) {
        respond_json(stream, 403, &json!({"error": "Origin が違います"}));
        return false;
    }
    if !req
        .header("content-type")
        .is_some_and(|c| c.to_ascii_lowercase().starts_with("application/json"))
    {
        respond_json(
            stream,
            415,
            &json!({"error": "Content-Type は application/json です"}),
        );
        return false;
    }
    true
}

/// クエリ文字列(`a=1&v=2`)から、キーの値を取る。
pub fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

/// 配るページの `<head>` の直後に、1 行(`<meta …>`)を差し込む。`<head>` がなければ、そのまま返す。
pub fn insert_in_head(page: &[u8], line: &str) -> Vec<u8> {
    let tag = b"<head>";
    let Some(i) = page.windows(tag.len()).position(|w| w == tag) else {
        return page.to_vec();
    };
    let at = i + tag.len();
    let mut out = Vec::with_capacity(page.len() + line.len());
    out.extend_from_slice(&page[..at]);
    out.extend_from_slice(line.as_bytes());
    out.extend_from_slice(&page[at..]);
    out
}

// ── 合言葉・状態ファイル ──────────────────────────────────────────────────────

/// 128 ビットの合言葉(`/dev/urandom` から)。
pub fn random_token() -> Option<String> {
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut b)
        .ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// 状態ファイル(`{port, token, pid}`)を、書きかけを読まれないよう、置き換えで書く(0600)。
pub fn write_state(path: &Path, port: u16, token: &str) -> std::io::Result<()> {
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

/// 自分の状態ファイルを消す(別の版が書き換えていれば、触らない)。
pub fn remove_own_state(path: &Path, token: &str) {
    if read_state(path).is_some_and(|(_, t)| t == token) {
        let _ = fs::remove_file(path);
    }
}

// ── サーバーの本体 ────────────────────────────────────────────────────────────

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// `127.0.0.1` の空きポートで待ち受ける(ノンブロッキング)。`(待受け, ポート)`。
pub fn bind() -> Option<(TcpListener, u16)> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    listener.set_nonblocking(true).ok()?;
    Some((listener, port))
}

/// 受け付けのループ。接続ごとに `handler` をスレッドで呼び(同時に `MAX_CONNS` まで。超えた接続は切る)、1 周ごとに
/// `tick` を呼ぶ。`tick` が `true` を返したら、ループを終えて戻る。
pub fn serve_loop<H>(listener: &TcpListener, handler: Arc<H>, mut tick: impl FnMut() -> bool)
where
    H: Fn(TcpStream) + Send + Sync + 'static,
{
    let conns = Arc::new(AtomicUsize::new(0));
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if conns.load(Ordering::SeqCst) >= MAX_CONNS {
                    drop(stream);
                } else {
                    conns.fetch_add(1, Ordering::SeqCst);
                    let guard = ConnGuard(conns.clone());
                    let handler = handler.clone();
                    std::thread::spawn(move || {
                        let _guard = guard;
                        handler(stream);
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
        if tick() {
            break;
        }
    }
}

/// そのプロセスが、まだ存在するか(`kill(pid, 0)`。シグナルは送らない)。権限がなくて届かない(`EPERM`)ときも、存在はしている。
pub fn pid_alive(pid: u32) -> bool {
    let Ok(p) = i32::try_from(pid) else {
        return true; // 見方が分からないものは、いることにする(呼び出し側の別の見張りに任せる)。
    };
    // pid 0 は `kill(0, 0)`(自分のプロセスグループ)で、いつも存在する。
    let Some(p) = rustix::process::Pid::from_raw(p) else {
        return true;
    };
    !matches!(
        rustix::process::test_kill_process(p),
        Err(rustix::io::Errno::SRCH)
    )
}

// ── クライアント(hook・親の CLI・テストが使う) ────────────────────────────────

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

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
    fn query_param_picks_the_named_key() {
        assert_eq!(query_param("a=1&v=2", "v").as_deref(), Some("2"));
        assert_eq!(query_param("a=1", "v"), None);
        assert_eq!(query_param("", "v"), None);
    }

    #[test]
    fn insert_in_head_goes_right_after_the_head_tag() {
        let out = insert_in_head(b"<html><head><title>t</title></head>", "<meta x>");
        assert_eq!(out, b"<html><head><meta x><title>t</title></head>");
        // `<head>` がなければ、そのまま。
        assert_eq!(insert_in_head(b"<p>x</p>", "<meta x>"), b"<p>x</p>");
    }

    /// 検査(Host・合言葉・Origin・Content-Type)を、実際の待受けで通す。
    #[test]
    fn route_and_post_checks_answer_with_the_reason() {
        let (listener, port) = bind().unwrap();
        let token = random_token().unwrap();
        let t = token.clone();
        let handler = Arc::new(move |mut s: TcpStream| {
            let Some(r) = route(&mut s, port, &t) else {
                return;
            };
            match (r.req.method.as_str(), r.tail.as_str()) {
                ("GET", "") => respond(&mut s, 200, "text/html", b"PAGE", true),
                ("POST", "go") => {
                    if post_from_page(&mut s, &r.req, port) {
                        respond_json(&mut s, 200, &json!({"ok": true}));
                    }
                }
                _ => respond_json(&mut s, 404, &json!({"error": "ありません"})),
            }
        });
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop2 = stop.clone();
        let th = std::thread::spawn(move || {
            serve_loop(&listener, handler, || stop2.load(Ordering::SeqCst));
        });
        let to = Duration::from_secs(3);
        let (c, body) = http(port, "GET", &format!("/{token}/"), &[], None, to).unwrap();
        assert_eq!((c, body.as_str()), (200, "PAGE"));
        // 合言葉が違う・ない。
        assert_eq!(http(port, "GET", "/nope/", &[], None, to).unwrap().0, 404);
        assert_eq!(http(port, "GET", "/", &[], None, to).unwrap().0, 404);
        // Host が違う(DNS の書き換え)。
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(
            format!("GET /{token}/ HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
        // POST: Origin がない・違う → 403、Content-Type が JSON でない → 415、全部そろえば 200。
        let origin = format!("http://127.0.0.1:{port}");
        let path = format!("/{token}/go");
        let post = |headers: &[(&str, &str)]| {
            http(port, "POST", &path, headers, Some("{}"), to)
                .unwrap()
                .0
        };
        assert_eq!(post(&[("Content-Type", "application/json")]), 403);
        assert_eq!(
            post(&[
                ("Origin", "http://evil.example"),
                ("Content-Type", "application/json")
            ]),
            403
        );
        assert_eq!(
            post(&[("Origin", origin.as_str()), ("Content-Type", "text/plain")]),
            415
        );
        assert_eq!(
            post(&[
                ("Origin", origin.as_str()),
                ("Content-Type", "application/json; charset=utf-8")
            ]),
            200
        );
        // 返すページには CSP が付く(外への通信を止める)。
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(
            format!(
                "GET /{token}/ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(
            out.contains(&format!("Content-Security-Policy: {PAGE_CSP}")),
            "{out}"
        );
        for origin in [
            "https://fonts.googleapis.com",
            "https://fonts.gstatic.com",
            "https://fonts.bunny.net",
            "https://use.typekit.net",
        ] {
            assert!(PAGE_CSP.contains(origin), "{origin} が PAGE_CSP にない");
        }
        stop.store(true, Ordering::SeqCst);
        th.join().unwrap();
    }
}
