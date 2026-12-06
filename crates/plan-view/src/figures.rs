//! 図と画像(段4)。プランの Markdown の中の、次の 3 つを、ページに描ける形に置き換える。
//!
//! 1. ```` ```d2 ```` のフェンス → `d2` で SVG にして、`<img src="data:image/svg+xml;base64,…">` で埋め込む。
//!    SVG を文書にインラインで入れず、画像として読み込ませる(画像の中のスクリプトは動かない。`crates/show-image` が、
//!    SVG を文書として直接開かないのと同じ理由)。元の d2 のソースは、画像の下の `<details>` に残す(図の代替の文字)。
//! 2. `![alt](パス)` の、ローカルのファイル → `data:` の URI にして埋め込む。**許した場所の下の実ファイルだけ**
//!    (プランのあるディレクトリ・cwd・`/tmp/claude-<uid>`)。拡張子は画像だけ、5MB まで。
//! 3. ```` ```html mock ```` のフェンス → `sandbox` つきの `iframe`(スクリプトなし・外への通信なし)に、モックの CSS を
//!    当てて描く。**`html` だけのフェンスは、コードのまま**(HTML の断片をコードとして見せるプランを、勝手に描かない)。
//!
//! 置き換えは、Markdown の中の raw HTML で行う。**HTML のブロックの中に空行を入れない**(`summary.rs` と同じ規則。
//! ソースの改行は `&#10;` にする)。`d2` が使えない・失敗・時間切れのときは、フェンスをそのまま残し、直前に理由を 1 行出す。
//! 図を描く時間は、全体で上限がある(`Env::budget`。hook の待ち時間を食い尽くさない)。

use crate::html_escape;
use agent_session::outline::Stage;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 画像として埋め込むファイルの上限。
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
/// `d2` の呼び出し全体(1 つのページの、すべての図)の時間の上限。
pub const D2_BUDGET: Duration = Duration::from_secs(8);

/// 図を描く環境。
pub struct Env {
    /// `d2` の実行ファイル(名前か絶対パス)。
    pub d2: String,
    /// 画像を埋め込んでよい場所(正規化済みでなくてよい。使うときに正規化する)。
    pub roots: Vec<PathBuf>,
    /// 図を描く時間を使い切る時刻。
    pub deadline: Instant,
    /// モックに当てる CSS(plan-view と同じ色・ボタン・状態の表示)。
    pub mock_css: String,
}

