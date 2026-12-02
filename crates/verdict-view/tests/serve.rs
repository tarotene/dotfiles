//! 手元の待受けの経路: 実際の `build.sh` でページを作り、待受けを別のスレッドで動かして、`/save`・`/docs`・`/confirm` を
//! loopback の TCP で通す。`jq`(`build.sh` と保存先の検査が使う)がない環境では、何もせず戻る。

use loopback_page::{http, read_state};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use verdict_view::{run, Config};

fn verdict_page_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../config/agents/skills/inbox-adjudication/reference/verdict-page")
}

fn have_jq() -> bool {
    std::process::Command::new("jq")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn cfg(state_dir: PathBuf, idle: Duration) -> Config {
    Config {
        build_sh: verdict_page_dir().join("build.sh"),
        state_dir,
        window: None,
        idle_limit: idle,
        final_grace: Duration::from_millis(200),
    }
}

/// 架空の入力から `drafts[]` を除いたものを書く(下書きは、`reply-coverage` の検査に合格した最終稿でないとページを作らない)。
fn items_without_drafts(dir: &std::path::Path) -> PathBuf {
    let src = verdict_page_dir().join("fixtures/valid.items.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(src).unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("drafts");
    let out = dir.join("items.json");
    std::fs::write(&out, v.to_string()).unwrap();
    out
}

struct Session {
    port: u16,
    token: String,
    run_dir: PathBuf,
    handle: std::thread::JoinHandle<(i32, String, String)>,
    _dir: tempfile::TempDir,
}

fn start(key: &str, idle: Duration) -> Session {
    let dir = tempfile::tempdir().unwrap();
    let state_dir = dir.path().join("state");
    let items = items_without_drafts(dir.path());
    let run_dir = state_dir.join(key);
    let c = cfg(state_dir, idle);
    let key_owned = key.to_string();
    let handle = std::thread::spawn(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&c, &items, Some(&key_owned), false, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    });
    let started = Instant::now();
    let (port, token) = loop {
        if let Some(s) = read_state(&run_dir.join("serve.json")) {
            break s;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "待受けが立ち上がらない"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    Session {
        port,
        token,
        run_dir,
        handle,
        _dir: dir,
    }
}

impl Session {
    fn get(&self, tail: &str) -> (u16, String) {
        http(
            self.port,
            "GET",
            &format!("/{}/{tail}", self.token),
            &[],
            None,
            Duration::from_secs(5),
        )
        .unwrap()
    }

    fn post(&self, tail: &str, body: &Value) -> (u16, Value) {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let (c, b) = http(
            self.port,
            "POST",
            &format!("/{}/{tail}", self.token),
            &[
                ("Origin", origin.as_str()),
                ("Content-Type", "application/json"),
            ],
            Some(&body.to_string()),
            Duration::from_secs(5),
        )
        .unwrap();
        (c, serde_json::from_str(&b).unwrap_or(Value::Null))
    }
}

fn verdict_doc(key: &str, verdict: &str) -> Value {
    json!({"key": key, "verdict": verdict, "owner": "", "option": "", "note": "", "at": "2026-12-02T00:00:00.000Z"})
}

#[test]
fn page_save_restore_and_confirm_end_to_end() {
    if !have_jq() {
        return;
    }
    let s = start("e2e-1", Duration::from_secs(60));
    // ページが配られ、手元の待受けとつながっていると知らせる meta が入る。
    let (c, page) = s.get("");
    assert_eq!(c, 200);
    assert!(page.contains(r#"<meta name="verdict-transport" content="local">"#));
    assert!(page.contains(r#"<meta name="verdict-run" content="e2e-1">"#));
    assert_eq!(s.get("state").1, r#"{"phase":"open"}"#);

    // 保存先の形の文書だけが保存される。
    let key = "gmail:thread0001/msg0001";
    let id = verdict_view::doc_id(key);
    let (c, _) = s.post(
        "save",
        &json!({"coll": "verdicts", "id": id, "doc": verdict_doc(key, "decide")}),
    );
    assert_eq!(c, 200);
    // 再読み込みで戻る。
    let docs: Value = serde_json::from_str(&s.get("docs").1).unwrap();
    assert_eq!(docs["verdicts"][&id]["verdict"], "decide");
    assert!(s
        .run_dir
        .join("verdicts")
        .join(format!("{id}.json"))
        .is_file());

    // 全体向けのフィードバックも同じ形。
    let (c, _) = s.post(
        "save",
        &json!({"coll": "guidance", "id": "standing", "doc": {"text": "次から短く", "at": "2026-12-02T00:00:00.000Z"}}),
    );
    assert_eq!(c, 200);

    // 確定: 出力に、保存した文書がそのまま入る。
    let (c, r) = s.post("confirm", &json!({"summary": {"chosen": 1}}));
    assert_eq!((c, r["phase"].as_str()), (200, Some("confirmed")));
    assert_eq!(s.get("state").1, r#"{"phase":"confirmed"}"#);
    // 確定のあとは、保存も 2 回目の確定も受けない。
    let (c, _) = s.post(
        "save",
        &json!({"coll": "verdicts", "id": id, "doc": verdict_doc(key, "pass")}),
    );
    assert_eq!(c, 409);
    assert_eq!(s.post("confirm", &json!({})).0, 409);

    let (code, out, err) = s.handle.join().unwrap();
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().count(), 1, "標準出力は 1 行の JSON だけ: {out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["confirmed"], true);
    assert_eq!(v["run"], "e2e-1");
    assert_eq!(v["summary"]["chosen"], 1);
    assert_eq!(v["verdicts"][&id]["verdict"], "decide");
    assert_eq!(v["guidance"]["standing"]["text"], "次から短く");
    assert!(err.contains("確定されました"), "{err}");
}

#[test]
fn save_rejects_what_the_storage_schema_would_not_accept() {
    if !have_jq() {
        return;
    }
    let s = start("reject-1", Duration::from_secs(60));
    let key = "gmail:thread0001/msg0001";
    let id = verdict_view::doc_id(key);
    let bad: [(&str, Value); 7] = [
        // verdict が語彙の外。
        (
            "verdicts",
            json!({"coll":"verdicts","id":id,"doc":verdict_doc(key,"maybe")}),
        ),
        // 文書 id が key から導いた値と違う。
        (
            "verdicts",
            json!({"coll":"verdicts","id":"other.id","doc":verdict_doc(key,"decide")}),
        ),
        // 余計な欄(Schema は additionalProperties: false)。
        (
            "verdicts",
            json!({"coll":"verdicts","id":id,"doc":{"key":key,"verdict":"decide","at":"2026-12-02T00:00:00.000Z","body":"本文は入れない"}}),
        ),
        // メモが 1000 文字を超える。
        (
            "verdicts",
            json!({"coll":"verdicts","id":id,"doc":{"key":key,"verdict":"other","note":"あ".repeat(1001),"at":"2026-12-02T00:00:00.000Z"}}),
        ),
        // 知らないコレクション。
        (
            "x",
            json!({"coll":"x","id":id,"doc":verdict_doc(key,"decide")}),
        ),
        // guidance は standing だけ。
        (
            "guidance",
            json!({"coll":"guidance","id":"other","doc":{"text":"t","at":"2026-12-02T00:00:00.000Z"}}),
        ),
        // パスに出る文字は、文書 id に使えない。
        (
            "verdicts",
            json!({"coll":"verdicts","id":"../x","doc":verdict_doc(key,"decide")}),
        ),
    ];
    for (name, body) in bad {
        let (c, r) = s.post("save", &body);
        assert_eq!(c, 400, "{name}: {body} → {r}");
        assert!(r["error"].is_string());
    }
    // 保存は 1 件も増えていない。
    let docs: Value = serde_json::from_str(&s.get("docs").1).unwrap();
    assert!(docs["verdicts"].as_object().unwrap().is_empty());
    // 後始末: 確定して終わらせる。
    assert_eq!(s.post("confirm", &json!({})).0, 200);
    assert_eq!(s.handle.join().unwrap().0, 0);
}

#[test]
fn a_wrong_origin_or_a_wrong_token_never_reaches_the_handlers() {
    if !have_jq() {
        return;
    }
    let s = start("guard-1", Duration::from_secs(60));
    // Origin のない POST は、別のページから送り込まれたものと区別できないので、受けない。
    let (c, _) = http(
        s.port,
        "POST",
        &format!("/{}/confirm", s.token),
        &[("Content-Type", "application/json")],
        Some("{}"),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(c, 403);
    // 合言葉が違う。
    let (c, _) = http(
        s.port,
        "GET",
        "/wrong/state",
        &[],
        None,
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(c, 404);
    assert_eq!(s.get("state").1, r#"{"phase":"open"}"#);
    assert_eq!(s.post("confirm", &json!({})).0, 200);
    assert_eq!(s.handle.join().unwrap().0, 0);
}

#[test]
fn an_idle_session_ends_with_code_8_and_keeps_what_was_saved() {
    if !have_jq() {
        return;
    }
    let s = start("idle-1", Duration::from_millis(600));
    let key = "gmail:thread0001/msg0001";
    let id = verdict_view::doc_id(key);
    assert_eq!(
        s.post(
            "save",
            &json!({"coll": "verdicts", "id": id, "doc": verdict_doc(key, "decide")})
        )
        .0,
        200
    );
    let run_dir = s.run_dir.clone();
    let (code, out, err) = s.handle.join().unwrap();
    assert_eq!(code, 8, "{err}");
    assert!(out.is_empty(), "確定していないので、標準出力は空: {out}");
    assert!(err.contains("--run idle-1"), "{err}");
    // 保存した分は残る。状態ファイル(合言葉)は消える。
    assert!(run_dir
        .join("verdicts")
        .join(format!("{id}.json"))
        .is_file());
    assert!(!run_dir.join("serve.json").exists());
}

#[test]
fn bad_input_ends_with_the_documented_codes() {
    let dir = tempfile::tempdir().unwrap();
    let c = cfg(dir.path().join("state"), Duration::from_secs(1));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    // 入力がない。
    assert_eq!(
        run(
            &c,
            &dir.path().join("nope.json"),
            Some("k1"),
            false,
            &mut out,
            &mut err
        ),
        1
    );
    // 鍵が閉じた形でない(パスに入るので)。
    let items = dir.path().join("items.json");
    std::fs::write(&items, "{}").unwrap();
    assert_eq!(run(&c, &items, Some("../x"), false, &mut out, &mut err), 2);
    // Schema に適合しない入力は、ページを作らない(build.sh が止める)。
    if have_jq() {
        assert_eq!(run(&c, &items, Some("k2"), false, &mut out, &mut err), 1);
        assert!(String::from_utf8_lossy(&err).contains("ページを作れませんでした"));
    }
    assert!(out.is_empty());
}
