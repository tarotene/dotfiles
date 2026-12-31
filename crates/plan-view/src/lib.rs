// unsafe は `serve::detach` の 1 か所だけが許可を持つ(#1929)。
#![deny(unsafe_code)]
//! plan-view — プランを Markdown レンダリング済みの HTML にして Chrome の専用ウィンドウへ
//! 飛ばす(旧 `config/claude/hooks/plan-view.sh`、ADR-0024 Stage 4b、#412)。
//!
//! 設計と根拠: docs/agents/plan-view.md
//!
//! **構造の再解釈はしない。** 入力の Markdown を 1:1 で HTML(pandoc)に写すだけ。
//! LLM は呼ばない。本文に足すのは、メタ行・操作(印刷・コピー)・印刷用の検証のチェックリスト・
//! ページ内の JS が読む原文(いずれも raw HTML で、本文の行は書き換えない)と、モックの CSS と共通の振る舞いの JS(`include_str!`)。
//!
//! - hook モード(引数なし): PreToolUse (matcher: ExitPlanMode) から stdin JSON で
//!   呼ばれる。**stdout に何も出さず、常に exit 0**(stdout の JSON は
//!   permissionDecision として解釈されるため。表示するだけの道具)。
//! - CLI モード: `plan-view [FILE|-] [--title T] [--no-open] [--out PATH]`
//!
//! スキップ手段: `touch ~/.claude/plan-views/skip` または `SKIP_PLAN_VIEW=1`
//!
//! 既知の罠(bash 版から引き継ぐ):
//! - ブラウザを同期起動すると承認ダイアログが出ない。必ず切り離して(待たずに)
//!   起動する。
//! - pandoc の組み込み CSS と skylighting の色は自前 CSS より前に出る。上書きは
//!   `--include-in-header` に依存している(plan-view.css の先頭コメント参照)。
//! - `--metadata pagetitle=` は `<title>` だけを設定する(`title=` にすると
//!   title-block が描かれ h1 と二重になる)。

pub mod decide;
pub mod diff;
pub mod figures;
pub mod print_check;
pub mod serve;
pub mod summary;
pub mod versions;

use agent_session::outline::{h2_sections, top_level_items};
use print_check::Variant;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// 画面のモック(プランの中の ```` ```html mock ````)の iframe に当てる CSS。plan-view と同じ色・ボタン・状態の表示を持つ。
/// 正本の Tailwind の設定から生成したもの(`config/claude/assets/plan-view-mock.input.css`。`docs/agents/aero-css.md`)。
/// Nix のビルドでも読めるよう、`flake.nix` の `src` の絞り込みに例外を置いている。
const MOCK_CSS: &str = include_str!("../assets/mock.css");
/// 共通基準の振る舞い(`vendor/design/web/behavior.js`。ショートカットのキーは `pageBehavior.keyguard` を使う)。
const BEHAVIOR_JS: &str = include_str!("../../../vendor/design/web/behavior.js");
/// ページ内の振る舞い(印刷・コピー・目次・キー)。外部の URL を持たない。
const PAGE_JS: &str = include_str!("../assets/plan-view.js");

/// 環境変数由来の設定(bash 版の冒頭のグローバル)。
#[derive(Debug, Clone)]
pub struct Config {
    pub view_dir: PathBuf,
    pub pandoc: String,
    pub highlight: String,
    pub retention_days: String,
    pub css_override: String,
    /// 図を描く `d2`(名前か絶対パス)。なければ、図のフェンスは描かずに、理由を 1 行出す。
    pub d2: String,
    /// hook で、承認の待受け(`serve`)を起動して、その URL を開く。`PLAN_VIEW_SERVE=0` で止める(窓は `file://` で開く)。
    pub serve: bool,
    /// 専用ウィンドウの開き方(ブラウザ・ウィンドウの大きさ・darwin の .app・OS の上書き)。show-image と共有する。
    pub window: app_window::AppWindow,
    /// bash の `SCRIPT_DIR`(`argv[0]` のディレクトリ。シンボリックリンクは解決しない)。
    pub script_dir: PathBuf,
    pub home: PathBuf,
}

