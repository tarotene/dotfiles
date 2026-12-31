//! plan-view の hook / CLI 経路(旧 `plan-view.sh --selftest` の全ケース、#412)。
//!
//! `PLAN_VIEW_UNDER_TEST` に実行ファイルのパスがあればそれを起動する(移植の段2:
//! bash 版 `config/claude/hooks/plan-view.sh` に向けて緑にするため)。なければ
//! Rust 版。pandoc がない環境では HTML 生成系のケースを skip する(bash 版と同じ)。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn under_test() -> PathBuf {
    match std::env::var_os("PLAN_VIEW_UNDER_TEST") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => PathBuf::from(env!("CARGO_BIN_EXE_plan-view")),
    }
}

fn repo_css() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/claude/assets/plan-view.css")
}

fn have_pandoc() -> bool {
    Command::new("pandoc")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// 1 ケース分の隔離環境(偽ブラウザ・偽 open・VIEW_DIR・HOME)。
struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let e = Env {
            dir: tempfile::tempdir().unwrap(),
        };
        // 偽ブラウザ: 渡された引数を記録するだけ。実際に窓は開かない。
        write_exec(
            &e.fake_browser(),
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$FAKE_BROWSER_LOG\"\nexit 0\n",
        );
        // 偽の d2: 標準入力を捨てて、決まった SVG を出す。`FAKE_D2_FAIL` があれば、`err:` の行を出して失敗する。
        write_exec(
            &e.path("fake-d2"),
            "#!/bin/sh\ncat >/dev/null\nif [ -n \"$FAKE_D2_FAIL\" ]; then echo 'err: -:1:1: boom' >&2; exit 1; fi\nprintf '<svg xmlns=\"http://www.w3.org/2000/svg\"><title>fake d2</title></svg>'\n",
        );
        fs::create_dir_all(e.path("fake-open-bin")).unwrap();
        write_exec(
            &e.path("fake-open-bin/open"),
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$FAKE_OPEN_LOG\"\nexit 0\n",
        );
        fs::create_dir_all(e.path("home/.claude/plans")).unwrap();
        e
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn view_dir(&self) -> PathBuf {
        self.path("views")
    }
    fn fake_browser(&self) -> PathBuf {
        self.path("fake-browser")
    }
    fn browser_log(&self) -> PathBuf {
        self.path("browser.log")
    }
    fn open_log(&self) -> PathBuf {
        self.path("open.log")
    }

    /// 既定の env(DISPLAY あり・偽ブラウザ・リポジトリの CSS)で組んだコマンド。
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(under_test());
        c.args(args).current_dir(self.dir.path());
        for k in [
            "PLAN_VIEW_DIR",
            "PLAN_VIEW_PANDOC",
            "PLAN_VIEW_BROWSER",
            "PLAN_VIEW_CSS",
            "PLAN_VIEW_HIGHLIGHT",
            "PLAN_VIEW_WINDOW_SIZE",
            "PLAN_VIEW_RETENTION_DAYS",
            "SKIP_PLAN_VIEW",
            "PLAN_VIEW_UNAME_OVERRIDE",
            "PLAN_VIEW_DARWIN_CHROME_APP",
            "PLAN_VIEW_D2",
            "PLAN_VIEW_SERVE",
            "FAKE_D2_FAIL",
            "WAYLAND_DISPLAY",
        ] {
            c.env_remove(k);
        }
        c.env("HOME", self.path("home"))
            .env("PLAN_VIEW_DIR", self.view_dir())
            .env("PLAN_VIEW_BROWSER", self.fake_browser())
            .env("PLAN_VIEW_CSS", repo_css())
            .env("PLAN_VIEW_D2", self.path("fake-d2"))
            // hook で承認の待受けを起動しない(窓は `file://` で開く)。起動するテストは、個別に `1` にする。
            .env("PLAN_VIEW_SERVE", "0")
            .env("FAKE_BROWSER_LOG", self.browser_log())
            .env("FAKE_OPEN_LOG", self.open_log())
            .env("DISPLAY", ":99");
        c
    }

    fn run(&self, mut c: Command, stdin: &str) -> Output {
        use std::io::Write;
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut sin = child.stdin.take().unwrap();
        let _ = sin.write_all(stdin.as_bytes());
        drop(sin);
        child.wait_with_output().unwrap()
    }

    fn hook_input(&self, sid: &str, plan: Option<&str>, file: Option<&Path>) -> String {
        let mut ti = serde_json::Map::new();
        if let Some(p) = plan {
            ti.insert("plan".into(), p.into());
        }
        if let Some(f) = file {
            ti.insert("planFilePath".into(), f.display().to_string().into());
        }
        serde_json::json!({
            "session_id": sid,
            "cwd": self.dir.path(),
            "hook_event_name": "PreToolUse",
            "tool_name": "ExitPlanMode",
            "permission_mode": "plan",
            "tool_input": ti,
        })
        .to_string()
    }

    fn htmls(&self) -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(self.view_dir()) else {
            return Vec::new();
        };
        let mut v: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "html"))
            .collect();
        v.sort();
        v
    }

    /// ブラウザ起動は切り離し(非同期)なので、ログが `n` 行になるまで短く待つ。
    fn wait_log(&self, log: &Path, n: usize) -> String {
        let start = Instant::now();
        loop {
            let s = fs::read_to_string(log).unwrap_or_default();
            if s.lines().count() >= n || start.elapsed() > Duration::from_secs(5) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 呼ばれないことの確認: 少し待ってもログが空のまま。
    fn settled_log(&self, log: &Path) -> String {
        std::thread::sleep(Duration::from_millis(300));
        fs::read_to_string(log).unwrap_or_default()
    }
}

const INLINE_PLAN: &str =
    "# インラインのプラン\n\n本文である。\n\n```bash\nif true; then echo hi; fi\n```\n";

fn line_of(hay: &str, needle: &str) -> Option<usize> {
    hay.lines().position(|l| l.contains(needle)).map(|i| i + 1)
}

fn mode(p: &Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

// --- CSS ----------------------------------------------------------------

#[test]
fn css_has_no_style_end_tag_and_overrides_skylighting_base() {
    let css = fs::read_to_string(repo_css()).unwrap();
    // style 要素の中では CSS コメントも解釈されず、終了タグの並びで要素が閉じる。
    assert!(!css.to_lowercase().contains("</style"));
    assert!(!css
        .to_lowercase()
        .lines()
        .any(|l| l.contains("</ style") || l.contains("</\tstyle")));
    // skylighting の基底色(`code span` / `div.sourceCode`)をライト側で上書きしている(生成物は、2 つのセレクタを 1 行に出す)。
    assert!(css
        .lines()
        .any(|l| l.trim_start().starts_with("div.sourceCode, code span {")));
}

// --- hook 経路 ----------------------------------------------------------

#[test]
fn hook_inline_plan() {
    if !have_pandoc() {
        eprintln!("skip: pandoc 不在");
        return;
    }
    let e = Env::new();
    let out = e.run(e.cmd(&[]), &e.hook_input("s-plan", Some(INLINE_PLAN), None));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"", "stdout は空");
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1, "HTML が 1 本できる");
    let log = e.wait_log(&e.browser_log(), 1);
    assert_eq!(log.lines().count(), 1, "ブラウザを 1 回呼ぶ: {log}");
    assert!(log.contains("--app=file://"));
    assert!(log.contains("--window-size=1000,900"));
    assert!(log.contains(&format!("--app=file://{}", htmls[0].display())));
    // 生成物名: <date>-<session 先頭 8 文字>.html
    let name = htmls[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with("-s-plan.html"), "{name}");
    assert_eq!(name.len(), "YYYYmmdd-HHMMSS-s-plan.html".len());
    assert_eq!(mode(&htmls[0]), 0o600, "生成物の権限");
    assert_eq!(mode(&e.view_dir()), 0o700, "VIEW_DIR の権限");
    let html = fs::read_to_string(&htmls[0]).unwrap();
    assert!(html.contains("<title>インラインのプラン</title>"));
    assert!(!html.contains("title-block-header"), "h1 が二重にならない");
    assert!(html.contains("plan-view-meta"));
    // メタ行のラベルは cwd の basename
    let label = e.dir.path().file_name().unwrap().to_string_lossy();
    assert!(html.contains(&format!("{label} · ")), "ラベル: {label}");
    // 自前 CSS が skylighting より後ろに入る(順序依存の回帰テスト)。目印は、自前 CSS だけが
    // 定義する `--pv-measure:`。
    let hl = line_of(&html, "/* Keyword */").expect("skylighting");
    let own = line_of(&html, "--pv-measure:").expect("own css");
    assert!(own > hl, "hl={hl} own={own}");
    // ボタンの規則も、同じ生成物の中にあって、skylighting の後ろに入る。
    let buttons = line_of(&html, ".btn-main {").expect("buttons");
    assert!(hl < buttons, "hl={hl} buttons={buttons}");
    // 印刷・コピーの操作と、ページ内の JS が読む原文が入る。
    assert!(html.contains("data-act=\"print\""));
    assert!(html.contains("data-act=\"copy-plan\""));
    assert!(html.contains("id=\"plan-source\""));
    assert!(html.contains("window.print()"));
    // 検証の節がないプランには、チェックリストの印刷も出さない。
    assert!(!html.contains("print-checklist\">"));
    assert!(!html.contains("data-act=\"print-checklist\""));
    // style 要素が本文の前で閉じている(CSS が本文に漏れていない)
    let last_style_end = html
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains("</style>"))
        .map(|(i, _)| i + 1)
        .last()
        .unwrap();
    let body = line_of(&html, "<body").unwrap();
    assert!(last_style_end < body);
    // ライト用のハイライト上書きが載る
    assert!(html.contains("prefers-color-scheme: light"));
    assert!(html.contains("code span.kw"));
    // 一時ファイルは残らない
    let leftovers: Vec<_> = fs::read_dir(e.view_dir())
        .unwrap()
        .filter_map(|x| x.ok())
        .filter(|x| x.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn hook_plan_file_path() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let pf = e.path("from-file.md");
    fs::write(&pf, "# ファイル経由のプラン\n\n本文\n").unwrap();
    let out = e.run(e.cmd(&[]), &e.hook_input("s-file", None, Some(&pf)));
    assert_eq!(out.stdout, b"");
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1);
    let html = fs::read_to_string(&htmls[0]).unwrap();
    assert!(html.contains("<title>ファイル経由のプラン</title>"));
}