impl Env {
    pub fn new(d2: &str, roots: Vec<PathBuf>, mock_css: String) -> Self {
        Env {
            d2: d2.to_string(),
            roots,
            deadline: Instant::now() + D2_BUDGET,
            mock_css,
        }
    }

    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// 画像を埋め込んでよい既定の場所: プランのあるディレクトリ・cwd・`/tmp/claude-<uid>`(エージェントの scratchpad)。
pub fn default_roots(plan_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = plan_dir {
        v.push(d.to_path_buf());
    }
    if let Ok(cwd) = std::env::current_dir() {
        v.push(cwd);
    }
    // SAFETY: geteuid は引数も副作用もなく、メモリ安全性に関わらない。
    let uid = unsafe { libc::geteuid() };
    v.push(PathBuf::from(format!("/tmp/claude-{uid}")));
    v
}

// ── base64 ────────────────────────────────────────────────────────────────────

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 標準の base64(RFC 4648、`=` で埋める)。
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

// ── d2 ────────────────────────────────────────────────────────────────────────

/// `d2` で SVG を作る(標準入力 → 標準出力)。失敗の理由は、画面に出せる 1 行にする。
fn run_d2(d2: &str, source: &str, limit: Duration) -> Result<Vec<u8>, String> {
    if limit.is_zero() {
        return Err("図を描く時間の上限を超えた".into());
    }
    if !process_control::command_exists(d2) {
        return Err(format!("d2 が見つかりません({d2})"));
    }
    let mut cmd = Command::new(d2);
    cmd.args([
        "--theme",
        "0",
        "--dark-theme",
        "200",
        "--pad",
        "16",
        "-",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child =
        process_control::spawn_group(&mut cmd).map_err(|e| format!("d2 を起動できません: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let data = source.as_bytes().to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let mut so = child.stdout.take().expect("piped stdout");
    let mut se = child.stderr.take().expect("piped stderr");
    let r_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let r_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let status = process_control::wait_with_timeout(&mut child, limit);
    let out = r_out.join().unwrap_or_default();
    let err = r_err.join().unwrap_or_default();
    let _ = writer.join();
    match status {
        None => Err("d2 が時間内に終わりませんでした".into()),
        Some(s) if s.success() && !out.is_empty() => Ok(out),
        Some(_) => Err(first_error_line(&String::from_utf8_lossy(&err))),
    }
}

/// d2 の stderr から、理由の 1 行を取る(`err: ` の行を優先。長ければ切る)。
fn first_error_line(stderr: &str) -> String {
    let line = stderr
        .lines()
        .find(|l| l.starts_with("err:"))
        .or_else(|| stderr.lines().find(|l| !l.trim().is_empty()))
        .unwrap_or("d2 が失敗しました")
        .trim_start_matches("err:")
        .trim();
    let t: String = line.chars().take(160).collect();
    if t.is_empty() {
        "d2 が失敗しました".into()
    } else {
        t
    }
}

/// 属性の値に入れる文字列(`&`・`"`・`<`・`>` を逃がし、改行を `&#10;` にする)。
fn attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace("\r\n", "\n")
        .replace('\n', "&#10;")
}

/// `<pre>` の中身(改行は `&#10;`。literal の改行を入れると、空行で HTML のブロックが割れる)。
fn pre_text(s: &str) -> String {
    html_escape(s).replace("\r\n", "\n").replace('\n', "&#10;")
}

/// SVG の `viewBox`(`x y 幅 高さ`)から、画像の大きさ。d2 の SVG は、`width`・`height` を持たず、`<img>` で読み込むと
/// ブラウザが 300px の既定にする。`img` の `width`・`height` に付けて、本来の大きさにする(CSS の `max-width: 100%` で縮む)。
fn svg_dims(svg: &[u8]) -> Option<(u32, u32)> {
    let head = &svg[..svg.len().min(2000)];
    let text = String::from_utf8_lossy(head);
    let rest = &text[text.find("viewBox=\"")? + "viewBox=\"".len()..];
    let v: Vec<f64> = rest[..rest.find('"')?]
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse().ok())
        .collect();
    let [_, _, w, h] = v[..] else { return None };
    (w >= 1.0 && h >= 1.0 && w <= 20_000.0 && h <= 20_000.0)
        .then(|| (w.round() as u32, h.round() as u32))
}

/// `<img>` の `width`・`height` の属性(先頭に空白つき)。読めなければ空。
fn dims_attrs(svg: &[u8]) -> String {
    svg_dims(svg).map_or_else(String::new, |(w, h)| {
        format!(" width=\"{w}\" height=\"{h}\"")
    })
}

/// 図(SVG の画像)と、元のソースの `<details>`。
fn figure_html(svg: &[u8], alt: &str, source: &str) -> String {
    format!(
        "<figure class=\"plan-figure\">\n<img src=\"{}\"{} alt=\"{}\">\n<details class=\"plan-figure-src\"><summary>d2 のソース</summary><pre>{}</pre></details>\n</figure>",
        data_uri("image/svg+xml", svg),
        dims_attrs(svg),
        attr(alt),
        pre_text(source)
    )
}

fn error_html(reason: &str) -> String {
    format!(
        "<p class=\"plan-figure-error\" role=\"note\">図を描けませんでした: {}</p>",
        html_escape(reason)
    )
}

// ── 段の連鎖図 ────────────────────────────────────────────────────────────────

/// d2 の文字列リテラルにする(`"` と `\` を逃がし、改行を `\n` にする)。
fn d2_string(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' | '\r' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// 段の見出しの文から、図に出す短い名前(最初の文の頭、12 文字まで)。
fn short_stage_title(t: &str) -> String {
    let cut = t
        .split(['。', '(', '（', ':', '：', '—'])
        .next()
        .unwrap_or(t)
        .replace(['`', '*'], "");
    let cut = cut.trim();
    let head: String = cut.chars().take(12).collect();
    if cut.chars().count() > 12 {
        format!("{head}…")
    } else {
        head
    }
}

/// 段の連鎖の d2 のソース(左から右へ。段 0 は含めない)。2 段に満たなければ `None`。
pub fn stage_chain_source(stages: &[Stage]) -> Option<String> {
    let st: Vec<&Stage> = stages.iter().filter(|s| s.number >= 1).collect();
    if st.len() < 2 {
        return None;
    }
    let mut s = String::from("direction: right\n");
    for x in &st {
        let label = format!("段{}\n{}", x.number, short_stage_title(&x.title));
        s.push_str(&format!("s{}: {}\n", x.number, d2_string(label.trim_end())));
    }
    let chain: Vec<String> = st.iter().map(|x| format!("s{}", x.number)).collect();
    s.push_str(&chain.join(" -> "));
    s.push('\n');
    Some(s)
}

/// 段の連鎖図のブロック(`<details open>`)。描けなければ `None`(要約の他の部品は出る)。
pub fn stage_chain_block(stages: &[Stage], env: &Env) -> Option<String> {
    let source = stage_chain_source(stages)?;
    let svg = run_d2(&env.d2, &source, env.remaining()).ok()?;
    let alt = format!(
        "段の連鎖: {}",
        stages
            .iter()
            .filter(|s| s.number >= 1)
            .map(|s| format!("段{}", s.number))
            .collect::<Vec<_>>()
            .join(" → ")
    );
    Some(format!(
        "<details class=\"plan-chain\" open>\n<summary>段の連鎖(各段は単体でマージして壊れない順)</summary>\n<figure class=\"plan-figure\">\n<img src=\"{}\"{} alt=\"{}\">\n</figure>\n</details>",
        data_uri("image/svg+xml", &svg),
        dims_attrs(&svg),
        attr(&alt)
    ))
}

// ── モック ────────────────────────────────────────────────────────────────────

/// モックの `iframe`。スクリプトなし(`sandbox`)・外への通信なし(CSP)。
///
/// `plain` でなければ、モックの CSS を当てる(画面のモック)。`plain`(```` ```html mock plain ````)は、当てない。
/// 印刷物・資料・端末の表示のような、画面でない見た目に、`.btn` などの既定が混ざらないようにする。
fn mock_html(source: &str, env: &Env, plain: bool) -> String {
    let css = if plain { "" } else { env.mock_css.as_str() };
    let (class, title) = if plain {
        ("plan-figure plan-mock plan-mock-plain", "見た目のモック")
    } else {
        ("plan-figure plan-mock", "画面のモック")
    };
    let doc = format!(
        "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:\"><style>{css}</style></head><body>{source}</body></html>"
    );
    format!(
        "<figure class=\"{class}\">\n<iframe sandbox title=\"{title}\" srcdoc=\"{}\"></iframe>\n<details class=\"plan-figure-src\"><summary>モックの HTML</summary><pre>{}</pre></details>\n</figure>",
        attr(&doc),
        pre_text(source)
    )
}

// ── ローカルの画像 ────────────────────────────────────────────────────────────

fn image_mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

/// `target`(Markdown の画像の行き先)が、許した場所の下の画像なら、`data:` の URI にする。
fn embed_local(target: &str, env: &Env) -> Option<String> {
    if target.is_empty()
        || target.starts_with('#')
        || target.starts_with("data:")
        || target.contains("://")
        || target.starts_with("//")
        || target.starts_with('<')
    {
        return None;
    }
    let path = Path::new(target);
    let candidates: Vec<PathBuf> = if path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        env.roots.iter().map(|r| r.join(path)).collect()
    };
    let roots: Vec<PathBuf> = env
        .roots
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .collect();
    for c in candidates {
        // 正規化してから照合する(`..` と、許した場所の外を指すシンボリックリンクを通さない)。
        let Ok(real) = std::fs::canonicalize(&c) else {
            continue;
        };
        if !roots.iter().any(|r| real.starts_with(r)) {
            continue;
        }
        let Some(mime) = image_mime(&real) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(&real) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&real) else {
            continue;
        };
        return Some(data_uri(mime, &bytes));
    }
    None
}

/// 1 行の中の `![alt](パス "title")` の、ローカルの画像を埋め込む。コードスパンの中は触らない。
fn rewrite_images(line: &str, env: &Env) -> String {
    if !line.contains("![") {
        return line.to_string();
    }
    let mut out = String::new();
    let mut rest = line;
    while let Some(pos) = rest.find("![") {
        let (head, tail) = rest.split_at(pos);
        out.push_str(head);
        // コードスパンの中(これまでのバッククォートが奇数個)は、そのまま。
        let in_code = out.matches('`').count() % 2 == 1;
        let Some(close) = tail.find("](") else {
            out.push_str(tail);
            return out;
        };
        let after = &tail[close + 2..];
        let Some(end) = after.find(')') else {
            out.push_str(tail);
            return out;
        };
        let inner = &after[..end];
        let (target, title) = match inner.split_once(char::is_whitespace) {
            Some((t, rest)) => (t, Some(rest)),
            None => (inner, None),
        };
        match (in_code, embed_local(target, env)) {
            (false, Some(uri)) => {
                out.push_str(&tail[..close + 2]);
                out.push_str(&uri);
                if let Some(t) = title {
                    out.push(' ');
                    out.push_str(t);
                }
                out.push(')');
            }
            _ => out.push_str(&tail[..close + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

// ── フェンスの置き換え ───────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    D2,
    Mock,
    /// ```` ```html mock plain ````。モックの CSS を当てないモック。
    MockPlain,
    Other,
}

/// フェンスの開き行なら、(記号, 長さ, 種類)。
fn fence_open(line: &str) -> Option<(u8, usize, Kind)> {
    let t = line.trim_start();
    let b = t.as_bytes();
    let c = *b.first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let run = b.iter().take_while(|x| **x == c).count();
    if run < 3 {
        return None;
    }
    let info = t[run..].trim();
    // バッククォートのフェンスの info に、バッククォートは書けない(インラインコードの行を誤認しない)。
    if c == b'`' && info.contains('`') {
        return None;
    }
    let mut words = info.split_whitespace();
    let kind = match (words.next(), words.next(), words.next()) {
        (Some("d2"), _, _) => Kind::D2,
        (Some("html"), Some("mock"), Some("plain")) => Kind::MockPlain,
        (Some("html"), Some("mock"), _) => Kind::Mock,
        _ => Kind::Other,
    };
    Some((c, run, kind))
}

fn fence_closes(line: &str, c: u8, len: usize) -> bool {
    let t = line.trim_start();
    let b = t.as_bytes();
    let run = b.iter().take_while(|x| **x == c).count();
    run >= len && t[run..].trim().is_empty()
}

/// 置き換えたブロック(HTML)。描けなければ、理由。
fn render_fence(kind: Kind, body: &str, env: &Env) -> Result<String, String> {
    match kind {
        Kind::D2 => run_d2(&env.d2, body, env.remaining())
            .map(|svg| figure_html(&svg, "d2 の図(ソースは下の「d2 のソース」)", body)),
        Kind::Mock => Ok(mock_html(body, env, false)),
        Kind::MockPlain => Ok(mock_html(body, env, true)),
        Kind::Other => Err("置き換えない種類".into()),
    }
}

/// プランの Markdown の、図・モック・ローカルの画像を置き換える。置き換えるものがなければ、そのまま返す。
/// 図を描けなかったときは、直前に理由の 1 行を出し、元のフェンスをそのまま残す。
pub fn transform(src: &str, env: &Env) -> String {
    let mut out = String::with_capacity(src.len());
    // 開いているフェンス: (記号, 長さ, 種類, 開き行, 本文の行)
    let mut open: Option<(u8, usize, Kind, &str, Vec<&str>)> = None;
    for line in src.lines() {
        if let Some((c, len, kind, open_line, body)) = &mut open {
            if !fence_closes(line, *c, *len) {
                if *kind == Kind::Other {
                    out.push_str(line);
                    out.push('\n');
                }
                body.push(line);
                continue;
            }
            match kind {
                Kind::Other => {
                    out.push_str(line);
                    out.push('\n');
                }
                k => match render_fence(*k, &body.join("\n"), env) {
                    // 前後を空行で挟む(周りの Markdown が、HTML のブロックに飲み込まれない)。
                    Ok(html) => out.push_str(&format!("\n{html}\n\n")),
                    Err(reason) => {
                        out.push_str(&format!("\n{}\n\n", error_html(&reason)));
                        out.push_str(open_line);
                        out.push('\n');
                        for b in body.iter() {
                            out.push_str(b);
                            out.push('\n');
                        }
                        out.push_str(line);
                        out.push('\n');
                    }
                },
            }
            open = None;
            continue;
        }
        if let Some((c, len, kind)) = fence_open(line) {
            if kind == Kind::Other {
                out.push_str(line);
                out.push('\n');
            }
            open = Some((c, len, kind, line, Vec::new()));
            continue;
        }
        out.push_str(&rewrite_images(line, env));
        out.push('\n');
    }
    // 閉じられないまま終わったフェンスは、元のまま残す(Other は、通した行がすでに出ている)。
    if let Some((_, _, kind, open_line, body)) = open {
        if kind != Kind::Other {
            out.push_str(open_line);
            out.push('\n');
            for b in body {
                out.push_str(b);
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 偽の d2(標準入力を捨てて、決まった SVG を出す)。`fail` なら、`err:` の行を出して失敗する。
    fn fake_d2(dir: &Path, fail: bool) -> String {
        let body = if fail {
            "#!/bin/sh\ncat >/dev/null\necho 'err: -:1:1: boom' >&2\nexit 1\n"
        } else {
            "#!/bin/sh\ncat >/dev/null\nprintf '<svg xmlns=\"http://www.w3.org/2000/svg\"><title>fake</title></svg>'\n"
        };
        let p = dir.join(if fail { "d2-fail" } else { "d2-ok" });
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    fn env(d2: &str, roots: Vec<PathBuf>) -> Env {
        Env::new(d2, roots, "body{margin:0}".into())
    }

    /// 書いたばかりの実行ファイルを、並列のテストが fork しているときの `Text file busy` は、少し待って、やり直す。
    fn transform_retry(src: &str, env: &Env) -> String {
        for _ in 0..20 {
            let out = transform(src, env);
            if !out.contains("Text file busy") {
                return out;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        transform(src, env)
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(i.as_bytes()), o, "{i:?}");
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn d2_fence_becomes_an_image_and_the_source_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let e = env(&fake_d2(d.path(), false), vec![]);
        let src = "# t\n\n```d2\na -> b\n\nc: \"<x>\"\n```\n\n後ろの文\n";
        let out = transform_retry(src, &e);
        assert!(out.contains("<figure class=\"plan-figure\">"), "{out}");
        assert!(
            out.contains("<img src=\"data:image/svg+xml;base64,"),
            "{out}"
        );
        // ソースは、`<pre>` に、改行を `&#10;`・`<` を `&lt;` にして残る(空行で HTML のブロックが割れない)。
        assert!(
            out.contains("<pre>a -&gt; b&#10;&#10;c: \"&lt;x&gt;\"</pre>"),
            "{out}"
        );
        // フェンスは消え、前後の文は残る。図のブロックの前後は空行。
        assert!(!out.contains("```d2"), "{out}");
        let after = out.split("</figure>").nth(1).unwrap();
        assert!(
            after.starts_with("\n\n"),
            "図のブロックの後ろは空行: {after:?}"
        );
        assert_eq!(after.trim_start(), "後ろの文\n", "{after:?}");
        let fig = &out[out.find("<figure").unwrap()..out.find("</figure>").unwrap()];
        assert!(!fig.contains("\n\n"), "図のブロックの中に空行: {fig:?}");
    }

    #[test]
    fn failed_d2_says_why_and_keeps_the_fence() {
        let d = tempfile::tempdir().unwrap();
        let e = env(&fake_d2(d.path(), true), vec![]);
        let out = transform_retry("```d2\na ->\n```\n", &e);
        assert!(
            out.contains("<p class=\"plan-figure-error\" role=\"note\">図を描けませんでした: -:1:1: boom</p>"),
            "{out}"
        );
        assert!(
            out.contains("```d2\na ->\n```\n"),
            "元のフェンスが残る: {out}"
        );
        assert!(!out.contains("<figure"), "{out}");
    }

    #[test]
    fn missing_d2_says_so() {
        let e = env("/nonexistent/d2", vec![]);
        let out = transform("```d2\na -> b\n```\n", &e);
        assert!(
            out.contains("図を描けませんでした: d2 が見つかりません(/nonexistent/d2)"),
            "{out}"
        );
        assert!(out.contains("```d2\na -> b\n```\n"), "{out}");
    }

    #[test]
    fn other_fences_and_images_in_code_are_untouched() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.png"), b"PNG").unwrap();
        let e = env("/nonexistent/d2", vec![d.path().to_path_buf()]);
        let src = "```bash\n![x](a.png)\n```d2\n```\n\n`![x](a.png)` と ![y](a.png)\n\n````md\n```d2\nnot a figure\n```\n````\n";
        let out = transform(src, &e);
        // フェンスの中(入れ子の d2 も含む)は、そのまま。
        assert!(out.contains("```bash\n![x](a.png)\n```d2\n```\n"), "{out}");
        assert!(
            out.contains("````md\n```d2\nnot a figure\n```\n````\n"),
            "{out}"
        );
        // コードスパンの中の画像は、そのまま。外の画像は、埋め込む。
        assert!(
            out.contains("`![x](a.png)` と ![y](data:image/png;base64,UE5H)"),
            "{out}"
        );
    }

    #[test]
    fn html_is_code_but_html_mock_is_a_sandboxed_iframe() {
        let e = env("/nonexistent/d2", vec![]);
        let plain = transform("```html\n<b>x</b>\n```\n", &e);
        assert_eq!(
            plain, "```html\n<b>x</b>\n```\n",
            "html だけのフェンスは、コードのまま"
        );
        let out = transform(
            "```html mock\n<button class=\"btn\">押す</button>\n<script>alert(1)</script>\n```\n",
            &e,
        );
        assert!(
            out.contains("<iframe sandbox title=\"画面のモック\" srcdoc=\""),
            "{out}"
        );
        // 外への通信を止める CSP と、モックの CSS(ここでは、偽の CSS)が入る。
        assert!(out.contains("default-src 'none'"), "{out}");
        assert!(out.contains("body{margin:0}"), "{out}");
        // 属性の中の `<`・`"`・改行は、逃がす(生の `<script>` が、ページの HTML に出ない)。
        let ifr = &out[out.find("<iframe").unwrap()..out.find("</iframe>").unwrap()];
        assert!(!ifr.contains("<script"), "{ifr}");
        assert!(
            ifr.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{ifr}"
        );
        assert!(!out.contains("\n\n</figure>\n\n\n"));
        let fig = &out[out.find("<figure").unwrap()..out.find("</figure>").unwrap()];
        assert!(!fig.contains("\n\n"), "モックのブロックの中に空行: {fig:?}");
    }

    #[test]
    fn html_mock_plain_does_not_get_the_shared_css() {
        let e = env("/nonexistent/d2", vec![]);
        let out = transform("```html mock plain\n<p>印刷物</p>\n```\n", &e);
        assert!(
            out.contains("<iframe sandbox title=\"見た目のモック\" srcdoc=\""),
            "{out}"
        );
        assert!(out.contains("plan-mock-plain"), "{out}");
        // モックの CSS(ここでは、偽の CSS)は入らず、外への通信を止める CSP は同じ。
        assert!(!out.contains("body{margin:0}"), "{out}");
        assert!(out.contains("default-src 'none'"), "{out}");
        // `plain` のない mock は、これまでどおりモックの CSS が入る。3 つ目の語が別なら、画面のモック。
        let screen = transform("```html mock\n<p>x</p>\n```\n", &e);
        assert!(screen.contains("body{margin:0}"), "{screen}");
        assert!(!screen.contains("plan-mock-plain"), "{screen}");
        let other = transform("```html mock S1-A\n<p>x</p>\n```\n", &e);
        assert!(other.contains("画面のモック"), "{other}");
        // フェンスの中身の空行は、ブロックを割らない(ソースは属性と `pre` に入る)。
        let fig = &out[out.find("<figure").unwrap()..out.find("</figure>").unwrap()];
        assert!(!fig.contains("\n\n"), "{fig:?}");
    }

    #[test]
    fn local_images_only_from_allowed_roots() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("ok.png"), b"PNG").unwrap();
        std::fs::write(root.path().join("a.svg"), b"<svg/>").unwrap();
        std::fs::write(root.path().join("note.txt"), b"x").unwrap();
        std::fs::write(outside.path().join("secret.png"), b"SECRET").unwrap();
        // 許した場所の中の、外を指すシンボリックリンク。
        std::os::unix::fs::symlink(
            outside.path().join("secret.png"),
            root.path().join("link.png"),
        )
        .unwrap();
        let big = vec![0u8; (MAX_IMAGE_BYTES + 1) as usize];
        std::fs::write(root.path().join("big.png"), big).unwrap();
        let e = env("/nonexistent/d2", vec![root.path().to_path_buf()]);
        let t = |line: &str| transform(&format!("{line}\n"), &e);

        assert_eq!(t("![a](ok.png)"), "![a](data:image/png;base64,UE5H)\n");
        assert_eq!(
            t("![a](a.svg \"題\")"),
            "![a](data:image/svg+xml;base64,PHN2Zy8+ \"題\")\n"
        );
        // 絶対パスでも、許した場所の下なら埋め込む。
        let abs = root.path().join("ok.png").display().to_string();
        assert!(t(&format!("![a]({abs})")).contains("data:image/png;base64,UE5H"));
        // 許した場所の外・`..`・外を指すリンク・画像でない拡張子・大きすぎる・存在しない・URL は、そのまま。
        for line in [
            format!("![a]({})", outside.path().join("secret.png").display()),
            "![a](../secret.png)".to_string(),
            "![a](link.png)".to_string(),
            "![a](note.txt)".to_string(),
            "![a](big.png)".to_string(),
            "![a](missing.png)".to_string(),
            "![a](https://example.com/x.png)".to_string(),
            "![a](data:image/png;base64,AAAA)".to_string(),
            "![a](#frag)".to_string(),
        ] {
            assert_eq!(t(&line), format!("{line}\n"), "{line}");
        }
        // 1 行に複数。
        assert_eq!(
            t("![a](ok.png) と ![b](missing.png) と ![c](ok.png)"),
            "![a](data:image/png;base64,UE5H) と ![b](missing.png) と ![c](data:image/png;base64,UE5H)\n"
        );
    }

    #[test]
    fn svg_size_comes_from_the_view_box() {
        let svg = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 291.4 115.6"><g/></svg>"#;
        assert_eq!(svg_dims(svg), Some((291, 116)));
        assert_eq!(dims_attrs(svg), " width=\"291\" height=\"116\"");
        // 区切りがカンマでも読む。viewBox がない・数が足りない・極端な大きさ・0 は、大きさを付けない。
        assert_eq!(
            svg_dims(br#"<svg viewBox="-17,-17,300,80">"#),
            Some((300, 80))
        );
        for bad in [
            &br#"<svg>"#[..],
            br#"<svg viewBox="0 0 10">"#,
            br#"<svg viewBox="0 0 0 10">"#,
            br#"<svg viewBox="0 0 99999 10">"#,
            br#"<svg viewBox="0 0 x y">"#,
        ] {
            assert_eq!(svg_dims(bad), None, "{}", String::from_utf8_lossy(bad));
            assert_eq!(dims_attrs(bad), "");
        }
        let fig = figure_html(svg, "alt", "a -> b");
        assert!(
            fig.contains("\" width=\"291\" height=\"116\" alt=\"alt\">"),
            "{fig}"
        );
    }

    #[test]
    fn an_unclosed_capture_fence_is_kept_as_is() {
        let e = env("/nonexistent/d2", vec![]);
        let src = "# t\n\n```d2\na -> b\n";
        assert_eq!(transform(src, &e), src);
    }

    #[test]
    fn nothing_to_replace_returns_the_same_text() {
        let e = env("/nonexistent/d2", vec![]);
        let src = "# 題\n\n## 一\n\n本文 ![x](https://example.com/a.png)\n\n```bash\nls\n```\n";
        assert_eq!(transform(src, &e), src);
    }

    #[test]
    fn stage_chain_source_shape() {
        let st = |n: u32, t: &str| Stage {
            number: n,
            title: t.into(),
        };
        // 段 0 は含めない。1 段だけなら、図にしない。
        assert_eq!(stage_chain_source(&[st(0, "済"), st(1, "土台")]), None);
        let s = stage_chain_source(&[
            st(0, "済"),
            st(1, "土台と印刷。印刷ボタン"),
            st(2, "構造化(要約)"),
            st(3, "とても長い名前の段で、十二文字を超える"),
        ])
        .unwrap();
        assert!(s.starts_with("direction: right\n"), "{s}");
        assert!(s.contains("s1: \"段1\\n土台と印刷\"\n"), "{s}");
        assert!(s.contains("s2: \"段2\\n構造化\"\n"), "{s}");
        assert!(
            s.contains("s3: \"段3\\nとても長い名前の段で、十…\"\n"),
            "{s}"
        );
        assert!(s.trim_end().ends_with("s1 -> s2 -> s3"), "{s}");
        // d2 の文字列として危ない文字は逃がす。
        let q = stage_chain_source(&[st(1, "a\"b\\c"), st(2, "x")]).unwrap();
        assert!(q.contains("\"段1\\na\\\"b\\\\c\""), "{q}");
    }

    #[test]
    fn stage_chain_block_is_drawn_or_omitted() {
        let d = tempfile::tempdir().unwrap();
        let st = |n: u32| Stage {
            number: n,
            title: "題".into(),
        };
        let stages = [st(1), st(2)];
        let ok = env(&fake_d2(d.path(), false), vec![]);
        let mut b = None;
        for _ in 0..20 {
            b = stage_chain_block(&stages, &ok);
            if b.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let b = b.expect("描ける");
        assert!(b.starts_with("<details class=\"plan-chain\" open>"), "{b}");
        assert!(b.contains("alt=\"段の連鎖: 段1 → 段2\""), "{b}");
        assert!(!b.contains("\n\n"), "{b:?}");
        // d2 がなければ、図は出さない(要約の他の部品は出る)。
        assert_eq!(
            stage_chain_block(&stages, &env("/nonexistent/d2", vec![])),
            None
        );
    }

    #[test]
    fn the_time_budget_stops_drawing() {
        let d = tempfile::tempdir().unwrap();
        let mut e = env(&fake_d2(d.path(), false), vec![]);
        e.deadline = Instant::now();
        let out = transform("```d2\na -> b\n```\n", &e);
        assert!(out.contains("図を描く時間の上限を超えた"), "{out}");
        assert!(out.contains("```d2\na -> b\n```\n"), "{out}");
    }
}