/// `${NAME:-default}`(空文字も未設定扱い)。
fn env_or(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

impl Config {
    pub fn from_env(argv0: Option<OsString>) -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let view_dir = match std::env::var_os("PLAN_VIEW_DIR") {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => home.join(".claude/plan-views"),
        };
        Config {
            view_dir,
            pandoc: env_or("PLAN_VIEW_PANDOC", "pandoc"),
            highlight: env_or("PLAN_VIEW_HIGHLIGHT", "breezeDark"),
            retention_days: env_or("PLAN_VIEW_RETENTION_DAYS", "30"),
            css_override: std::env::var("PLAN_VIEW_CSS").unwrap_or_default(),
            d2: env_or("PLAN_VIEW_D2", "d2"),
            serve: env_or("PLAN_VIEW_SERVE", "1") != "0",
            window: app_window::AppWindow {
                browser: env_or("PLAN_VIEW_BROWSER", "google-chrome"),
                window_size: env_or("PLAN_VIEW_WINDOW_SIZE", "1000,900"),
                darwin_chrome_app: env_or(
                    "PLAN_VIEW_DARWIN_CHROME_APP",
                    "/Applications/Google Chrome.app",
                ),
                uname_override: std::env::var("PLAN_VIEW_UNAME_OVERRIDE").unwrap_or_default(),
            },
            script_dir: script_dir(argv0),
            home,
        }
    }

    pub fn is_darwin(&self) -> bool {
        self.window.is_darwin()
    }

    /// darwin のネイティブ GUI セッションは DISPLAY の概念を持たないので常に真(#230)。
    pub fn has_display(&self) -> bool {
        self.window.has_display()
    }

    /// ADR-0005: バイナリ(darwin では .app バンドル)の**存在**でゲートする。
    pub fn browser_available(&self) -> bool {
        self.window.browser_available()
    }

    pub fn pandoc_available(&self) -> bool {
        process_control::command_exists(&self.pandoc)
    }

    /// CSS の探索。配備後は `~/.claude/hooks/` に本体と .css が並ぶので
    /// SCRIPT_DIR 相対で足りる。`~/.local/bin/plan-view` からの起動は、
    /// 最後の候補 `$HOME/.claude/hooks/plan-view.css` で解決する。リポジトリ上の
    /// `config/claude/assets/` は、バイナリの隣ではないので探さない(ADR-0007)。
    pub fn find_css(&self) -> Option<PathBuf> {
        let candidates = [
            PathBuf::from(&self.css_override),
            self.script_dir.join("plan-view.css"),
            self.home.join(".claude/hooks/plan-view.css"),
        ];
        candidates
            .into_iter()
            .find(|c| !c.as_os_str().is_empty() && fs::File::open(c).is_ok())
    }

    /// `mkdir -p` + `chmod 700`、緩い権限で残っている生成物を 600 に締める
    /// (skip は残置してよい空ファイル)。
    pub fn ensure_dirs(&self) {
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.view_dir);
        let _ = fs::set_permissions(&self.view_dir, fs::Permissions::from_mode(0o700));
        for (path, meta) in self.direct_files() {
            if meta.permissions().mode() & 0o077 != 0 {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
    }

    /// `find "$VIEW_DIR" -maxdepth 1 -type f ! -name skip`
    fn direct_files(&self) -> Vec<(PathBuf, fs::Metadata)> {
        let Ok(rd) = fs::read_dir(&self.view_dir) else {
            return Vec::new();
        };
        rd.filter_map(|e| e.ok())
            .filter(|e| e.file_name() != "skip")
            .filter_map(|e| {
                let meta = fs::symlink_metadata(e.path()).ok()?;
                meta.is_file().then(|| (e.path(), meta))
            })
            .collect()
    }

    /// 保持期限より古い生成物を掃除する(`find -mtime +N -delete`)。skip は
    /// エスケープハッチなので絶対に消さない。
    pub fn prune_old(&self) {
        // 待受けの状態ファイル(`serve/<key>.json`。段6)は、待受けが終わっても残る(次の出し直しで上書きされる)。
        // 保持の設定に関わらず、1 日を過ぎたものを消す(合言葉を含むので、長く置かない)。
        serve::prune_state(&self.view_dir, Duration::from_secs(86400));
        let days: u64 = match self.retention_days.as_str() {
            "" | "0" => return,
            s if s.bytes().all(|b| b.is_ascii_digit()) => match s.parse() {
                Ok(d) => d,
                Err(_) => return,
            },
            _ => return,
        };
        // 版の記録(`versions/<key>/`)も、同じ期限で掃除する。
        versions::Store::new(&self.view_dir).prune(days);
        let now = SystemTime::now();
        for (path, meta) in self.direct_files() {
            let Ok(mtime) = meta.modified() else { continue };
            let age = now.duration_since(mtime).unwrap_or(Duration::ZERO);
            // find の -mtime +N: 経過日数(切り捨て)が N より大きい。
            if age.as_secs() / 86400 > days {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// `pandoc` で HTML を作る。`$1=src md $2=title $3=out html`。
    pub fn render_html(&self, src: &Path, title: &str, out: &Path) -> bool {
        let mut args: Vec<OsString> = vec![
            "--from=gfm".into(),
            "--to=html5".into(),
            "--standalone".into(),
            format!("--highlight-style={}", self.highlight).into(),
            "--metadata".into(),
            format!("pagetitle={title}").into(),
        ];
        // --css= で <link> にすると単一ファイルにならない。<style> に包んで
        // --include-in-header で渡すと、pandoc の組み込み CSS と skylighting の
        // 色より後ろに入り、かつ 1 ファイルで完結する。並びは、plan-view の CSS(色・書体・枠・本文の要素を
        // 1 つに持つ生成物)→ ページ内の JS。
        let Some((hdr, mut f)) = mktemp(&self.view_dir, ".hdr.", ".html") else {
            return false;
        };
        let _ = f.write_all(b"<style>\n");
        if let Some(css) = self.find_css() {
            let _ = f.write_all(&fs::read(&css).unwrap_or_default());
        }
        let _ = f.write_all(b"\n</style>\n<script>\n");
        let _ = f.write_all(BEHAVIOR_JS.as_bytes());
        let _ = f.write_all(b"\n");
        let _ = f.write_all(PAGE_JS.as_bytes());
        let _ = f.write_all(b"\n</script>\n");
        drop(f);
        let mut a = OsString::from("--include-in-header=");
        a.push(&hdr);
        args.push(a);
        args.push("-o".into());
        args.push(out.into());
        args.push(src.into());
        let ok = Command::new(&self.pandoc)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let _ = fs::remove_file(hdr);
        ok
    }

    /// ブラウザを切り離して起動し、即座に戻る(待たない)。ここを同期にすると
    /// 承認ダイアログが出ない。darwin は `open -a`(LaunchServices に渡してすぐ戻る)。
    pub fn open_window(&self, html: &Path) {
        self.window.open_file(html);
    }

    /// hook で、プランの HTML を窓に出す。承認の待受けを使えれば、その URL を出す(承認・差し戻しのボタンが働く)。
    /// 同じセッションの待受けがあり、窓が開いていれば、窓は**開かない**(新しい版を待受けに渡し、ページが自分で更新する。
    /// 版ごとに窓が増えない)。窓がなければ、同じ URL で開く。
    /// 待受けを使えなければ(または止めてあれば)、HTML をそのまま `file://` で開く(ボタンは出ず、承認は端末で行う)。
    pub fn show(&self, html: &Path, key: &str) {
        if self.serve {
            if let Some(shown) = serve::start(&self.view_dir, html, key) {
                if shown.open_window {
                    self.window.open_url(&shown.url);
                }
                return;
            }
        }
        self.open_window(html);
    }

    /// プラン 1 本を HTML にして(必要なら)発射する。
    /// `$1=src md $2=title override(空可) $3=meta label(空可) $4=out html $5=open?`
    /// `opts.history_key` があれば、この版を記録し(`versions`)、前の版との差分を載せる(hook はセッション、CLI はファイル)。
    /// `opts.plan_dir` は、プランの中の相対パスの画像を探す場所(許した場所の 1 つ。`figures::default_roots`)。
    pub fn view_plan(
        &self,
        src: &Path,
        title: &str,
        label: &str,
        out: &Path,
        open: bool,
        opts: &ViewOpts,
    ) -> bool {
        let mut title = title.to_string();
        if title.is_empty() {
            title = extract_h1(&fs::read(src).unwrap_or_default());
        }
        if title.is_empty() {
            let base = basename(&src.to_string_lossy());
            title = base.strip_suffix(".md").unwrap_or(&base).to_string();
        }

        let stamp = process_control::date("%Y-%m-%d %H:%M");
        let mut meta = String::from("<p class=\"plan-view-meta\">");
        if !label.is_empty() {
            meta.push_str(&html_escape(label));
            meta.push_str(" · ");
        }
        meta.push_str(&stamp);
        meta.push_str("</p>");

        let Some((tmp, mut f)) = mktemp(&self.view_dir, ".plan.", ".md") else {
            return false;
        };
        let src_bytes = fs::read(src).unwrap_or_default();
        // 版の記録は、表示のための付随で、失敗しても描く(記録できなければ、差分を出さないだけ)。
        let history: Option<(Vec<versions::Version>, u32)> = opts.history_key.and_then(|key| {
            let store = versions::Store::new(&self.view_dir);
            let n = store.record(key, &String::from_utf8_lossy(&src_bytes))?;
            Some((store.earlier(key, n, versions::SHOWN), n))
        });
        let fig_env = figures::Env::new(
            &self.d2,
            figures::default_roots(opts.plan_dir),
            MOCK_CSS.to_owned(),
        );
        let extras = Extras {
            history: history.as_ref().map(|(v, n)| (v.as_slice(), *n)),
            figures: Some(&fig_env),
        };
        let _ = f.write_all(&compose_document(
            &src_bytes, &title, &meta, &stamp, &extras,
        ));
        drop(f);

        if !self.render_html(&tmp, &title, out) {
            let _ = fs::remove_file(&tmp);
            return false;
        }
        let _ = fs::remove_file(&tmp);
        let _ = fs::set_permissions(out, fs::Permissions::from_mode(0o600));
        if open {
            self.open_window(out);
        }
        true
    }
}

/// argv[0] のディレクトリ(`cd "$(dirname "$0")" && pwd` 相当、リンクは解決しない)。
/// argv[0] に `/` がなければ実行ファイルの親。
fn script_dir(argv0: Option<OsString>) -> PathBuf {
    if let Some(a) = argv0 {
        let p = PathBuf::from(&a);
        if a.to_string_lossy().contains('/') {
            let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
            let dir = if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir
            };
            if dir.is_absolute() {
                return dir;
            }
            if let Ok(cwd) = std::env::current_dir() {
                return cwd.join(dir);
            }
            return dir;
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// awk の `[[:space:]]`(C ロケールの空白 6 種)。
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

/// `/^[[:space:]]*(```|~~~)/`
fn is_fence(line: &[u8]) -> bool {
    let i = line
        .iter()
        .position(|b| !is_space(*b))
        .unwrap_or(line.len());
    let rest = &line[i..];
    rest.starts_with(b"```") || rest.starts_with(b"~~~")
}

/// `/^#[[:space:]]+/`
fn is_h1(line: &[u8]) -> bool {
    line.len() >= 2 && line[0] == b'#' && is_space(line[1])
}

/// awk のレコード分割: `\n` 区切り。末尾の改行の後ろは空レコードにしない。
fn records(text: &[u8]) -> Vec<&[u8]> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    body.split(|b| *b == b'\n').collect()
}

/// 本文の最初の h1 を返す(なければ空文字)。フェンスの内側は見ない
/// (bash ブロック内の `# コメント` を h1 と取り違えないため)。
pub fn extract_h1(text: &[u8]) -> String {
    let mut fence = false;
    for line in records(text) {
        if is_fence(line) {
            fence = !fence;
            continue;
        }
        if !fence && is_h1(line) {
            let mut s = &line[1..];
            while let [first, rest @ ..] = s {
                if is_space(*first) {
                    s = rest;
                } else {
                    break;
                }
            }
            while let [rest @ .., last] = s {
                if is_space(*last) {
                    s = rest;
                } else {
                    break;
                }
            }
            return String::from_utf8_lossy(s).into_owned();
        }
    }
    String::new()
}

/// メタ行(リポジトリ名 · 時刻)を h1 の直下に差し込む。h1 がなければ先頭に置く。
/// h1 とメタ行の間の空行は必須(詰めると gfm リーダが raw HTML を h1 の続きに飲み込む)。
pub fn insert_meta(src: &[u8], meta: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() + meta.len() + 4);
    if extract_h1(src).is_empty() {
        out.extend_from_slice(meta.as_bytes());
        out.extend_from_slice(b"\n\n");
        out.extend_from_slice(src);
        return out;
    }
    let mut fence = false;
    let mut done = false;
    for line in records(src) {
        out.extend_from_slice(line);
        out.push(b'\n');
        if is_fence(line) {
            fence = !fence;
            continue;
        }
        if !done && !fence && is_h1(line) {
            out.push(b'\n');
            out.extend_from_slice(meta.as_bytes());
            out.push(b'\n');
            done = true;
        }
    }
    out
}

/// 印刷用のチェックリストに載せる節の見出し(部分一致)。プラン 155 本のうち、`検証` は 147 本、
/// `本人の番` は 10 本にある(2026-11-30 の集計。docs/agents/plan-view.md)。
const CHECKLIST_HEADINGS: [&str; 3] = ["検証", "本人の番", "本人の作業"];

/// 印刷用の検証のチェックリスト(`<section class="print-checklist">` に包んだ Markdown)。
/// 対象の節(`CHECKLIST_HEADINGS`)に項目がなければ `None`。
pub fn print_checklist_block(src: &str, title: &str, stamp: &str) -> Option<String> {
    let mut body = String::new();
    for (heading, lines) in h2_sections(src) {
        if !CHECKLIST_HEADINGS.iter().any(|k| heading.contains(k)) {
            continue;
        }
        let items = top_level_items(&lines);
        if items.is_empty() {
            continue;
        }
        body.push_str(&format!("**{heading}**\n\n"));
        for it in items {
            body.push_str(&format!("- [ ] {it}\n"));
        }
        body.push('\n');
    }
    if body.is_empty() {
        return None;
    }
    Some(format!(
        "<section class=\"print-checklist\">\n\n**印刷用チェックリスト** — {title} · {stamp}\n\n{body}</section>\n"
    ))
}

/// 本文の上に置く操作(印刷・コピー)。チェックリストがないときは、その印刷のボタンを出さない。
pub fn toolbar_html(has_checklist: bool) -> String {
    let mut s = String::from(
        "<div class=\"pv-tools\" role=\"toolbar\" aria-label=\"プランの操作\">\n\
<button type=\"button\" class=\"btn btn-sub\" data-act=\"print\">印刷</button>\n",
    );
    if has_checklist {
        s.push_str(
            "<button type=\"button\" class=\"btn btn-sub\" data-act=\"print-checklist\">検証のチェックリストだけ印刷</button>\n",
        );
    }
    s.push_str(
        "<button type=\"button\" class=\"btn btn-sub\" data-act=\"copy-plan\">Markdown をコピー</button>\n\
<button type=\"button\" class=\"btn btn-sub\" data-act=\"note\" disabled>選んだ文にメモ</button>\n\
<button type=\"button\" class=\"btn btn-sub\" data-act=\"review\">フィードバックの文</button>\n\
<span class=\"status\" role=\"status\" data-state=\"saved\" hidden></span>\n\
<span class=\"pv-hint\">j / k で次・前の節へ</span>\n\
<div class=\"pv-decision\" hidden>\n\
<p class=\"pv-decision-state\" role=\"status\"></p>\n\
<p class=\"pv-decision-samples\" role=\"status\" hidden></p>\n\
</div>\n\
</div>",
    );
    s
}

/// 承認の操作(承認したあとのモードの選択と、承認・差し戻しのボタン)。文書の末尾(body の直下)に置く、画面の下に留まる帯
/// (`position: sticky`)。操作の帯(`toolbar_html`)の中には入れない: 操作の帯はガラスのぼかし(`backdrop-filter`)を持ち、
/// その中の `position: fixed` は、画面ではなく操作の帯を基準に置かれて、操作のボタンを覆った(2026-12-31 に Chrome 152 で実測。
/// docs/agents/plan-view.md の「ブラウザでの承認」)。
pub fn actions_html() -> String {
    String::from(
        "<div class=\"pv-actions\" hidden>\n\
<div class=\"plan-approval-mode\" role=\"radiogroup\" aria-labelledby=\"approval-mode-label\">\n\
<span id=\"approval-mode-label\">承認したあと</span>\n\
<label><input type=\"radio\" name=\"approval-mode\" value=\"default\" checked> 確認しながら進める</label>\n\
<label><input type=\"radio\" name=\"approval-mode\" value=\"acceptEdits\"> 編集を自動で許可する</label>\n\
<label><input type=\"radio\" name=\"approval-mode\" value=\"auto\"> 自動モード(auto)で進める</label>\n\
<label class=\"plan-approval-clear\" hidden><input type=\"radio\" name=\"approval-mode\" value=\"clear-context\"> コンテキストをクリアして進める <span class=\"plan-approval-clear-label\"></span></label>\n\
<span class=\"plan-approval-note\">自動モードは、auto に対応するモデルで選んでください(対応しないモデルでも、選ぶと auto になります)。</span>\n\
</div>\n\
<button type=\"button\" class=\"btn btn-main\" data-act=\"approve\">承認する</button>\n\
<button type=\"button\" class=\"btn btn-sub\" data-act=\"reject\" title=\"フィードバックの枠で組み立てた文を、Claude に返す\">差し戻す</button>\n\
</div>\n",
    )
}

/// ページ内の JS が読む、プランの Markdown(JSON の文字列)。`<` を `<` にするので、本文に
/// `</script>` や `<!--` があっても、script 要素は閉じない。
pub fn source_script(src: &str) -> String {
    let json = serde_json::to_string(src)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('<', "\\u003c");
    format!("<script type=\"application/json\" id=\"plan-source\">{json}</script>\n")
}

/// 閉じられていないフェンスがあれば、それを閉じる行を返す(末尾に足す HTML が、コードの中に
/// 取り込まれないようにする)。フェンスは、同じ文字で、開きより長い(以上の)並びで閉じる。
fn closing_for_open_fence(src: &str) -> Option<String> {
    let mut open: Option<(u8, usize)> = None;
    for line in src.lines() {
        let t = line.trim_start();
        let b = t.as_bytes();
        let Some(&c) = b.first() else { continue };
        if c != b'`' && c != b'~' {
            continue;
        }
        let run = b.iter().take_while(|x| **x == c).count();
        if run < 3 {
            continue;
        }
        match open {
            None => open = Some((c, run)),
            Some((oc, olen)) if oc == c && run >= olen && t[run..].trim().is_empty() => open = None,
            Some(_) => {}
        }
    }
    open.map(|(c, run)| format!("{}\n", (c as char).to_string().repeat(run.max(3))))
}

/// `compose_document` の、省略できる材料。
#[derive(Default)]
pub struct Extras<'a> {
    /// 前の版(番号の昇順)と、この版の番号。あれば、差分を載せる。
    pub history: Option<(&'a [versions::Version], u32)>,
    /// 図・モック・ローカルの画像を置き換える環境。あれば、置き換える。
    pub figures: Option<&'a figures::Env>,
}

/// `view_plan` の、省略できる指定。
#[derive(Default)]
pub struct ViewOpts<'a> {
    /// 版を記録する key(hook はセッション、CLI はファイル)。なければ、記録しない。
    pub history_key: Option<&'a str>,
    /// プランの中の相対パスの画像を探す場所(hook は `planFilePath` のあるディレクトリ、CLI はファイルのある所)。
    pub plan_dir: Option<&'a Path>,
}

/// プランの Markdown に、メタ行・操作・印刷用のチェックリスト・ページ内の JS が読む原文を差し込む。
/// 本文の行は書き換えない。例外は、`figures`(```` ```d2 ```` と ```` ```html mock ```` のフェンス、ローカルの画像の
/// 参照)で、図・iframe・`data:` の URI に置き換える。差し込む本体は raw HTML と、末尾の付録。
pub fn compose_document(
    src: &[u8],
    title: &str,
    meta: &str,
    stamp: &str,
    extras: &Extras,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(src);
    // 要約・チェックリスト・差分・コピーの原文は、置き換える前のプランから作る。
    let body: std::borrow::Cow<str> = match extras.figures {
        Some(env) => figures::transform(&text, env).into(),
        None => text.clone(),
    };
    let checklist = print_checklist_block(&text, title, stamp);
    let mut meta_block = format!("{meta}\n\n{}", toolbar_html(checklist.is_some()));
    // 前の版との差分は、操作の行のすぐ下(再レビューで、まず見たいもの)。
    if let Some(d) = extras
        .history
        .and_then(|(earlier, n)| diff::render(earlier, n, &text))
    {
        meta_block.push_str("\n\n");
        meta_block.push_str(&d);
    }
    let chain = extras
        .figures
        .and_then(|env| figures::stage_chain_block(&agent_session::outline::stages(&text), env));
    if let Some(s) = summary::summary_blocks_with(&text, chain) {
        meta_block.push_str("\n\n");
        meta_block.push_str(&s);
    }
    // フィードバックの文を組み立てる枠。骨格のないプランでも、文へのメモのために出す。
    meta_block.push_str("\n\n");
    meta_block.push_str(&summary::review_panel());
    // 最後の HTML ブロックの後ろに空行を 1 つ置く(`insert_meta` が改行を足すので、ここは 1 つ)。
    // 置かないと、h1 の直後の本文の行が、HTML ブロックの続きとして飲み込まれる。
    meta_block.push('\n');
    let mut doc = insert_meta(body.as_bytes(), &meta_block);
    if !doc.ends_with(b"\n") {
        doc.push(b'\n');
    }
    if let Some(close) = closing_for_open_fence(&body) {
        doc.extend_from_slice(close.as_bytes());
    }
    if let Some(c) = checklist {
        doc.push(b'\n');
        doc.extend_from_slice(c.as_bytes());
    }
    // 承認の帯は、本文の後ろ(body の直下)に置く。流れの中で自分の高さを占めるので、本文の末尾に重ならない。
    doc.push(b'\n');
    doc.extend_from_slice(actions_html().as_bytes());
    doc.push(b'\n');
    doc.extend_from_slice(source_script(&text).as_bytes());
    doc
}

/// `sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'`
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `basename -- "$1"`
pub fn basename(s: &str) -> String {
    let t = s.trim_end_matches('/');
    if t.is_empty() {
        return if s.is_empty() {
            String::new()
        } else {
            "/".into()
        };
    }
    t.rsplit('/').next().unwrap_or(t).to_string()
}

/// `mktemp "$dir/<prefix>XXXXXX<suffix>"`(0600 で排他作成。`tempfile` の `Builder`、`keep` で残す)。
pub fn mktemp(dir: &Path, prefix: &str, suffix: &str) -> Option<(PathBuf, fs::File)> {
    let (file, path) = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .rand_bytes(6)
        .tempfile_in(dir)
        .ok()?
        .keep()
        .ok()?;
    Some((path, file))
}

/// 生成物はプラン本文そのものを含むため、既定 umask に任せず 077 に制限する。
pub fn restrict_umask() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
}

const USAGE_BASE: &str = "使い方: plan-view [FILE|-] [--title T] [--no-open] [--out PATH]

  FILE      Markdown ファイル。`-` で標準入力。省略時は ~/.claude/plans/ の最新。
  --title   <title> と表示タイトル。既定は本文の最初の h1、なければファイル名。
  --no-open ブラウザを開かず HTML を作るだけ。
  --out     HTML の出力先。既定は ~/.claude/plan-views/ 配下。

印刷の確認(紙の体裁は画面では見えない。ヘッドレス Chrome で PDF にして、ページの画像と一覧画像を出す):
  --print-check      HTML を開かず、PDF・ページの画像・一覧画像(sheet.png)を --out-dir に出す。用紙が A4 でなければ終了コード 1。
                     Chrome は sandbox の外で動かす(中では、ソケットを作れず落ちる)。
  --css PATH         刷る CSS(省略時は環境の探索のとおり)。
  --before-css PATH  旧の CSS。渡すと、旧・新の 2 通りで刷り、一覧画像に左右(旧 | 新)で並べる。
  --out-dir DIR      出力先(既定: PLAN_VIEW_DIR の下の print-check)。

環境変数: PLAN_VIEW_DIR PLAN_VIEW_PANDOC PLAN_VIEW_BROWSER PLAN_VIEW_CSS
          PLAN_VIEW_HIGHLIGHT PLAN_VIEW_WINDOW_SIZE PLAN_VIEW_RETENTION_DAYS PLAN_VIEW_D2
          PLAN_VIEW_PDFINFO PLAN_VIEW_PDFTOPPM(--print-check が呼ぶ `pdfinfo`・`pdftoppm`)
";

/// 使い方。無効化の行は、逃げ道の表(`agent_session::escape`)から作る。
fn usage() -> String {
    format!(
        "{USAGE_BASE}無効化:   {}=1 または ~/.claude/plan-views/skip\n",
        agent_session::escape::PLAN_VIEW.session_name()
    )
}

fn die(msg: &str) -> i32 {
    eprintln!("plan-view: {msg}");
    1
}

fn latest_plan(cfg: &Config) -> Option<PathBuf> {
    // 入力が空なら 3 段目(最新の plans/*.md)だけが効く。
    let dir = cfg.home.join(".claude/plans");
    match agent_session::plan::plan_source_in(&agent_session::HookInput::default(), Some(&dir))? {
        agent_session::plan::PlanSource::File(p) => Some(p),
        agent_session::plan::PlanSource::Inline(_) => None,
    }
}

/// bash の `$PWD`(論理パス)。環境の PWD が今いる場所を指していればそれ、
/// なければ getcwd。
fn logical_pwd() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_default();
    if let Some(pwd) = std::env::var_os("PWD").map(PathBuf::from) {
        if pwd.is_absolute() && fs::canonicalize(&pwd).ok() == fs::canonicalize(&cwd).ok() {
            return pwd;
        }
    }
    cwd
}

/// CLI モード。戻り値は終了コード。
pub fn run_cli(cfg: &Config, args: &[String]) -> i32 {
    let mut src = String::new();
    let mut title = String::new();
    let mut out = String::new();
    let mut open = true;
    let mut print_check = false;
    let mut css = String::new();
    let mut before_css = String::new();
    let mut out_dir = String::new();

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--print-check" => {
                print_check = true;
                i += 1;
            }
            "--css" | "--before-css" | "--out-dir" => {
                if i + 1 >= args.len() {
                    return die(&format!("{a} に値がありません"));
                }
                match a {
                    "--css" => css = args[i + 1].clone(),
                    "--before-css" => before_css = args[i + 1].clone(),
                    _ => out_dir = args[i + 1].clone(),
                }
                i += 2;
            }
            "--title" => {
                if i + 1 >= args.len() {
                    return die("--title に値がありません");
                }
                title = args[i + 1].clone();
                i += 2;
            }
            "--out" => {
                if i + 1 >= args.len() {
                    return die("--out に値がありません");
                }
                out = args[i + 1].clone();
                i += 2;
            }
            "--no-open" => {
                open = false;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{}", usage());
                return 0;
            }
            "--" => {
                if let Some(next) = args.get(i + 1) {
                    src = next.clone();
                }
                break;
            }
            // `-` は標準入力。下の `-*` より前に判定する。
            "-" => {
                if !src.is_empty() {
                    return die("ファイルは 1 つだけ指定してください");
                }
                src = "-".into();
                i += 1;
            }
            _ if a.starts_with('-') => return die(&format!("未知のフラグ: {a}")),
            _ => {
                if !src.is_empty() {
                    return die("ファイルは 1 つだけ指定してください");
                }
                src = a.to_string();
                i += 1;
            }
        }
    }

    if !print_check && (!css.is_empty() || !before_css.is_empty() || !out_dir.is_empty()) {
        return die("--css・--before-css・--out-dir は、--print-check のときだけ使えます");
    }
    if !before_css.is_empty() && css.is_empty() {
        return die("--before-css には、比べる相手の --css が要ります");
    }
    if !cfg.pandoc_available() {
        return die(&format!(
            "pandoc が見つかりません (PLAN_VIEW_PANDOC={})",
            cfg.pandoc
        ));
    }

    cfg.ensure_dirs();
    cfg.prune_old();

    let mut tmp: Option<PathBuf> = None;
    let src_path: PathBuf = if src == "-" {
        let Some((path, mut f)) = mktemp(&cfg.view_dir, ".stdin.", ".md") else {
            return die("一時ファイルを作れません");
        };
        let _ = std::io::copy(&mut std::io::stdin(), &mut f);
        drop(f);
        tmp = Some(path.clone());
        path
    } else if src.is_empty() {
        match latest_plan(cfg) {
            Some(p) => p,
            None => return die("~/.claude/plans/ にプランがありません"),
        }
    } else {
        PathBuf::from(&src)
    };
    if !src_path.is_file() {
        return die(&format!("ファイルがありません: {}", src_path.display()));
    }

    if print_check {
        if src == "-" {
            return die("--print-check は、ファイルを指定してください(標準入力は使えません)");
        }
        let dir = if out_dir.is_empty() {
            cfg.view_dir.join("print-check")
        } else {
            PathBuf::from(&out_dir)
        };
        let new = Variant {
            label: if before_css.is_empty() {
                "print".into()
            } else {
                "after".into()
            },
            css: (!css.is_empty()).then(|| PathBuf::from(&css)),
        };
        let mut variants = Vec::new();
        if !before_css.is_empty() {
            variants.push(Variant {
                label: "before".into(),
                css: Some(PathBuf::from(&before_css)),
            });
        }
        variants.push(new);
        return match print_check::run(cfg, &src_path, &variants, &dir) {
            Ok((printed, sheet)) => {
                let (text, all_a4) = print_check::summarize(&printed, &sheet);
                print!("{text}");
                i32::from(!all_a4)
            }
            Err(e) => die(&e),
        };
    }

    let out_path = if out.is_empty() {
        cfg.view_dir.join(format!(
            "cli-{}.html",
            process_control::date("%Y%m%d-%H%M%S")
        ))
    } else {
        PathBuf::from(&out)
    };

    if open {
        if cfg.is_darwin() {
            if !cfg.browser_available() {
                return die(&format!(
                    "Google Chrome.app が見つかりません ({})",
                    cfg.window.darwin_chrome_app
                ));
            }
        } else if !cfg.browser_available() {
            return die(&format!(
                "ブラウザが見つかりません (PLAN_VIEW_BROWSER={})",
                cfg.window.browser
            ));
        }
        if !cfg.has_display() {
            return die("DISPLAY / WAYLAND_DISPLAY がありません(--no-open なら HTML だけ作れます)");
        }
    }

    let label = basename(&logical_pwd().to_string_lossy());
    // 標準入力は、同じものを指す印がないので、版を記録しない。ファイルは、パスを印にする。
    let history_key = (src != "-").then(|| {
        versions::key_for_path(&fs::canonicalize(&src_path).unwrap_or_else(|_| src_path.clone()))
    });
    let ok = cfg.view_plan(
        &src_path,
        &title,
        &label,
        &out_path,
        open,
        &ViewOpts {
            history_key: history_key.as_deref(),
            plan_dir: src_path.parent().filter(|p| !p.as_os_str().is_empty()),
        },
    );
    if let Some(t) = &tmp {
        let _ = fs::remove_file(t);
    }
    if !ok {
        return die("HTML の生成に失敗しました");
    }
    println!("{}", out_path.display());
    0
}