#[test]
fn hook_plan_file_without_h1_uses_basename() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let pf = e.path("lucky-name.md");
    fs::write(&pf, "## h2 だけ\n").unwrap();
    e.run(e.cmd(&[]), &e.hook_input("s-base", None, Some(&pf)));
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1);
    let html = fs::read_to_string(&htmls[0]).unwrap();
    assert!(html.contains("<title>lucky-name</title>"), "{html}");
}

#[test]
fn hook_latest_plan() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    fs::write(
        e.path("home/.claude/plans/newest.md"),
        "# 最新のプラン\n\n本文\n",
    )
    .unwrap();
    let out = e.run(e.cmd(&[]), &e.hook_input("s-latest", None, None));
    assert_eq!(out.stdout, b"");
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1);
    assert!(fs::read_to_string(&htmls[0])
        .unwrap()
        .contains("<title>最新のプラン</title>"));
}

#[test]
fn hook_invalid_json_still_renders_latest() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    fs::write(e.path("home/.claude/plans/newest.md"), "# 壊れた入力\n").unwrap();
    let out = e.run(e.cmd(&[]), "{not json");
    assert!(out.status.success());
    assert_eq!(out.stdout, b"");
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1);
    let name = htmls[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with("-unknown.html"), "{name}");
}

#[test]
fn hook_session_id_is_sanitized_and_truncated() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    e.run(
        e.cmd(&[]),
        &e.hook_input("ab/cd:efgh123", Some("# t\n"), None),
    );
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 1);
    let name = htmls[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with("-ab_cd_ef.html"), "{name}");
}

#[test]
fn hook_no_source_is_silent() {
    let e = Env::new();
    let out = e.run(e.cmd(&[]), &e.hook_input("s-none", None, None));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"");
    assert!(e.htmls().is_empty());
    assert_eq!(e.settled_log(&e.browser_log()), "");
}

fn assert_silent_noop(e: &Env, out: &Output) {
    assert!(out.status.success());
    assert_eq!(out.stdout, b"", "stdout は空");
    assert!(e.htmls().is_empty(), "HTML を作らない");
    assert_eq!(e.settled_log(&e.browser_log()), "", "ブラウザを呼ばない");
}

#[test]
fn hook_skip_env() {
    let e = Env::new();
    let mut c = e.cmd(&[]);
    c.env("SKIP_PLAN_VIEW", "1");
    let out = e.run(
        c,
        &e.hook_input("s-skip", Some("# skip されるプラン\n"), None),
    );
    assert_silent_noop(&e, &out);
}

#[test]
fn hook_skip_file() {
    let e = Env::new();
    fs::create_dir_all(e.view_dir()).unwrap();
    fs::write(e.view_dir().join("skip"), "").unwrap();
    let out = e.run(e.cmd(&[]), &e.hook_input("s-skip", Some("# x\n"), None));
    assert_silent_noop(&e, &out);
    assert!(e.view_dir().join("skip").exists());
}

#[test]
fn hook_pandoc_missing() {
    let e = Env::new();
    let mut c = e.cmd(&[]);
    c.env("PLAN_VIEW_PANDOC", "definitely-not-a-real-binary");
    let out = e.run(c, &e.hook_input("s", Some("# x\n"), None));
    assert_silent_noop(&e, &out);
}

#[test]
fn hook_browser_missing() {
    let e = Env::new();
    let mut c = e.cmd(&[]);
    c.env("PLAN_VIEW_BROWSER", "definitely-not-a-real-browser");
    let out = e.run(c, &e.hook_input("s", Some("# x\n"), None));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"");
    assert!(e.htmls().is_empty());
}

#[test]
fn hook_no_display() {
    let e = Env::new();
    let mut c = e.cmd(&[]);
    c.env_remove("DISPLAY");
    let out = e.run(c, &e.hook_input("s", Some("# x\n"), None));
    assert_silent_noop(&e, &out);
}

// --- darwin 分岐(#230、PLAN_VIEW_UNAME_OVERRIDE で実機非依存に検査) -------

fn darwin_cmd(e: &Env, app: &Path) -> Command {
    let mut c = e.cmd(&[]);
    let path = format!(
        "{}:{}",
        e.path("fake-open-bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    c.env_remove("DISPLAY")
        .env("PATH", path)
        .env("PLAN_VIEW_UNAME_OVERRIDE", "Darwin")
        .env("PLAN_VIEW_DARWIN_CHROME_APP", app);
    c
}

#[test]
fn darwin_with_chrome_app_opens_without_display() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let app = e.path("DarwinChromePresent.app");
    fs::create_dir_all(&app).unwrap();
    let out = e.run(
        darwin_cmd(&e, &app),
        &e.hook_input("s", Some(INLINE_PLAN), None),
    );
    assert_eq!(out.stdout, b"");
    assert_eq!(e.htmls().len(), 1);
    let log = e.wait_log(&e.open_log(), 1);
    assert!(
        log.contains(&format!("-a {} --args --app=file://", app.display())),
        "{log}"
    );
    assert!(log.contains("--window-size="));
}

#[test]
fn darwin_without_chrome_app_is_silent() {
    let e = Env::new();
    let app = e.path("DarwinChromeAbsent.app");
    let out = e.run(
        darwin_cmd(&e, &app),
        &e.hook_input("s", Some(INLINE_PLAN), None),
    );
    assert!(out.status.success());
    assert_eq!(out.stdout, b"");
    assert!(e.htmls().is_empty());
    assert_eq!(e.settled_log(&e.open_log()), "");
}

// --- CLI 経路 -----------------------------------------------------------

#[test]
fn cli_no_open_out() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let t1 = e.path("t1.md");
    fs::write(&t1, "# 本当のタイトル\n\n本文\n").unwrap();
    let out_html = e.path("cli.html");
    let out = e.run(
        e.cmd(&[
            "--no-open",
            "--out",
            out_html.to_str().unwrap(),
            t1.to_str().unwrap(),
        ]),
        "",
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{}\n", out_html.display())
    );
    assert!(fs::metadata(&out_html).unwrap().len() > 0);
    assert_eq!(
        e.settled_log(&e.browser_log()),
        "",
        "--no-open なら呼ばない"
    );
}

