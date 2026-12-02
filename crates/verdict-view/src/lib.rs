//! verdict-view — 裁定ページを、手元(`127.0.0.1`)の待受けで配り、本人が確定したら、裁定の JSON を標準出力へ出して終わる。
//!
//! 背景で起動して(`run_in_background`)、**終了そのものを「確定した」の合図にする**。待つプロセスが確定を受けるので、
//! 確定が戻る相手(待っているセッション)がいない状態が作れない。Artifact のコメントで起こす経路(見張りが切れる・
//! plan mode では動かない)に頼らない。設計と根拠: `docs/adr/` の「裁定ページの手元の待受けと確定の戻し方」、
//! `docs/agents/verdict-view.md`。
//!
//! ```text
//! verdict-view <items.json> ─ build.sh ─▶ page.html ─ 配る ─▶ Chrome の専用ウィンドウ(ページの JS)
//!        ▲                                                         │ POST /save(項目ごと)  GET /docs(再読み込みで戻す)
//!        └──── 標準出力に裁定の JSON、終了コード 0 ◀── POST /confirm ──┘
//! ```
//!
//! - 保存先の形は、Artifact の `db` と同じ(`verdicts.schema.json`)。`/save` は、その Schema で文書を検査し、`verdicts` の
//!   文書 id が `key` から導いた値と一致しないものを受けない(読む側の契約と食い違う文書が、書けない)。
//! - 待受けは `127.0.0.1` だけ。合言葉・Host・Origin・CSP の定めは `loopback-page`。
//! - 終了コード: 0 = 確定した、1 = 入力・生成・起動の失敗、2 = 使い方、8 = 無操作が続いて終えた(保存した分は残る。
//!   `--run <鍵>` で同じ回を開き直せる)。

use loopback_page::{
    bind, insert_in_head, post_from_page, random_token, remove_own_state, respond, respond_json,
    route, serve_loop, write_state,
};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 保存する文書のコレクション。`verdicts` と、全体向けのフィードバック(`guidance/standing`)だけ(Schema の `oneOf`)。
const COLLECTIONS: [&str; 2] = ["verdicts", "guidance"];

/// 起動の設定。`main` は `from_env` で作る。テストは自分で組む(環境変数で、除外コマンドの口を広げない)。
pub struct Config {
    /// 裁定ページの生成器(`inbox-adjudication/reference/verdict-page/build.sh`)。Schema は、同じ置き場にある。
    pub build_sh: PathBuf,
    /// 回ごとの置き場の親(`<ここ>/<回の鍵>/`)。
    pub state_dir: PathBuf,
    /// 専用ウィンドウの開き方。`None` なら開かない。
    pub window: Option<app_window::AppWindow>,
    /// 何の操作もないまま待つ上限。超えたら、終了コード 8 で終える。
    pub idle_limit: Duration,
    /// 確定を受けてから、ページが応答を読み切れるように待つ時間。
    pub final_grace: Duration,
}

impl Config {
    pub fn from_env() -> Config {
        let home = process_env::home();
        let rel = "skills/inbox-adjudication/reference/verdict-page/build.sh";
        let build_sh = [".claude", ".agents"]
            .iter()
            .map(|d| home.join(d).join(rel))
            .find(|p| p.is_file())
            .unwrap_or_else(|| home.join(".claude").join(rel));
        Config {
            build_sh,
            state_dir: process_env::Xdg::State
                .resolve_lossy()
                .join("claude")
                .join("verdict-view"),
            // ブラウザ・窓の大きさ・darwin の .app は固定で、環境変数では替えられない(`show-image` と同じ。除外コマンドの口を広げない)。
            window: Some(app_window::AppWindow {
                browser: "google-chrome".to_owned(),
                window_size: "1000,900".to_owned(),
                darwin_chrome_app: "/Applications/Google Chrome.app".to_owned(),
                uname_override: String::new(),
            }),
            idle_limit: Duration::from_secs(6 * 3600),
            final_grace: Duration::from_millis(1500),
        }
    }
}

/// `verdicts` の文書 id: `key` の `:` と `/` を `.` に、`=` を `+` に換えたもの(`verdicts.schema.json`、ページの `docId`)。
pub fn doc_id(key: &str) -> String {
    key.chars()
        .map(|c| match c {
            ':' | '/' => '.',
            '=' => '+',
            c => c,
        })
        .collect()
}

/// 回の鍵として使える文字列か(英数字と `.` `_` `-`、64 文字まで、`.` で始まらない)。パスに入るので、閉じた形に限る。
pub fn valid_run_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 文書 id として使える文字列か(db の文書 id と同じ: 英数字と `_ - . ~ : @ +`、200 文字まで)。
fn valid_doc_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.~:@+".contains(&b))
}