/// hook モード。何があっても stdout に書かない(呼び出し側で exit 0)。
pub fn run_hook(cfg: &Config, stdin: &str) {
    // --- エスケープハッチ ---
    if agent_session::escape::PLAN_VIEW
        .active(Some(&cfg.view_dir), None)
        .is_some()
    {
        return;
    }
    // --- バイナリ存在でゲート(ADR-0005) ---
    if !cfg.pandoc_available() || !cfg.browser_available() {
        return;
    }
    // --- 画面がないセッション(SSH 経由など)では何もしない ---
    if !cfg.has_display() {
        return;
    }

    cfg.ensure_dirs();
    cfg.prune_old();

    // 不正 JSON でも bash 版は jq の失敗を `|| echo unknown` 等で吸収して
    // 最新プランの描画に進む。同じく既定値で続行する。
    let input =
        agent_session::HookInput::parse(stdin).unwrap_or_else(|| agent_session::HookInput {
            session_id: "unknown".into(),
            ..Default::default()
        });
    let session = agent_session::ledger::sanitize_session_id(&input.session_id);
    let cwd = input
        .cwd
        .clone()
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| cfg.home.clone());

    // --- プラン本文の取得: tool_input.plan → planFilePath → 最新の plans/*.md ---
    let plans_dir = cfg.home.join(".claude/plans");
    let mut plan_tmp: Option<PathBuf> = None;
    let plan_file = match agent_session::plan::plan_source_in(&input, Some(&plans_dir)) {
        Some(agent_session::plan::PlanSource::Inline(text)) => {
            let Some((path, mut f)) = mktemp(&cfg.view_dir, ".hook.", ".md") else {
                return;
            };
            // `printf '%s\n' "$(jq -r .tool_input.plan)"`: 末尾改行を 1 つに揃える。
            let _ = f.write_all(text.trim_end_matches('\n').as_bytes());
            let _ = f.write_all(b"\n");
            drop(f);
            plan_tmp = Some(path.clone());
            path
        }
        Some(agent_session::plan::PlanSource::File(p)) => p,
        None => return,
    };

    let sid8: String = session.chars().take(8).collect();
    let out = cfg.view_dir.join(format!(
        "{}-{sid8}.html",
        process_control::date("%Y%m%d-%H%M%S")
    ));
    // 相対パスの画像は、プランのファイルのあるディレクトリから探す(`tool_input.plan` だけのときは、探さない)。
    let plan_dir: Option<PathBuf> = input
        .tool_input
        .get("planFilePath")
        .and_then(|v| v.as_str())
        .and_then(|p| Path::new(p).parent().map(Path::to_path_buf))
        .filter(|p| p.is_dir());
    let key = versions::safe_key(&session);
    if cfg.view_plan(
        &plan_file,
        "",
        &basename(&cwd.to_string_lossy()),
        &out,
        false,
        &ViewOpts {
            history_key: Some(&key),
            plan_dir: plan_dir.as_deref(),
        },
    ) {
        cfg.show(&out, &key);
    }
    if let Some(t) = plan_tmp {
        let _ = fs::remove_file(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h1_extraction() {
        assert_eq!(
            extract_h1("# 本当のタイトル\n\n本文\n".as_bytes()),
            "本当のタイトル"
        );
        // フェンス内の `# コメント` を拾わない
        assert_eq!(
            extract_h1("```bash\n# これはコメント\necho hi\n```\n\n# 本当のタイトル\n".as_bytes()),
            "本当のタイトル"
        );
        assert_eq!(
            extract_h1("## Context\n\n見出しは h2 から\n".as_bytes()),
            ""
        );
        // shebang を h1 と誤認しない
        assert_eq!(
            extract_h1("#!/usr/bin/env bash\n\n# 本当のタイトル\n".as_bytes()),
            "本当のタイトル"
        );
        assert_eq!(extract_h1(b"#   spaced  \t\r\n"), "spaced");
        assert_eq!(extract_h1(b"~~~\n# in\n~~~\n# out"), "out");
    }

    const META: &str = "<p class=\"plan-view-meta\">repo · now</p>";

    fn lines(b: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(b)
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn meta_after_h1() {
        let out = lines(&insert_meta("# 本当のタイトル\n\n本文\n".as_bytes(), META));
        // h1(1) / 空行(2) / メタ行(3)
        assert_eq!(out[0], "# 本当のタイトル");
        assert_eq!(out[1], "");
        assert_eq!(out[2], META);
        assert_eq!(out.iter().filter(|l| *l == "# 本当のタイトル").count(), 1);
    }

    #[test]
    fn meta_without_h1_goes_first() {
        let out = lines(&insert_meta(
            "## Context\n\n見出しは h2 から\n".as_bytes(),
            META,
        ));
        assert_eq!(out[0], META);
        assert_eq!(out.iter().filter(|l| *l == "## Context").count(), 1);
    }

    #[test]
    fn meta_inserted_once_across_fences() {
        let src = "```bash\n# これはコメント\necho hi\n```\n\n# 本当のタイトル\n# 二つ目\n";
        let out = lines(&insert_meta(src.as_bytes(), META));
        assert_eq!(
            out.iter().filter(|l| l.contains("plan-view-meta")).count(),
            1
        );
        assert_eq!(out[6], "");
        assert_eq!(out[7], META);
    }

    #[test]
    fn meta_adds_trailing_newline_like_awk() {
        assert_eq!(insert_meta(b"# t", "M"), b"# t\n\nM\n".to_vec());
        // h1 なしは cat と同じく本文をそのまま
        assert_eq!(insert_meta(b"x", "M"), b"M\n\nx".to_vec());
    }

    #[test]
    fn escape_and_basename() {
        assert_eq!(html_escape("a&<b>"), "a&amp;&lt;b&gt;");
        assert_eq!(basename("/x/y/"), "y");
        assert_eq!(basename("/"), "/");
        assert_eq!(basename("plan.md"), "plan.md");
    }

    fn cfg_in(dir: &Path) -> Config {
        Config {
            view_dir: dir.to_path_buf(),
            pandoc: "pandoc".into(),
            highlight: "breezeDark".into(),
            retention_days: "30".into(),
            css_override: String::new(),
            d2: "d2".into(),
            serve: false,
            window: app_window::AppWindow {
                browser: "google-chrome".into(),
                window_size: "1000,900".into(),
                darwin_chrome_app: String::new(),
                uname_override: String::new(),
            },
            script_dir: dir.to_path_buf(),
            home: dir.to_path_buf(),
        }
    }

    fn backdate(p: &Path, days: u64) {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * 86400))
            .unwrap();
    }

    #[test]
    fn prune_keeps_skip_and_fresh() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("20250101-000000-deadbeef.html");
        let skip = d.path().join("skip");
        let fresh = d.path().join("fresh.html");
        let edge = d.path().join("edge.html");
        for p in [&old, &skip, &fresh, &edge] {
            fs::write(p, "x").unwrap();
        }
        backdate(&old, 40);
        backdate(&skip, 40);
        backdate(&edge, 30); // 経過 30 日(切り捨て)は +30 に当たらない
        cfg_in(d.path()).prune_old();
        assert!(!old.exists());
        assert!(skip.exists());
        assert!(fresh.exists());
        assert!(edge.exists());

        let mut c = cfg_in(d.path());
        c.retention_days = "0".into();
        backdate(&fresh, 400);
        c.prune_old();
        assert!(fresh.exists());
    }

    #[test]
    fn ensure_dirs_tightens() {
        let d = tempfile::tempdir().unwrap();
        let v = d.path().join("views");
        let c = cfg_in(&v);
        c.ensure_dirs();
        let loose = v.join("loose.html");
        fs::write(&loose, "x").unwrap();
        fs::set_permissions(&loose, fs::Permissions::from_mode(0o644)).unwrap();
        let skip = v.join("skip");
        fs::write(&skip, "").unwrap();
        fs::set_permissions(&skip, fs::Permissions::from_mode(0o644)).unwrap();
        c.ensure_dirs();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&v), 0o700);
        assert_eq!(mode(&loose), 0o600);
        assert_eq!(mode(&skip), 0o644);
    }

    #[test]
    fn css_candidates_in_order() {
        let d = tempfile::tempdir().unwrap();
        let mut c = cfg_in(d.path());
        c.script_dir = d.path().join("hooks");
        c.home = d.path().join("home");
        assert_eq!(c.find_css(), None);
        fs::create_dir_all(d.path().join("home/.claude/hooks")).unwrap();
        fs::write(d.path().join("home/.claude/hooks/plan-view.css"), "h").unwrap();
        assert_eq!(
            c.find_css(),
            Some(c.home.join(".claude/hooks/plan-view.css"))
        );
        // 一つ上の assets/ は探さない(バイナリの隣ではない)。
        fs::create_dir_all(&c.script_dir).unwrap();
        fs::create_dir_all(d.path().join("assets")).unwrap();
        fs::write(d.path().join("assets/plan-view.css"), "a").unwrap();
        assert_eq!(
            c.find_css(),
            Some(c.home.join(".claude/hooks/plan-view.css"))
        );
        fs::write(c.script_dir.join("plan-view.css"), "s").unwrap();
        assert_eq!(c.find_css(), Some(c.script_dir.join("plan-view.css")));
        c.css_override = d.path().join("assets/plan-view.css").display().to_string();
        assert_eq!(c.find_css(), Some(d.path().join("assets/plan-view.css")));
        c.css_override = "/nonexistent.css".into();
        assert_eq!(c.find_css(), Some(c.script_dir.join("plan-view.css")));
    }

    #[test]
    fn embedded_assets_cannot_break_out_of_their_elements() {
        // style 要素の中では CSS のコメントも解釈されず、終了タグの並びで要素が閉じる。
        assert!(!MOCK_CSS.to_lowercase().contains("</style"), "mock.css");
        assert!(!PAGE_JS.to_lowercase().contains("</script"));
        assert!(!BEHAVIOR_JS.to_lowercase().contains("</script"));
        // vendor/design/web/behavior.js と同じ流儀: HTML を文字列で組まない。スタイルを属性で書かない。
        assert!(!PAGE_JS.contains("innerHTML"));
        assert!(!PAGE_JS.contains(".style"));
        assert!(!PAGE_JS.contains("http://") && !PAGE_JS.contains("https://"));
    }

    // 節の分割と項目の抽出のテストは、移した先(`agent_session::outline`)にある。

    #[test]
    fn checklist_needs_a_matching_section_with_items() {
        assert_eq!(
            print_checklist_block("# t\n\n## 設計\n\n- a\n", "t", "s"),
            None
        );
        assert_eq!(
            print_checklist_block("# t\n\n## 検証\n\n文だけ\n", "t", "s"),
            None
        );
        let b = print_checklist_block("# t\n\n## 検証(実機)\n\n- a\n", "題", "2026-11-30 10:00")
            .unwrap();
        assert!(b.starts_with("<section class=\"print-checklist\">\n\n"));
        assert!(b.contains("題 · 2026-11-30 10:00"));
        assert!(b.contains("**検証(実機)**\n\n- [ ] a\n"));
        assert!(b.ends_with("</section>\n"));
    }

    #[test]
    fn source_script_escapes_angle_brackets() {
        let s = source_script("a </script> <!-- b\n\"q\"");
        assert!(s.starts_with("<script type=\"application/json\" id=\"plan-source\">"));
        assert!(s.ends_with("</script>\n"));
        let inner = &s["<script type=\"application/json\" id=\"plan-source\">".len()..s.len() - 10];
        assert!(!inner.contains('<'));
        let back: String = serde_json::from_str(inner).unwrap();
        assert_eq!(back, "a </script> <!-- b\n\"q\"");
    }

    #[test]
    fn open_fence_is_closed_with_the_same_marker() {
        assert_eq!(closing_for_open_fence("```bash\nx\n```\n"), None);
        assert_eq!(closing_for_open_fence("```bash\nx\n"), Some("```\n".into()));
        assert_eq!(closing_for_open_fence("~~~\nx\n"), Some("~~~\n".into()));
        // 長い開きは、同じ長さ以上で閉じる。短い並びでは閉じない。
        assert_eq!(
            closing_for_open_fence("````md\n```\nx\n"),
            Some("````\n".into())
        );
        assert_eq!(closing_for_open_fence("````md\n```\nx\n````\n"), None);
    }

    #[test]
    fn compose_keeps_the_body_and_appends_after_a_trailing_fence() {
        let src = "# 題\n\n## 検証\n\n- a\n\n```sh\nls\n";
        let doc = String::from_utf8(compose_document(
            src.as_bytes(),
            "題",
            "<p class=\"plan-view-meta\">m</p>",
            "now",
            &Extras::default(),
        ))
        .unwrap();
        // 本文は、元の行がそのまま並ぶ(メタ行と操作は h1 の直後に入る)。
        assert!(
            doc.starts_with("# 題\n\n<p class=\"plan-view-meta\">m</p>\n\n<div class=\"pv-tools\"")
        );
        assert!(doc.contains("\n```sh\nls\n```\n\n<section class=\"print-checklist\">"));
        assert!(doc.trim_end().ends_with("</script>"));
    }

    #[test]
    fn script_dir_does_not_resolve_links() {
        assert_eq!(
            script_dir(Some("/home/u/.claude/hooks/plan-view".into())),
            PathBuf::from("/home/u/.claude/hooks")
        );
    }
}