#[test]
fn cli_stdin() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let out_html = e.path("cli-stdin.html");
    let out = e.run(
        e.cmd(&["--no-open", "--out", out_html.to_str().unwrap(), "-"]),
        "# 標準入力のプラン\n\n本文\n",
    );
    assert!(out.status.success(), "{out:?}");
    let html = fs::read_to_string(&out_html).unwrap();
    assert!(html.contains("<title>標準入力のプラン</title>"));
}

#[test]
fn cli_title_overrides_h1() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let t1 = e.path("t1.md");
    fs::write(&t1, "# 本当のタイトル\n").unwrap();
    let out_html = e.path("cli-title.html");
    e.run(
        e.cmd(&[
            "--no-open",
            "--title",
            "明示タイトル",
            "--out",
            out_html.to_str().unwrap(),
            t1.to_str().unwrap(),
        ]),
        "",
    );
    assert!(fs::read_to_string(&out_html)
        .unwrap()
        .contains("<title>明示タイトル</title>"));
}

#[test]
fn cli_opens_browser_and_defaults_out() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let t1 = e.path("t1.md");
    fs::write(&t1, "# t\n").unwrap();
    let out = e.run(e.cmd(&[t1.to_str().unwrap()]), "");
    assert!(out.status.success(), "{out:?}");
    let printed = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let name = Path::new(&printed).file_name().unwrap().to_string_lossy();
    assert!(
        name.starts_with("cli-") && name.ends_with(".html"),
        "{name}"
    );
    assert!(Path::new(&printed).starts_with(e.view_dir()));
    let log = e.wait_log(&e.browser_log(), 1);
    assert!(log.contains(&format!("--app=file://{printed}")), "{log}");
}

#[test]
fn cli_script_dir_adjacent_css() {
    if !have_pandoc() {
        return;
    }
    // 配備形: ~/.claude/hooks/plan-view(リンク) の隣に plan-view.css。
    let e = Env::new();
    let hooks = e.path("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let link = hooks.join("plan-view");
    std::os::unix::fs::symlink(under_test(), &link).unwrap();
    fs::copy(repo_css(), hooks.join("plan-view.css")).unwrap();
    let t1 = e.path("t1.md");
    fs::write(&t1, "# t\n\n```bash\nls\n```\n").unwrap();
    let out_html = e.path("adj.html");
    let mut c = e.cmd(&[
        "--no-open",
        "--out",
        out_html.to_str().unwrap(),
        t1.to_str().unwrap(),
    ]);
    c.env_remove("PLAN_VIEW_CSS");
    let c = {
        let mut n = Command::new(&link);
        n.args(c.get_args());
        for (k, v) in c.get_envs() {
            match v {
                Some(v) => n.env(k, v),
                None => n.env_remove(k),
            };
        }
        n.current_dir(e.dir.path());
        n
    };
    let out = e.run(c, "");
    assert!(out.status.success(), "{out:?}");
    assert!(fs::read_to_string(&out_html)
        .unwrap()
        .contains("--pv-measure:"));
}

// --- 印刷・コピー(段1) -------------------------------------------------

const CHECKLIST_PLAN: &str = "# 印刷のプラン\n\n## Context\n\n- これは載らない\n\n## 検証\n\n- `cargo test` が通る\n- [x] 画面を撮る\n  - 入れ子は載らない\n\n```text\n- フェンスの中は載らない\n```\n\n## 本人の番\n\n1. 実機で開く\n";

fn render_cli(e: &Env, plan: &str) -> String {
    let src = e.path("p.md");
    fs::write(&src, plan).unwrap();
    let out_html = e.path("out.html");
    let out = e.run(
        e.cmd(&[
            "--no-open",
            "--out",
            out_html.to_str().unwrap(),
            src.to_str().unwrap(),
        ]),
        "",
    );
    assert!(out.status.success(), "{out:?}");
    fs::read_to_string(&out_html).unwrap()
}

#[test]
fn checklist_block_collects_top_level_items_of_verification_sections() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, CHECKLIST_PLAN);
    let start = html.find("<section class=\"print-checklist\">").unwrap();
    let end = start + html[start..].find("</section>").unwrap();
    let block = &html[start..end];
    assert!(block.contains("印刷用チェックリスト"), "{block}");
    // pandoc が `</code>` の後ろで行を折ることがあるので、続きの語は別に見る。
    assert!(block.contains("<code>cargo test</code>"), "{block}");
    assert!(block.contains("が通る"), "{block}");
    assert!(block.contains("画面を撮る"), "{block}");
    assert!(block.contains("実機で開く"), "{block}");
    assert!(block.contains("type=\"checkbox\""), "{block}");
    // 対象の節以外・入れ子・フェンスの中は載らない。
    assert!(!block.contains("これは載らない"), "{block}");
    assert!(!block.contains("入れ子は載らない"), "{block}");
    assert!(!block.contains("フェンスの中は載らない"), "{block}");
    // 書き込み済みの `[x]` も、紙では空の欄から始める。
    assert!(!block.contains("checked"), "{block}");
    // 検証のチェックリストだけを刷るボタンが出る。
    assert!(html.contains("data-act=\"print-checklist\""));
}

#[test]
fn plan_source_cannot_close_the_script_element() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(
        &e,
        "# 閉じない\n\n本文に </script><b id=\"evil\">x</b> と <!-- がある。\n",
    );
    // 原文の script は文書の末尾にある(同じ文字列は、head の JS の説明にも出るので、後ろから探す)。
    let tag = "<script type=\"application/json\" id=\"plan-source\">";
    let start = html.rfind(tag).unwrap();
    let end = start + html[start..].find("</script>").unwrap();
    let json = &html[start + tag.len()..end];
    assert!(json.contains("\\u003c/script>"), "{json}");
    assert!(!json.contains('<'), "script の中に生の < が残る: {json}");
    // JSON として読み戻すと、原文に一致する。
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    assert!(v.as_str().unwrap().contains("</script><b id=\"evil\">"));
}

#[test]
fn open_fence_at_end_does_not_swallow_the_appendix() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# 閉じ忘れ\n\n## 検証\n\n- 通る\n\n```bash\necho hi\n");
    // 付録(原文の script・チェックリスト)がコードブロックの中に取り込まれない。
    let pre_end = html.rfind("</pre>").unwrap();
    let source = html
        .rfind("<script type=\"application/json\" id=\"plan-source\">")
        .unwrap();
    assert!(pre_end < source, "script がコードの中にある");
    assert!(html.contains("<section class=\"print-checklist\">"));
}

// --- 構造化した要約(段2) ---------------------------------------------

const STRUCTURED_PLAN: &str = "# 構造のプラン\n## Context\n\nh1 の直後に空行がない書き方。\n\n## 要求インベントリ\n\n- R1: 「依頼」 — 段1〜2\n- R2: 保留 — Obsolete: 済\n\n## 先行例との対比\n\n- D1: 前処理で行う\n  本命: なし — 延長\n  対抗馬: Lua フィルタ\n  先行例: crates/x/src/lib.rs (取得 2026-11-30)\n  差分: 一致\n  軸: 表現不可能 — 型\n\n## 段\n\n- 段1: 土台\n- 段2: 構造化\n\n## 本人の番\n\n- `claude` を 1 回抜ける\n";