/// 保存する文書を、`verdicts.schema.json` で検査する(`build.sh` と同じ jq の検証器)。違反を、画面に出せる文字列で返す。
fn validate_doc(schema_dir: &Path, coll: &str, id: &str, doc: &Value) -> Result<(), String> {
    if !COLLECTIONS.contains(&coll) {
        return Err(format!("コレクションが読めません: {coll}"));
    }
    if !valid_doc_id(id) {
        return Err(format!("文書 id が読めません: {id}"));
    }
    let Some(obj) = doc.as_object() else {
        return Err("文書がオブジェクトではありません".to_string());
    };
    match coll {
        "verdicts" => {
            let key = obj.get("key").and_then(Value::as_str).unwrap_or("");
            if doc_id(key) != id {
                return Err(format!(
                    "文書 id が key と合いません(key {key:?} の文書 id は {:?})",
                    doc_id(key)
                ));
            }
        }
        _ => {
            if id != "standing" || !obj.contains_key("text") {
                return Err("guidance の文書は standing だけです".to_string());
            }
        }
    }
    let mut child = Command::new("jq")
        .args(["-nr", "--slurpfile", "s"])
        .arg(schema_dir.join("verdicts.schema.json"))
        .args(["--slurpfile", "d", "/dev/stdin", "-f"])
        .arg(schema_dir.join("schema-validate.jq"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("jq を起動できません: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(doc.to_string().as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("jq が失敗しました: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "検証器が失敗しました: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let violations = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if violations.is_empty() {
        Ok(())
    } else {
        Err(format!("保存先の形に合いません: {violations}"))
    }
}

/// 回の置き場から、保存した文書を全部読む(`{コレクション: {文書 id: 文書}}`)。
fn read_docs(run_dir: &Path) -> Value {
    let mut all = Map::new();
    for coll in COLLECTIONS {
        let mut docs = Map::new();
        if let Ok(rd) = fs::read_dir(run_dir.join(coll)) {
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if let Some(doc) = fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                {
                    docs.insert(id.to_string(), doc);
                }
            }
        }
        all.insert(coll.to_string(), Value::Object(docs));
    }
    Value::Object(all)
}

/// 文書を、書きかけを読まれないよう、置き換えで書く。
fn write_doc(run_dir: &Path, coll: &str, id: &str, doc: &Value) -> std::io::Result<()> {
    let dir = run_dir.join(coll);
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{id}.json.tmp"));
    fs::write(&tmp, doc.to_string())?;
    fs::rename(&tmp, dir.join(format!("{id}.json")))
}

// ── 共有の状態とルート ────────────────────────────────────────────────────────

struct Inner {
    /// 確定したときの出力(標準出力へ出す JSON)。`Some` になったら、保存は受けない。
    confirmed: Option<Value>,
    confirmed_at: Option<Instant>,
    /// 何かが最後に操作した時刻(無操作の見張り)。
    last_seen: Instant,
}

struct Shared {
    inner: Mutex<Inner>,
    token: String,
    port: u16,
    page: Vec<u8>,
    run_key: String,
    run_dir: PathBuf,
    /// `verdicts.schema.json` と `schema-validate.jq` のある置き場(`build.sh` と同じ)。
    schema_dir: PathBuf,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn touch(&self) {
        self.lock().last_seen = Instant::now();
    }
}

fn handle(mut stream: TcpStream, sh: &Shared) {
    let Some(routed) = route(&mut stream, sh.port, &sh.token) else {
        return;
    };
    let (req, tail) = (routed.req, routed.tail.as_str());
    match (req.method.as_str(), tail) {
        ("GET", "") => {
            sh.touch();
            // ページは、この meta で手元の待受けとつながっていると知る(Artifact の中では、この meta はない)。
            let meta = format!(
                "<meta name=\"verdict-transport\" content=\"local\"><meta name=\"verdict-run\" content=\"{}\">",
                sh.run_key
            );
            let page = insert_in_head(&sh.page, &meta);
            respond(&mut stream, 200, "text/html; charset=utf-8", &page, true);
        }
        ("GET", "state") => {
            sh.touch();
            let g = sh.lock();
            let phase = if g.confirmed.is_some() {
                "confirmed"
            } else {
                "open"
            };
            drop(g);
            respond_json(&mut stream, 200, &json!({"phase": phase}));
        }
        ("GET", "docs") => {
            sh.touch();
            respond_json(&mut stream, 200, &read_docs(&sh.run_dir));
        }
        ("POST", "bye") => respond_json(&mut stream, 200, &json!({"ok": true})),
        ("POST", "save") => {
            if !post_from_page(&mut stream, &req, sh.port) {
                return;
            }
            let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
                respond_json(
                    &mut stream,
                    400,
                    &json!({"error": "本文が JSON ではありません"}),
                );
                return;
            };
            let coll = body.get("coll").and_then(Value::as_str).unwrap_or("");
            let id = body.get("id").and_then(Value::as_str).unwrap_or("");
            let doc = body.get("doc").cloned().unwrap_or(Value::Null);
            if let Err(e) = validate_doc(&sh.schema_dir, coll, id, &doc) {
                respond_json(&mut stream, 400, &json!({"error": e}));
                return;
            }
            let mut g = sh.lock();
            g.last_seen = Instant::now();
            if g.confirmed.is_some() {
                drop(g);
                respond_json(&mut stream, 409, &json!({"error": "すでに確定しています"}));
                return;
            }
            // 書いている間は、確定を通さない(確定の出力が、書きかけの文書を読まないように)。
            let written = write_doc(&sh.run_dir, coll, id, &doc);
            drop(g);
            match written {
                Ok(()) => respond_json(&mut stream, 200, &json!({"ok": true})),
                Err(e) => respond_json(
                    &mut stream,
                    500,
                    &json!({"error": format!("保存できません: {e}")}),
                ),
            }
        }
        ("POST", "confirm") => {
            if !post_from_page(&mut stream, &req, sh.port) {
                return;
            }
            let summary = serde_json::from_slice::<Value>(&req.body)
                .ok()
                .and_then(|v| v.get("summary").cloned())
                .unwrap_or(Value::Null);
            let mut g = sh.lock();
            g.last_seen = Instant::now();
            if g.confirmed.is_some() {
                drop(g);
                respond_json(&mut stream, 409, &json!({"error": "すでに確定しています"}));
                return;
            }
            let docs = read_docs(&sh.run_dir);
            g.confirmed = Some(json!({
                "confirmed": true,
                "run": sh.run_key,
                "dir": sh.run_dir,
                "summary": summary,
                "verdicts": docs["verdicts"],
                "guidance": docs["guidance"],
            }));
            g.confirmed_at = Some(Instant::now());
            drop(g);
            respond_json(&mut stream, 200, &json!({"ok": true, "phase": "confirmed"}));
        }
        _ => respond_json(&mut stream, 404, &json!({"error": "ありません"})),
    }
}