#[test]
fn structured_summary_is_rendered_without_swallowing_the_body() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, STRUCTURED_PLAN);
    // 要約・本人の番(中身は Markdown として描かれる)・対応表・カード。
    assert!(html.contains("class=\"pv-summary\""), "要約");
    assert!(html.contains("<dt>要求</dt><dd>2 件"), "要求の内訳");
    assert!(
        html.contains("<aside class=\"pv-turn\"")
            && html.contains("<code>claude</code> を 1 回抜ける"),
        "本人の番(Markdown の `code` が描かれる)"
    );
    assert!(html.contains("class=\"plan-matrix\""), "対応表");
    assert!(html.contains("class=\"pv-card\""), "カード");
    assert!(html.contains("軸: 表現不可能"), "軸のバッジ");
    // h1 の直後に空行がなくても、本文の見出しが HTML ブロックに飲み込まれない。
    assert!(html.contains("<h2 id=\"context\">Context</h2>"), "{html}");
    // 元の節は、そのまま残る(見出しの数 = 原文の `## ` の数。ページ内の JS がこの一致を前提にする)。
    assert_eq!(html.matches("<h2 ").count(), 5, "h2 の数");
    // 生成した部品の側に、見出し(h1〜h6)を足していない(h1 は題名の 1 つだけ)。
    assert_eq!(html.matches("<h1 ").count(), 1);
    assert_eq!(html.matches("<h3 ").count(), 0);
}

// --- 版の記録と、前の版との差分(段3) --------------------------------

const V1: &str = "# 版のプラン\n\n## 一\n\n古い行\n\n## 消える\n\nx\n";
const V2: &str = "# 版のプラン\n\n## 一\n\n新しい行\n\n## 増える\n\ny\n";
const V3: &str = "# 版のプラン\n\n## 一\n\n三番目の行\n\n## 増える\n\ny\n";

/// hook の出力ファイル名は、秒までの時刻とセッションの先頭で決まる。同じセッションで続けて走らせるときは、
/// 1 秒以上あけて、別のファイルにする(実際の ExitPlanMode は、人が読んで直す間隔であけて起きる)。
fn next_second() {
    std::thread::sleep(Duration::from_millis(1100));
}

#[test]
fn second_submission_in_a_session_shows_the_diff() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    assert!(e
        .run(e.cmd(&[]), &e.hook_input("sess-v", Some(V1), None))
        .status
        .success());
    next_second();
    let out = e.run(e.cmd(&[]), &e.hook_input("sess-v", Some(V2), None));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"", "hook は何も出さない");
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 2, "{htmls:?}");
    let first = fs::read_to_string(&htmls[0]).unwrap();
    let second = fs::read_to_string(&htmls[1]).unwrap();
    // 初めての提出には、差分を出さない。
    assert!(!first.contains("class=\"plan-diff\""));
    // 2 回目: 変更・追加・削除の数と、行の差分、見出しに印を付けるための一覧。
    assert!(second.contains("class=\"plan-diff\""), "{second}");
    assert!(second.contains("v1 → v2: 変更 1 節・追加 1 節・削除 1 節"));
    assert!(second.contains("- 古い行") && second.contains("+ 新しい行"));
    assert!(second.contains("id=\"plan-diff-select\""));
    assert!(second.contains("id=\"plan-diff-marks\""));
    // 版は、置き場に、他人に読ませない権限で残る。
    assert_eq!(mode(&e.view_dir().join("versions")), 0o700);
    assert_eq!(mode(&e.view_dir().join("versions/sess-v")), 0o700);
    assert_eq!(mode(&e.view_dir().join("versions/sess-v/1.md")), 0o600);
    assert_eq!(mode(&e.view_dir().join("versions/sess-v/2.md")), 0o600);
}

#[test]
fn resubmitting_the_same_plan_is_not_a_new_version() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    e.run(e.cmd(&[]), &e.hook_input("sess-same", Some(V1), None));
    next_second();
    e.run(e.cmd(&[]), &e.hook_input("sess-same", Some(V1), None));
    let htmls = e.htmls();
    assert_eq!(htmls.len(), 2);
    for h in &htmls {
        let s = fs::read_to_string(h).unwrap();
        assert!(!s.contains("class=\"plan-diff\""), "同じ内容は、差分なし");
    }
    assert!(e.view_dir().join("versions/sess-same/1.md").exists());
    assert!(!e.view_dir().join("versions/sess-same/2.md").exists());
}

#[test]
fn sessions_do_not_share_versions() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    e.run(e.cmd(&[]), &e.hook_input("sess-a", Some(V1), None));
    e.run(e.cmd(&[]), &e.hook_input("sess-b", Some(V2), None));
    for h in e.htmls() {
        let s = fs::read_to_string(h).unwrap();
        assert!(
            !s.contains("class=\"plan-diff\""),
            "別のセッションの版とは比べない"
        );
    }
}

#[test]
fn cli_file_keeps_versions_across_edits_but_stdin_does_not() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let plan = e.path("edit.md");
    fs::write(&plan, V1).unwrap();
    let out1 = e.path("o1.html");
    let out2 = e.path("o2.html");
    let run = |out: &Path| {
        let o = e.run(
            e.cmd(&[
                "--no-open",
                "--out",
                out.to_str().unwrap(),
                plan.to_str().unwrap(),
            ]),
            "",
        );
        assert!(o.status.success(), "{o:?}");
    };
    run(&out1);
    fs::write(&plan, V2).unwrap();
    run(&out2);
    assert!(!fs::read_to_string(&out1)
        .unwrap()
        .contains("class=\"plan-diff\""));
    assert!(fs::read_to_string(&out2)
        .unwrap()
        .contains("v1 → v2: 変更 1 節・追加 1 節・削除 1 節"));

    // 標準入力には、同じものを指す印がないので、版を記録しない(2 回流しても、差分は出ない)。
    let before = fs::read_dir(e.view_dir().join("versions")).unwrap().count();
    for (i, text) in [V1, V2].iter().enumerate() {
        let out = e.path(&format!("s{i}.html"));
        let o = e.run(
            e.cmd(&["--no-open", "--out", out.to_str().unwrap(), "-"]),
            text,
        );
        assert!(o.status.success());
        assert!(!fs::read_to_string(&out)
            .unwrap()
            .contains("class=\"plan-diff\""));
    }
    assert_eq!(
        fs::read_dir(e.view_dir().join("versions")).unwrap().count(),
        before
    );
}

// --- 図と画像(段4) ------------------------------------------------------

#[test]
fn d2_fence_is_drawn_as_an_image_with_its_source() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(
        &e,
        "# 図のプラン\n\n## 一\n\n```d2\na -> b\n\nb -> c\n```\n\n## 二\n\n後ろの文。\n",
    );
    assert!(html.contains("<figure class=\"plan-figure\">"), "{html}");
    assert!(
        html.contains("<img src=\"data:image/svg+xml;base64,"),
        "図は画像として読み込む"
    );
    // ソースは、図の下の details に、全文が残る。
    assert!(html.contains("<summary>d2 のソース</summary>"));
    assert!(
        html.contains("a -&gt; b\n\nb -&gt; c") || html.contains("a -&gt; b&#10;&#10;b -&gt; c")
    );
    // 図のフェンスは、コードブロックとして残らない。見出しの数(原文の `## `)も変わらない。
    assert!(!html.contains("class=\"sourceCode d2\""), "{html}");
    assert_eq!(html.matches("<h2 ").count(), 2);
    assert!(
        html.contains("<p>後ろの文。</p>"),
        "図のあとの本文が、HTML のブロックに飲み込まれない"
    );
    // 図の中のスクリプトを文書にインラインで入れない。
    assert!(!html.contains("<svg xmlns"), "SVG をインラインで入れない");
}

#[test]
fn failed_d2_shows_the_reason_and_keeps_the_code() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let src = e.path("p.md");
    fs::write(&src, "# 失敗\n\n```d2\na ->\n```\n").unwrap();
    let out_html = e.path("out.html");
    let mut c = e.cmd(&[
        "--no-open",
        "--out",
        out_html.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    c.env("FAKE_D2_FAIL", "1");
    let o = e.run(c, "");
    assert!(o.status.success(), "{o:?}");
    let html = fs::read_to_string(&out_html).unwrap();
    assert!(
        html.contains(
            "<p class=\"plan-figure-error\" role=\"note\">図を描けませんでした: -:1:1: boom</p>"
        ),
        "{html}"
    );
    assert!(html.contains("a -&gt;"), "元のコードが残る");
    assert!(!html.contains("<figure class=\"plan-figure\">"));
}

#[test]
fn missing_d2_does_not_break_the_page() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let src = e.path("p.md");
    fs::write(&src, "# d2 なし\n\n```d2\na -> b\n```\n\n## 二\n\n本文\n").unwrap();
    let out_html = e.path("out.html");
    let mut c = e.cmd(&[
        "--no-open",
        "--out",
        out_html.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    c.env("PLAN_VIEW_D2", "/nonexistent/d2");
    let o = e.run(c, "");
    assert!(o.status.success(), "{o:?}");
    let html = fs::read_to_string(&out_html).unwrap();
    assert!(
        html.contains("図を描けませんでした: d2 が見つかりません(/nonexistent/d2)"),
        "{html}"
    );
    assert!(
        html.contains("<h2 id=\"二\">二</h2>"),
        "ページの残りは描かれる"
    );
}

#[test]
fn stage_chain_is_drawn_in_the_summary() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, STRUCTURED_PLAN);
    let chain = html.find("class=\"plan-chain\"").expect("段の連鎖");
    let grid = html.find("class=\"pv-summary\"").unwrap();
    let turn = html.find("class=\"pv-turn\"").unwrap();
    assert!(grid < chain && chain < turn, "要約の枠の次、本人の番の前");
    assert!(html.contains("alt=\"段の連鎖: 段1 → 段2\""));
    // 段が 1 つしかないプランには、連鎖図を出さない。
    let one = render_cli(&e, "# 一段\n\n## 段\n\n- 段1: 土台\n");
    assert!(!one.contains("class=\"plan-chain\""));
}

#[test]
fn html_mock_is_a_sandboxed_iframe_and_plain_html_is_code() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(
        &e,
        "# モック\n\n```html mock\n<button class=\"btn btn-main\">押す</button>\n```\n\n```html\n<b>コードのまま</b>\n```\n",
    );
    assert!(
        html.contains("<iframe sandbox title=\"画面のモック\" srcdoc=\""),
        "{html}"
    );
    assert!(html.contains("default-src 'none'"), "外への通信を止める");
    // モックの CSS(`.btn-main`)が、モックの中に入っている。
    assert!(html.matches(".btn-main").count() >= 2);
    // `html` だけのフェンスは、コードとして描かれる。
    // (pandoc は、HTML のコードを構文ごとに `<span>` で割るので、文字列の全体では探さない。)
    assert!(html.contains("sourceCode html"), "{html}");
    assert!(html.contains("コードのまま"), "{html}");
    assert_eq!(
        html.matches("<iframe").count(),
        1,
        "iframe は mock の 1 つだけ"
    );
}

#[test]
fn samples_get_review_cards_and_a_plain_mock_has_no_shared_css() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(
        &e,
        "# 見本\n\n## 見本\n\n### S1: 状態の表示位置\n\n#### S1-A: ヘッダに常時表示\n\n```html mock\n<button class=\"btn btn-main\">押す</button>\n```\n\n#### S1-B: 項目の横に出す\n\n```html mock\n<span>b</span>\n```\n\n### S2: 印刷物の配色\n\n```html mock plain\n<p>紙</p>\n```\n",
    );
    // 見本ごとの裁定のカード(初めは、どれも選ばれていない)。
    for id in ["S1", "S2"] {
        assert!(
            html.contains(&format!(
                "class=\"plan-sample-review\" data-sample=\"{id}\""
            )),
            "{id}: {html}"
        );
    }
    assert!(html.contains("name=\"sample-pick-S1\""), "候補の選択");
    assert!(
        !html.contains("name=\"sample-pick-S2\""),
        "候補のない見本は選ばない"
    );
    // (承認のモードの既定の `checked` は、同じページの別の場所にある。見本の一覧の中だけを見る。)
    let list = &html[html.find("class=\"plan-samples\"").unwrap()..];
    let list = &list[..list.find("</details>").unwrap()];
    assert!(!list.contains("checked"), "初めは、どれも選ばない: {list}");
    // 本文の埋め込みは、これまでどおり描かれる(画面のモック 2 つと、モックの CSS を当てないモック 1 つ)。
    assert_eq!(html.matches("<iframe").count(), 3, "{html}");
    assert!(html.contains("title=\"見た目のモック\""), "{html}");
    // 承認の枠に、「まだ決まっていない見本」の注意の置き場がある(中身はページ内の JS が出す)。
    assert!(html.contains("class=\"pv-decision-samples\""), "{html}");
    // 見本のないプランには、カードも、一覧も出ない。
    let none = render_cli(&e, "# 見本なし\n\n## 設計\n\n本文\n");
    // (CSS と JS の中には、クラス名が出る。要素の属性の形で見る。)
    assert!(!none.contains("class=\"plan-sample-review\""), "{none}");
    assert!(!none.contains("class=\"plan-samples\""), "{none}");
}

#[test]
fn local_images_are_embedded_only_from_allowed_places() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    fs::write(e.path("pic.png"), b"PNG").unwrap();
    // 「許した場所の外」は、`/tmp/claude-<uid>`(許した場所の 1 つ)の下にならない置き場にする。
    // `tempdir()` は、TMPDIR が `/tmp/claude-<uid>` の環境(エージェントの sandbox)では、許した場所の中になる。
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let secret = outside.path().join("secret.png");
    fs::write(&secret, b"SECRET").unwrap();
    let html = render_cli(
        &e,
        &format!(
            "# 画像\n\n![図](pic.png)\n\n![外]({})\n\n![URL](https://example.com/x.png)\n",
            secret.display()
        ),
    );
    assert!(
        html.contains("<img src=\"data:image/png;base64,UE5H\" alt=\"図\""),
        "{html}"
    );
    assert!(
        !html.contains("U0VDUkVU"),
        "許した場所の外の画像(SECRET の base64)は埋め込まない"
    );
    assert!(
        html.contains("src=\"https://example.com/x.png\""),
        "URL はそのまま"
    );
}

// --- 承認の待受け(段6)を、hook が起動する ------------------------------------

/// ブラウザの起動の記録から、`--app=http://…` の URL を取る。
fn served_urls(log: &str) -> Vec<String> {
    log.lines()
        .filter_map(|l| l.split_whitespace().find_map(|w| w.strip_prefix("--app=")))
        .filter(|u| u.starts_with("http://127.0.0.1:"))
        .map(str::to_string)
        .collect()
}

/// URL から (port, token)。
fn port_token(url: &str) -> (u16, String) {
    let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
    let (port, tail) = rest.split_once('/').unwrap();
    (
        port.parse().unwrap(),
        tail.trim_end_matches('/').to_string(),
    )
}

/// 起動した待受けを、片づける(`supersede`)。
fn stop_server(url: &str) {
    let (port, token) = port_token(url);
    let _ = plan_view::serve::http(
        port,
        "POST",
        &format!("/{token}/supersede"),
        &[],
        None,
        Duration::from_secs(1),
    );
}