// ── 起動 ────────────────────────────────────────────────────────────────────

/// 既定の回の鍵(`<UNIX 秒>-<pid>`)。
fn default_run_key() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}-{}", std::process::id())
}

/// 項目の表(`items.json`)からページを作り、手元の待受けで配って、確定を待つ。確定したら、裁定の JSON を `out` へ 1 行出して 0 を返す。
/// 進み具合と URL は `err` へ出す。
pub fn run(
    cfg: &Config,
    items: &Path,
    run_key: Option<&str>,
    open_window: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let key = run_key.map_or_else(default_run_key, str::to_string);
    if !valid_run_key(&key) {
        let _ = writeln!(
            err,
            "verdict-view: --run の鍵が読めません: {key}(英数字と . _ - の 64 文字まで)"
        );
        return 2;
    }
    if !items.is_file() {
        let _ = writeln!(err, "verdict-view: {} が読めません", items.display());
        return 1;
    }
    let run_dir = cfg.state_dir.join(&key);
    if fs::create_dir_all(run_dir.join("verdicts")).is_err()
        || fs::create_dir_all(run_dir.join("guidance")).is_err()
    {
        let _ = writeln!(
            err,
            "verdict-view: 置き場を作れません: {}",
            run_dir.display()
        );
        return 1;
    }
    let _ = fs::set_permissions(&cfg.state_dir, fs::Permissions::from_mode(0o700));
    let _ = fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700));
    let page_path = run_dir.join("page.html");
    let built = Command::new("bash")
        .arg(&cfg.build_sh)
        .arg("--data")
        .arg(items)
        .arg("--out")
        .arg(&page_path)
        .stdin(Stdio::null())
        .output();
    match built {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let _ = writeln!(
                err,
                "verdict-view: ページを作れませんでした(build.sh の終了コード {})\n{}",
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stderr).trim()
            );
            return 1;
        }
        Err(e) => {
            let _ = writeln!(
                err,
                "verdict-view: build.sh を起動できません({}): {e}",
                cfg.build_sh.display()
            );
            return 1;
        }
    }
    let _ = fs::copy(items, run_dir.join("items.json"));
    let Ok(page) = fs::read(&page_path) else {
        let _ = writeln!(err, "verdict-view: 作ったページを読めません");
        return 1;
    };
    let Some(schema_dir) = cfg.build_sh.parent().map(Path::to_path_buf) else {
        return 1;
    };
    let Some((listener, port)) = bind() else {
        let _ = writeln!(err, "verdict-view: 待受けを作れません(127.0.0.1)");
        return 1;
    };
    let Some(token) = random_token() else {
        return 1;
    };
    let state_path = run_dir.join("serve.json");
    if write_state(&state_path, port, &token).is_err() {
        let _ = writeln!(err, "verdict-view: 状態ファイルを書けません");
        return 1;
    }
    let url = format!("http://127.0.0.1:{port}/{token}/");
    let _ = writeln!(err, "verdict-view: ページ {url}");
    let _ = writeln!(err, "verdict-view: 保存先 {}", run_dir.display());
    if open_window {
        match &cfg.window {
            Some(w) if w.browser_available() && w.has_display() => {
                w.open_url(&url);
                let _ = writeln!(
                    err,
                    "verdict-view: 専用ウィンドウを開きました。確定を待っています"
                );
            }
            Some(_) => {
                let _ = writeln!(
                    err,
                    "verdict-view: ウィンドウを開けません(画面かブラウザがありません)。上の URL を、この端末のブラウザで開いてください"
                );
            }
            None => {}
        }
    }

    let now = Instant::now();
    let sh = Arc::new(Shared {
        inner: Mutex::new(Inner {
            confirmed: None,
            confirmed_at: None,
            last_seen: now,
        }),
        token: token.clone(),
        port,
        page,
        run_key: key,
        run_dir,
        schema_dir,
    });
    let handler = {
        let sh = sh.clone();
        Arc::new(move |stream: TcpStream| handle(stream, &sh))
    };
    let (idle_limit, final_grace) = (cfg.idle_limit, cfg.final_grace);
    serve_loop(&listener, handler, || {
        let g = sh.lock();
        match g.confirmed_at {
            // 確定した。ページが応答を読み切れるまで待ってから終える。
            Some(at) => at.elapsed() > final_grace,
            None => g.last_seen.elapsed() > idle_limit,
        }
    });
    remove_own_state(&state_path, &token);
    let confirmed = sh.lock().confirmed.take();
    match confirmed {
        Some(v) => {
            let _ = writeln!(out, "{v}");
            let _ = out.flush();
            let _ = writeln!(err, "verdict-view: 確定されました");
            0
        }
        None => {
            let _ = writeln!(
                err,
                "verdict-view: 無操作が続いたので終えます(保存した分は残っています。`--run {}` で開き直せます)",
                sh.run_key
            );
            8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_id_matches_the_schema_rule() {
        // verdicts.schema.json の例: gmail:AbC_1/dEf-2 は gmail.AbC_1.dEf-2、gh:a=2fb/12 は gh.a+2fb.12。
        assert_eq!(doc_id("gmail:AbC_1/dEf-2"), "gmail.AbC_1.dEf-2");
        assert_eq!(doc_id("gh:a=2fb/12"), "gh.a+2fb.12");
    }

    #[test]
    fn run_keys_and_doc_ids_are_closed_forms() {
        assert!(valid_run_key("20261202-1"));
        assert!(valid_run_key("a.b_c-d"));
        for bad in ["", ".hidden", "a/b", "a b", "あ", &"x".repeat(65), ".."] {
            assert!(!valid_run_key(bad), "{bad}");
        }
        assert!(valid_doc_id("gmail.AbC_1.dEf-2"));
        assert!(valid_doc_id("gh.a+2fb.12"));
        for bad in ["", ".x", "a/b", "a b", "a=b", &"x".repeat(201)] {
            assert!(!valid_doc_id(bad), "{bad}");
        }
    }

    #[test]
    fn docs_are_written_whole_and_read_back_by_collection() {
        let d = tempfile::tempdir().unwrap();
        write_doc(d.path(), "verdicts", "gmail.t.m", &json!({"key": "k"})).unwrap();
        write_doc(d.path(), "guidance", "standing", &json!({"text": "t"})).unwrap();
        // 書きかけ(.tmp)と、JSON でないファイルは読まない。
        fs::write(d.path().join("verdicts").join("x.json.tmp"), "{").unwrap();
        fs::write(d.path().join("verdicts").join("bad.json"), "{").unwrap();
        let all = read_docs(d.path());
        assert_eq!(all["verdicts"]["gmail.t.m"]["key"], "k");
        assert_eq!(all["guidance"]["standing"]["text"], "t");
        assert_eq!(all["verdicts"].as_object().unwrap().len(), 1);
    }
}