#[test]
fn hook_serves_the_page_and_opens_its_url_and_a_newer_version_supersedes_it() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let run = |plan: &str| {
        let mut c = e.cmd(&[]);
        c.env("PLAN_VIEW_SERVE", "1")
            .env("PLAN_VIEW_FINAL_GRACE_MS", "300");
        let out = e.run(c, &e.hook_input("sess-serve", Some(plan), None));
        assert!(out.status.success());
        assert_eq!(out.stdout, b"", "hook は何も出さない");
    };
    run(V1);
    let log = e.wait_log(&e.browser_log(), 1);
    let urls = served_urls(&log);
    assert_eq!(urls.len(), 1, "待受けの URL で窓が開く: {log}");
    let (port, token) = port_token(&urls[0]);
    // 配られたページは、承認の枠と、プランの本文を持つ。
    let (c, body) = plan_view::serve::http(
        port,
        "GET",
        &format!("/{token}/"),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 200);
    assert!(body.contains("class=\"pv-decision\""), "承認の枠");
    assert!(body.contains("data-act=\"approve\"") && body.contains("data-act=\"reject\""));
    assert!(body.contains("古い行"));
    // 状態ファイルは、0600 で、`serve/<session>.json` にある。
    let state = e.view_dir().join("serve/sess-serve.json");
    assert_eq!(mode(&state), 0o600);
    let (_, st) = plan_view::serve::http(
        port,
        "GET",
        &format!("/{token}/state"),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert!(st.contains("\"checking\""), "{st}");

    // 窓が開いている(ページが `/state` を読んだ。上で読んだ)ときに、同じセッションで出し直すと、**窓は増えない**:
    // 同じ待受けが新しい版を受け、ページが差し替わって、版が 2 になる。
    next_second();
    run(V2);
    std::thread::sleep(Duration::from_millis(500));
    let log = e.wait_log(&e.browser_log(), 1);
    assert_eq!(
        served_urls(&log).len(),
        1,
        "窓が開いているので、新しい窓は開かない: {log}"
    );
    let (_, st) = plan_view::serve::http(
        port,
        "GET",
        &format!("/{token}/state"),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert!(
        st.contains("\"version\":2") && st.contains("\"checking\""),
        "{st}"
    );
    let (_, page2) = plan_view::serve::http(
        port,
        "GET",
        &format!("/{token}/"),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert!(
        page2.contains("新しい行")
            && page2.contains("<meta name=\"plan-view-version\" content=\"2\">"),
        "同じ URL で、新しい版のプランが、新しい版つきで出る"
    );

    // 窓が閉じた(`bye`)あとに出し直すと、同じ URL で、窓がもう一度開く(待受けは、そのまま)。
    let (c, _) = plan_view::serve::http(
        port,
        "POST",
        &format!("/{token}/bye"),
        &[],
        None,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(c, 200);
    next_second();
    run(V3);
    let log = e.wait_log(&e.browser_log(), 2);
    let urls = served_urls(&log);
    assert_eq!(urls.len(), 2, "{log}");
    assert_eq!(urls[0], urls[1], "同じ待受け・同じ URL");
    stop_server(&urls[1]);
}

#[test]
fn hook_falls_back_to_the_file_when_the_server_cannot_start() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    // `serve` ディレクトリを、ファイルで塞ぐ(待受けの状態ファイルを置けない)。
    fs::create_dir_all(e.view_dir()).unwrap();
    fs::write(e.view_dir().join("serve"), "x").unwrap();
    let mut c = e.cmd(&[]);
    c.env("PLAN_VIEW_SERVE", "1");
    let out = e.run(c, &e.hook_input("sess-fallback", Some(V1), None));
    assert!(out.status.success());
    let log = e.wait_log(&e.browser_log(), 1);
    assert!(
        served_urls(&log).is_empty(),
        "待受けなしで、file:// に戻る: {log}"
    );
    assert!(log.contains("--app=file://"), "{log}");
}

#[test]
fn plain_plan_has_no_summary() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# ただのメモ\n\n本文だけ。\n");
    for needle in [
        "class=\"pv-summary\"",
        "class=\"pv-turn\"",
        "class=\"pv-card\"",
        "class=\"plan-matrix\"",
    ] {
        assert!(!html.contains(needle), "{needle}");
    }
}

#[test]
fn shared_behavior_is_embedded_before_the_page_script() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n");
    let shared = html
        .find("window.pageBehavior")
        .or_else(|| html.find("root.pageBehavior"))
        .expect("behavior.js");
    let own = html.find("function addToc").expect("plan-view.js");
    assert!(shared < own, "共通の振る舞いを先に定義する");
    assert!(html.contains("keyguard"));
}

#[test]
fn print_rules_are_declared() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n");
    for needle in [
        "@media print",
        "@page",
        "html[data-print=\"checklist\"]",
        "prefers-color-scheme: light), print",
    ] {
        assert!(html.contains(needle), "{needle}");
    }
    // 段ごとの改ページは、2026-12-02 に畳んだ(規則が h2 にしか掛からず、段の見出しの大半が h3 で、効いていなかった)。
    // 規則(`h2.plan-stage`)・JS の付与・前方一致の属性セレクタ(`段の構成` のような段でない見出しに当たる)のどれも戻さない。
    for needle in ["h2.plan-stage", "classList.add(\"plan-stage\")", "h2[id^="] {
        assert!(!html.contains(needle), "{needle} は畳んだ");
    }
}

/// 承認後のモードのラジオ。実測した 3 つのモードだけが並び、初めの選択は最も許可の少ない「確認しながら進める」(`default`)。
/// 「Plan に入る前のモード」(値が空 = `setMode` を返さない)は、開始のモード次第で結果が変わるので、出さない(ADR-1794 Amendment 3)。
/// 値は `serve::MODES` と同じ集合(ページの JS が閉語彙の外を送れないようにする)。
#[test]
fn approval_radios_offer_the_measured_modes_and_start_on_default() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n");
    assert!(
        html.contains("name=\"approval-mode\" value=\"default\" checked"),
        "初めの選択は、確認しながら進める(default)"
    );
    for mode in plan_view::serve::MODES {
        assert!(
            html.contains(&format!("name=\"approval-mode\" value=\"{mode}\"")),
            "{mode}"
        );
    }
    // 閉語彙の外(`plan`・`bypassPermissions` など)と、モードなし(値が空)のラジオは、出さない。4 つ目は「コンテキストをクリアして
    // 進める」で、モードではない(端末のダイアログを押す。hook がその選択肢を見つけたときだけ、JS が `hidden` を外す)。
    assert_eq!(html.matches("name=\"approval-mode\"").count(), 4);
    assert!(html.contains(
        "<label class=\"plan-approval-clear\" hidden><input type=\"radio\" name=\"approval-mode\" value=\"clear-context\">"
    ));
    assert!(!html.contains("value=\"\" checked") && !html.contains("Plan に入る前のモード"));
}

/// 承認・差し戻しの操作(モードの選択とボタン)は、承認できるときだけ JS が出す。初めは隠れていて、無効にしたボタンを並べない。
#[test]
fn approval_actions_start_hidden_and_buttons_are_not_pre_disabled() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n");
    assert!(
        html.contains("<div class=\"pv-actions\" hidden>"),
        "操作は、承認できるまで隠れている"
    );
    // ボタンの開きタグそのもの(ページ内の JS にも `data-act="approve"` の文字があるので、タグの形で探す)。
    assert!(
        html.contains(
            "<button type=\"button\" class=\"btn btn-main\" data-act=\"approve\">承認する</button>"
        ),
        "承認のボタンに、disabled を付けない(隠すことで押せなくする)"
    );
    assert!(
        html.contains("<button type=\"button\" class=\"btn btn-sub\" data-act=\"reject\" title="),
        "差し戻しのボタンに、disabled を付けない"
    );
}

/// 承認の帯は、操作の帯(`.pv-tools`)の外、本文の後ろに置く。操作の帯はガラスのぼかし(`backdrop-filter`)を持ち、その中に
/// 入れ子にした `position: fixed` の帯は、画面ではなく操作の帯を基準に置かれて、操作のボタンを覆った(2026-12-31 に
/// Chrome 152 で実測。docs/agents/plan-view.md の「ブラウザでの承認」)。
#[test]
fn approval_actions_sit_after_the_body_not_inside_the_toolbar() {
    assert!(
        !plan_view::toolbar_html(true).contains("pv-actions"),
        "操作の帯の中に、承認の帯を入れ子にしない"
    );
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n\nBODY-LAST-LINE\n");
    let tools = html.find("<div class=\"pv-tools\"").expect("操作の帯");
    let last = html.find("BODY-LAST-LINE").expect("本文");
    let actions = html
        .find("<div class=\"pv-actions\" hidden>")
        .expect("承認の帯");
    assert!(
        tools < last && last < actions,
        "承認の帯は、本文の後ろ(tools={tools} last={last} actions={actions})"
    );
    assert_eq!(
        html.matches("<div class=\"pv-actions\"").count(),
        1,
        "承認の帯は 1 つ"
    );
}

/// 承認の帯は、`position: sticky` で画面の下に留める。`position: fixed` と、帯の高さに合わせる余白の同期
/// (`data-pv-actions` と、それを見る `padding-bottom`)は戻さない: fixed は祖先に位置の基準を取られ、固定値の余白は、
/// 帯の実際の高さ(幅 600px・4 択で 260px)に足りず、本文の末尾が隠れた(同じ実測)。
#[test]
fn approval_actions_stay_at_the_bottom_with_sticky_not_fixed() {
    let css = fs::read_to_string(repo_css()).unwrap();
    let start = css.find("\n.pv-actions {").expect(".pv-actions の規則");
    let end = start + css[start..].find('}').expect("規則が閉じている");
    let rule = &css[start..end];
    assert!(rule.contains("position: sticky"), "{rule}");
    assert!(rule.contains("bottom: 0"), "{rule}");
    assert!(!rule.contains("position: fixed"), "{rule}");
    let js = include_str!("../assets/plan-view.js");
    for (name, text) in [("CSS", css.as_str()), ("JS", js)] {
        assert!(
            !text.contains("data-pv-actions"),
            "{name} に、余白の同期を戻さない"
        );
    }
}

/// `@media print { … }` の中の規則を、(セレクタ, 宣言)の組にする(コメントを落とし、空白をそろえる。pandoc は、埋め込んだ
/// CSS を字下げするので、文字列のまま比べると壊れる)。印刷の節は複数ある(色の固定・紙の土台・
/// プランの本文の要素)。どちらも、中に入れ子の規則はない(`@page` は、その前にある)ので、各節を、対応する `}` まで読む。
fn print_rules(html: &str) -> Vec<(String, String)> {
    const OPEN: &str = "@media print {";
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut rules = Vec::new();
    let mut from = 0;
    let mut sections = 0;
    while let Some(i) = html[from..].find(OPEN) {
        let start = from + i + OPEN.len();
        let end = start + html[start..].find("</style>").expect("style の終わり");
        let mut css = html[start..end].to_string();
        while let Some(a) = css.find("/*") {
            let b = a + css[a..].find("*/").expect("コメントが閉じている") + 2;
            css.replace_range(a..b, "");
        }
        let mut rest = css.as_str();
        while let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) {
            if close < open {
                break; // 印刷の節の終わり。
            }
            let close = open + rest[open..].find('}').expect("規則が閉じている");
            rules.push((squash(&rest[..open]), squash(&rest[open + 1..close])));
            rest = &rest[close + 1..];
        }
        sections += 1;
        from = start;
    }
    assert!(
        sections >= 2,
        "印刷の節が 2 つ(共有と plan-view)ある: {sections}"
    );
    rules
}

/// 印刷の規則(2026-11-30 に、実 Chrome の PDF で崩れを確かめた 4 点と、2026-12-02 に確かめた 4 点)。紙の体裁そのものは、
/// この試験では守れない(実 Chrome の PDF を読む手順が `docs/agents/plan-view.md` の「検証」にある)。
/// ここで守るのは、規則と、JS の仕掛けが消えないこと。
#[test]
fn print_layout_rules_for_the_summary_blocks_stay_declared() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let html = render_cli(&e, "# t\n");
    let rules = print_rules(&html);
    let body_of = |selector: &str| {
        rules
            .iter()
            .filter(|(s, _)| s == selector)
            .map(|(_, b)| b.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let in_list = |class: &str, wants: &str| {
        rules
            .iter()
            .any(|(s, b)| s.split(", ").any(|t| t == class) && b.contains(wants))
    };
    // 紙に出さない: 設計判断のカード(全文は後ろの節にある)と、段の連鎖図(8 段を紙の幅に縮めると読めない)。
    for class in [".plan-decisions", ".plan-chain"] {
        assert!(in_list(class, "display: none;"), "{class} は紙に出さない");
    }
    // 項目のない「本人の番」の枠も、紙に出さない(要約の枠の「本人の番: なし」が同じことを言う)。
    assert!(in_list(".pv-turn-empty", "display: none;"));
    // 紙の幅いっぱいで刷る。右の書き込みの余白(135mm に絞る)は、やめた。段落と箇条書きの幅の上限も外す。
    assert!(body_of("body").contains("max-width: none;"), "{rules:?}");
    assert!(body_of("p, li").contains("max-width: none;"), "{rules:?}");
    assert!(
        !rules.iter().any(|(_, b)| b.contains("135mm")),
        "本文を 135mm に絞らない"
    );
    // 表は、行の単位で割る(表ごと次のページへ送ると、直前のページがほぼ白紙になる)。
    assert!(body_of("table").contains("break-inside: auto;"));
    assert!(body_of("tr").contains("break-inside: avoid;"));
    assert!(
        !in_list("table", "break-inside: avoid;"),
        "表全体に break-inside: avoid を掛けない"
    );
    // 要求と段の対応の表は、小さい字・狭い列で刷る。
    assert!(body_of(".plan-matrix table").contains("font-size: 8pt;"));
    assert!(body_of(".plan-matrix th[scope=\"row\"]").contains("min-width: 0;"));
    for needle in [
        // 枠線と開閉の記号を外す(`[open]` の記号の規則は、詳細度が高いので別に打ち消す)。
        ":is(.plan-matrix, .plan-diff)[open] > summary::before",
        "content: none;",
        // 閉じた `details` を、刷る前に開いて、刷ったあとに戻す。
        "addEventListener(\"beforeprint\"",
        "addEventListener(\"afterprint\"",
    ] {
        assert!(html.contains(needle), "{needle}");
    }
}

#[test]
fn cli_missing_file_fails() {
    let e = Env::new();
    let out = e.run(e.cmd(&["--no-open", "/definitely/not/a/file.md"]), "");
    if have_pandoc() {
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "plan-view: ファイルがありません: /definitely/not/a/file.md\n"
        );
    } else {
        assert!(!out.status.success());
    }
}

#[test]
fn cli_unknown_flag_fails() {
    let e = Env::new();
    let out = e.run(e.cmd(&["--unknown-flag"]), "");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: 未知のフラグ: --unknown-flag\n"
    );
}

#[test]
fn cli_argument_errors() {
    let e = Env::new();
    for (args, msg) in [
        (&["--title"][..], "plan-view: --title に値がありません\n"),
        (&["--out"][..], "plan-view: --out に値がありません\n"),
        (
            &["a.md", "b.md"][..],
            "plan-view: ファイルは 1 つだけ指定してください\n",
        ),
        (
            &["a.md", "-"][..],
            "plan-view: ファイルは 1 つだけ指定してください\n",
        ),
    ] {
        let out = e.run(e.cmd(args), "");
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), msg, "{args:?}");
    }
    let mut c = e.cmd(&["--no-open", "x.md"]);
    c.env("PLAN_VIEW_PANDOC", "definitely-not-a-real-binary");
    let out = e.run(c, "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: pandoc が見つかりません (PLAN_VIEW_PANDOC=definitely-not-a-real-binary)\n"
    );
}

#[test]
fn cli_open_preconditions() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    let t1 = e.path("t1.md");
    fs::write(&t1, "# t\n").unwrap();
    let mut c = e.cmd(&[t1.to_str().unwrap()]);
    c.env("PLAN_VIEW_BROWSER", "definitely-not-a-real-browser");
    let out = e.run(c, "");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: ブラウザが見つかりません (PLAN_VIEW_BROWSER=definitely-not-a-real-browser)\n"
    );
    let mut c = e.cmd(&[t1.to_str().unwrap()]);
    c.env_remove("DISPLAY");
    let out = e.run(c, "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: DISPLAY / WAYLAND_DISPLAY がありません(--no-open なら HTML だけ作れます)\n"
    );
    let mut c = e.cmd(&[t1.to_str().unwrap()]);
    c.env("PLAN_VIEW_UNAME_OVERRIDE", "Darwin")
        .env("PLAN_VIEW_DARWIN_CHROME_APP", "/nonexistent/Chrome.app");
    let out = e.run(c, "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: Google Chrome.app が見つかりません (/nonexistent/Chrome.app)\n"
    );
    let out = e.run(e.cmd(&["--no-open"]), "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "plan-view: ~/.claude/plans/ にプランがありません\n"
    );
}

#[test]
fn cli_help() {
    let e = Env::new();
    let out = e.run(e.cmd(&["--help"]), "");
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.starts_with("使い方: plan-view [FILE|-] [--title T] [--no-open] [--out PATH]\n\n"));
    assert!(s.ends_with("無効化:   SKIP_PLAN_VIEW=1 または ~/.claude/plan-views/skip\n"));
    assert!(
        s.contains("--print-check") && s.contains("PLAN_VIEW_PDFINFO"),
        "印刷の確認の入口が使い方に載る"
    );
    assert_eq!(s.lines().count(), 18);
    let out2 = e.run(e.cmd(&["-h"]), "");
    assert_eq!(out.stdout, out2.stdout);
}

// --- ログ衛生 -----------------------------------------------------------

#[test]
fn prune_old_keeps_skip() {
    if !have_pandoc() {
        return;
    }
    let e = Env::new();
    fs::create_dir_all(e.view_dir()).unwrap();
    let old = e.view_dir().join("20250101-000000-deadbeef.html");
    let skip = e.view_dir().join("skip");
    let past = std::time::SystemTime::now() - Duration::from_secs(40 * 86400);
    for p in [&old, &skip] {
        fs::write(p, "").unwrap();
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(past)
            .unwrap();
    }
    let t1 = e.path("t1.md");
    fs::write(&t1, "# t\n").unwrap();
    let out_html = e.path("o.html");
    let out = e.run(
        e.cmd(&[
            "--no-open",
            "--out",
            out_html.to_str().unwrap(),
            t1.to_str().unwrap(),
        ]),
        "",
    );
    assert!(out.status.success());
    assert!(!old.exists(), "保持期限より古い生成物が掃除される");
    assert!(skip.exists(), "skip フラグは掃除されない");
}

/// `--print-check` の偽の道具一式。偽ブラウザは、`--print-to-pdf=` と `--screenshot=` の先にファイルを書き、引数を記録する。
/// 偽の `pdfinfo` は `FAKE_PAGE_SIZE`(既定は A4)を返し、偽の `pdftoppm` は 2 ページ分の PNG を書く。
fn print_check_tools(e: &Env) {
    write_exec(
        &e.fake_browser(),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$FAKE_BROWSER_LOG\"\nfor a in \"$@\"; do case \"$a\" in --print-to-pdf=*) printf '%%PDF-fake' > \"${a#--print-to-pdf=}\";; --screenshot=*) printf 'PNG' > \"${a#--screenshot=}\";; esac; done\nexit 0\n",
    );
    write_exec(
        &e.path("fake-pdfinfo"),
        "#!/bin/sh\nprintf 'Pages:          2\\nPage size:      %s pts\\n' \"${FAKE_PAGE_SIZE:-594.96 x 841.92}\"\n",
    );
    write_exec(
        &e.path("fake-pdftoppm"),
        "#!/bin/sh\nfor n in 01 02; do printf 'PNG' > \"${5}-$n.png\"; done\n",
    );
}

fn print_check_cmd(e: &Env, extra: &[&str]) -> Command {
    let plan = e.path("plan.md");
    fs::write(&plan, "# 印刷の確認\n\n本文\n").unwrap();
    let css = repo_css();
    let out_dir = e.path("pc");
    let mut args = vec![
        "--print-check",
        plan.to_str().unwrap(),
        "--css",
        css.to_str().unwrap(),
        "--out-dir",
        out_dir.to_str().unwrap(),
    ];
    args.extend_from_slice(extra);
    let mut c = e.cmd(&args);
    c.env("PLAN_VIEW_PDFINFO", e.path("fake-pdfinfo"))
        .env("PLAN_VIEW_PDFTOPPM", e.path("fake-pdftoppm"));
    c
}

#[test]
fn print_check_prints_through_chrome_and_reads_the_pdf() {
    if !have_pandoc() {
        eprintln!("skip: pandoc がない");
        return;
    }
    let e = Env::new();
    print_check_tools(&e);
    let css = repo_css();
    let out = e.run(
        print_check_cmd(&e, &["--before-css", css.to_str().unwrap()]),
        "",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "A4 なら成功: {stdout} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("before: 2 ページ") && stdout.contains("after: 2 ページ"),
        "旧・新の 2 通りを刷る: {stdout}"
    );
    assert!(stdout.contains("(A4)"), "用紙を読む: {stdout}");
    assert!(
        stdout.contains("sheet.png"),
        "一覧画像の場所を出す: {stdout}"
    );
    for f in [
        "before.pdf",
        "after.pdf",
        "sheet.png",
        "sheet.html",
        "after-page-01.png",
        "before-page-02.png",
    ] {
        assert!(e.path("pc").join(f).is_file(), "{f} ができる");
    }
    let sheet = fs::read_to_string(e.path("pc/sheet.html")).unwrap();
    assert_eq!(
        sheet.matches("class=\"col\"").count(),
        2,
        "一覧は、旧・新の 2 列"
    );
    let log = fs::read_to_string(e.browser_log()).unwrap();
    assert!(
        log.contains("--no-pdf-header-footer") && log.contains("--print-to-pdf="),
        "PDF は見出し・脚注なしで刷る: {log}"
    );
    assert!(
        log.contains("--window-size="),
        "一覧画像は、大きさを決めて撮る: {log}"
    );
}

#[test]
fn print_check_with_one_css_makes_a_single_column() {
    if !have_pandoc() {
        eprintln!("skip: pandoc がない");
        return;
    }
    let e = Env::new();
    print_check_tools(&e);
    let out = e.run(print_check_cmd(&e, &[]), "");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(
        stdout.contains("print: 2 ページ") && !stdout.contains("before:"),
        "{stdout}"
    );
    assert_eq!(
        fs::read_to_string(e.path("pc/sheet.html"))
            .unwrap()
            .matches("class=\"col\"")
            .count(),
        1
    );
}

#[test]
fn print_check_fails_when_the_paper_is_not_a4() {
    if !have_pandoc() {
        eprintln!("skip: pandoc がない");
        return;
    }
    let e = Env::new();
    print_check_tools(&e);
    // Playwright の `page.pdf` で出た大きさ(2026-11-30 の実測)。A4 でなければ、崩れの有無を判断する前に、失敗にする。
    let mut c = print_check_cmd(&e, &[]);
    c.env("FAKE_PAGE_SIZE", "241 x 312");
    let out = e.run(c, "");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("A4 でない"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn print_check_reports_which_step_failed() {
    if !have_pandoc() {
        eprintln!("skip: pandoc がない");
        return;
    }
    let e = Env::new();
    // 偽ブラウザが何も書かない(sandbox の中で Chrome が落ちた形)。
    let out = e.run(print_check_cmd(&e, &[]), "");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr.contains("Chrome が PDF を作りませんでした") && stderr.contains("sandbox"),
        "{stderr}"
    );
}

#[test]
fn print_check_flags_are_rejected_without_print_check() {
    let e = Env::new();
    let plan = e.path("plan.md");
    fs::write(&plan, "# t\n").unwrap();
    let out = e.run(e.cmd(&["--css", "x.css", plan.to_str().unwrap()]), "");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--print-check のときだけ"));
    let out = e.run(
        e.cmd(&[
            "--print-check",
            "--before-css",
            "a.css",
            plan.to_str().unwrap(),
        ]),
        "",
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--css が要ります"));
}
