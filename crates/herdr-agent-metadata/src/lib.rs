//! Claude Code / Codex CLI / Copilot CLI / Antigravity CLI の状態を Herdr サイドバーに流す
//! (#413、ADR-0024 Stage 4d)。
//!
//! 移植元(3 本の POSIX sh + python3 heredoc):
//! - `config/claude/hooks/herdr-claude-metadata.sh` — permission mode(+ branch/oshi)
//! - `config/codex/hooks/herdr-codex-metadata.sh` — model(+ branch/oshi)
//! - `config/copilot/hooks/herdr-copilot-metadata.sh` — model(settings.json 由来)
//!   (+ branch/oshi)。action は argv(`report` / `clear`)
//! - Antigravity CLI (`--agent antigravity`): `settings.json` の `title` コマンド。
//!   `conversation_title` を標準出力に出しつつ、同じ JSON から mode / model / branch /
//!   oshi / ctx / cost / effort を `pane.report_metadata` へ流す。
//!
//! 入力の差は [`agent_session::Agent`] で選ぶ `plan` の分岐に閉じ込め、socket 送信は
//! [`herdr_client`] に任せる。送信 JSON は python 版 `json.dumps(request)` と
//! バイト一致させる([`pyjson`]、ensure_ascii と `", "` / `": "` 区切り)。
//! 詳細は docs/agents/herdr-sidebar-metadata.md。

pub mod pyjson;

use agent_session::Agent;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// jq の `(.<key> // "") | tostring`。null / false / 欠落は空文字、文字列は
/// そのまま、それ以外は compact JSON。
fn jq_field(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `gsub("[\r\n]"; " ")`。
fn flatten(s: String) -> String {
    s.replace(['\r', '\n'], " ")
}

/// `$(...)` の末尾改行除去。
fn strip_trailing_newlines(s: &str) -> &str {
    s.trim_end_matches('\n')
}

/// stdin JSON を jq と同じ縮退で読む。空入力は `null` 扱い(jq は何も出さず
/// 全フィールドが空になる)。オブジェクトでも null でもない値・不正 JSON は
/// `None`(jq がエラーになり bash 版は exit 0)。
pub fn parse_payload(input: &str) -> Option<Value> {
    if input.trim().is_empty() {
        return Some(Value::Null);
    }
    match serde_json::from_str::<Value>(input).ok()? {
        v @ (Value::Object(_) | Value::Null) => Some(v),
        _ => None,
    }
}

/// Claude / Codex の payload 4 フィールド(bash 版 `parse_payload`)。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub event: String,
    /// Claude は `permission_mode`、Codex は `model`。
    pub value: String,
    pub subagent: bool,
    pub cwd: String,
}

pub fn fields(payload: &Value, value_key: &str) -> Fields {
    Fields {
        event: flatten(jq_field(payload, "hook_event_name")),
        value: flatten(jq_field(payload, value_key)),
        subagent: !matches!(
            payload.get("agent_id"),
            None | Some(Value::Null) | Some(Value::Bool(false))
        ),
        cwd: flatten(jq_field(payload, "cwd")),
    }
}

/// `jq -r '.<key> // ""'`(Copilot の payload_cwd / settings_model)。
fn jq_raw(payload: &Value, key: &str) -> String {
    strip_trailing_newlines(&jq_field(payload, key)).to_string()
}

/// `git -C <cwd> <args>` の stdout(末尾改行除去)。失敗は空文字。
fn git_out(cwd: &str, args: &[&str]) -> String {
    git_repository::out(cwd, args).unwrap_or_default()
}

/// 現在のブランチ名。`worktree/` プレフィクスは表示幅節約のため除去する。
pub fn branch_for(cwd: &str) -> String {
    let b = git_out(cwd, &["branch", "--show-current"]);
    b.strip_prefix("worktree/").map(str::to_string).unwrap_or(b)
}

/// worktree トップレベルのディレクトリ名 `worktree-<talent>-<hex4>` から
/// talent を取り出す(sh の `case worktree-*-*` + `${x#worktree-}` + `${x%-*}`)。
pub fn talent_of(toplevel: &str) -> Option<&str> {
    let base = toplevel.rsplit('/').next().unwrap_or("");
    let rest = base.strip_prefix("worktree-")?;
    let cut = rest.rfind('-')?;
    Some(&rest[..cut])
}

/// `awk -F'\t' -v n=<talent> '!/^#/ && $1==n {print $2; exit}' <marks>`。
pub fn lookup_mark(marks: &str, talent: &str) -> String {
    for line in marks.split('\n') {
        if line.starts_with('#') {
            continue;
        }
        let mut cols = line.split('\t');
        if cols.next() == Some(talent) {
            return cols.next().unwrap_or("").to_string();
        }
    }
    String::new()
}

/// `${XDG_CONFIG_HOME:-$HOME/.config}/herdr/oshi-marks.tsv`。
fn marks_path() -> PathBuf {
    process_env::Xdg::Config
        .resolve_lossy()
        .join("herdr/oshi-marks.tsv")
}

/// 推しマーク(ファンマーク)絵文字。非 worktree・未登録は空文字。
pub fn oshi_for(cwd: &str) -> String {
    let top = git_out(cwd, &["rev-parse", "--show-toplevel"]);
    oshi_for_toplevel(&top, &marks_path())
}

pub fn oshi_for_toplevel(top: &str, marks: &Path) -> String {
    let Some(talent) = talent_of(top) else {
        return String::new();
    };
    if !marks.is_file() {
        return String::new();
    }
    match std::fs::read(marks) {
        Ok(b) => lookup_mark(&String::from_utf8_lossy(&b), talent),
        Err(_) => String::new(),
    }
}

/// 送る内容。`tokens` は送信順。値 `None` は JSON の null(トークンのクリア)。
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub source: &'static str,
    pub tokens: Vec<(&'static str, Option<String>)>,
    pub ttl: bool,
    /// 送信に成功したら状態ファイルへ書く値(Claude のみ)。
    pub remember: Option<String>,
}

fn opt(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// 送信前の副作用(Claude の状態ファイル)を伴う判定の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    Skip,
    Send(Report),
}

/// Claude と Codex で共通の bypass 表示(サイドバーでは赤)。
const BYPASS_LABEL: &str = "\u{25b2} bypass";

const LABELS: [(&str, &str, &str); 4] = [
    ("plan", "mode_plan", "\u{25c7} plan"),
    ("default", "mode_default", "\u{25c6} default"),
    ("acceptEdits", "mode_accept", "\u{2713} accept"),
    ("bypassPermissions", "mode_bypass", BYPASS_LABEL),
];

/// Claude: permission mode をモード別トークンに振り分ける。
/// `last_mode` は状態ファイルの中身(なければ `None`)。
pub fn plan_claude(
    f: &Fields,
    last_mode: Option<&str>,
    branch: impl FnOnce() -> String,
    oshi: impl FnOnce() -> String,
) -> Plan {
    if f.subagent {
        return Plan::Skip;
    }
    let mode = f.value.as_str();
    let end = match f.event.as_str() {
        "SessionEnd" => true,
        "SessionStart" | "Stop" => false,
        "UserPromptSubmit" | "PreToolUse" => {
            if last_mode == Some(mode) {
                return Plan::Skip;
            }
            false
        }
        _ => return Plan::Skip,
    };
    let mut tokens: Vec<(&'static str, Option<String>)> =
        LABELS.iter().map(|(_, name, _)| (*name, None)).collect();
    // bash 版は SessionEnd でも branch/oshi を取ってから python 側で捨てる。
    // 結果は同じなので、ここでは取らない。
    let (b, o) = if end || f.cwd.is_empty() {
        (String::new(), String::new())
    } else {
        (branch(), oshi())
    };
    tokens.push(("branch", if end { None } else { opt(b) }));
    tokens.push(("oshi", if end { None } else { opt(o) }));
    if !end {
        if let Some((_, name, label)) = LABELS.iter().find(|(m, _, _)| *m == mode) {
            set(&mut tokens, name, label.to_string());
        } else if !mode.is_empty() {
            // 未知のモード(auto / dontAsk など)は default 用トークンに実名で流す。
            set(&mut tokens, "mode_default", format!("\u{25c6} {mode}"));
        }
    }
    Plan::Send(Report {
        source: "claude-hook",
        tokens,
        ttl: !end,
        remember: (!end).then(|| mode.to_string()),
    })
}

fn set(tokens: &mut [(&'static str, Option<String>)], name: &str, v: String) {
    if let Some(t) = tokens.iter_mut().find(|(n, _)| *n == name) {
        t.1 = Some(v);
    }
}

/// Codex の hook payload の `permission_mode`。
///
/// 値は粗い: Codex は承認方針が `never` のときだけ `bypassPermissions` を出し、
/// それ以外(on-request も untrusted も)は `default` にする(openai/codex
/// rust-v0.160.0、codex-rs/core/src/hook_runtime.rs:1032-1040、取得 2026-10-20)。
/// SessionEnd の payload にはない。
pub fn codex_permission_mode(payload: &Value) -> String {
    flatten(jq_field(payload, "permission_mode"))
}

/// Codex: bypass(+ model、branch/oshi)。debounce は持たない。
///
/// mode は `bypassPermissions` のときだけ `mode_bypass` に出し、それ以外は
/// null(Claude と違い default を出さない: `default` は on-request・untrusted を
/// 区別しない粗い値で、出すと実際より多くを知っているように見える)。
/// null も常に送るので、bypass から戻ったペインに前の値が残らない。
pub fn plan_codex(
    f: &Fields,
    mode: &str,
    branch: impl FnOnce() -> String,
    oshi: impl FnOnce() -> String,
) -> Plan {
    if f.subagent {
        return Plan::Skip;
    }
    let end = match f.event.as_str() {
        "SessionEnd" => true,
        "SessionStart" | "UserPromptSubmit" | "PreToolUse" | "Stop" => false,
        _ => return Plan::Skip,
    };
    let (b, o) = if end || f.cwd.is_empty() {
        (String::new(), String::new())
    } else {
        (branch(), oshi())
    };
    let bypass = (!end && mode == "bypassPermissions").then(|| BYPASS_LABEL.to_string());
    // bash 版の挙動のまま: SessionEnd でも payload の model は送る。
    Plan::Send(Report {
        source: "codex-hook",
        tokens: vec![
            ("mode_bypass", bypass),
            ("model", opt(f.value.clone())),
            ("branch", opt(b)),
            ("oshi", opt(o)),
        ],
        ttl: !end,
        remember: None,
    })
}

/// Copilot: action は argv(`report` / `clear`)、model は settings.json から読む。
pub fn plan_copilot(
    action: &str,
    payload: Option<&Value>,
    settings: impl FnOnce() -> String,
    branch: impl FnOnce(&str) -> String,
    oshi: impl FnOnce(&str) -> String,
) -> Plan {
    let report = match action {
        "report" => true,
        "clear" => false,
        _ => return Plan::Skip,
    };
    let (mut model, mut b, mut o) = (String::new(), String::new(), String::new());
    if report {
        let cwd = payload.map(|p| jq_raw(p, "cwd")).unwrap_or_default();
        if !cwd.is_empty() {
            b = branch(&cwd);
            o = oshi(&cwd);
        }
        model = settings();
    }
    Plan::Send(Report {
        source: "copilot-hook",
        tokens: vec![("model", opt(model)), ("branch", opt(b)), ("oshi", opt(o))],
        ttl: report,
        remember: None,
    })
}

/// `$HOME/.copilot/settings.json` の `.model`。欠落・不正 JSON は空文字。
pub fn copilot_settings_model() -> String {
    let p = process_env::home().join(".copilot/settings.json");
    if !p.is_file() {
        return String::new();
    }
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| parse_payload(&s))
        .map(|v| jq_raw(&v, "model"))
        .unwrap_or_default()
}

/// Antigravity CLI の `title` コマンドが同一内容を再送して TTL を更新する間隔(30 分)。
pub const ANTIGRAVITY_REFRESH_INTERVAL: Duration = Duration::from_secs(1800);

/// `model.display_name` の末尾に ` (<effort>)` が含まれ、`effort` と大文字小文字無視で
/// 一致する場合は取り除く(サイドバー 4 行目の `$effort` との重複表示を防ぐ)。
pub fn strip_model_effort_suffix(model: &str, effort: &str) -> String {
    if effort.is_empty() {
        return model.to_owned();
    }
    if let Some(rest) = model.strip_suffix(')') {
        if let Some(idx) = rest.rfind(" (") {
            let inner = &rest[idx + 2..];
            if inner.eq_ignore_ascii_case(effort) {
                return rest[..idx].to_owned();
            }
        }
    }
    model.to_owned()
}

/// Antigravity CLI の `title` JSON から端末タイトル(`conversation_title`)を取り出す。
pub fn antigravity_title(payload: &Value) -> String {
    payload
        .get("conversation_title")
        .and_then(Value::as_str)
        .map(|s| flatten(s.to_owned()).trim().to_owned())
        .unwrap_or_default()
}

fn antigravity_cwd(payload: &Value) -> String {
    let candidates = [
        payload
            .get("workspace")
            .and_then(|w| w.get("current_dir"))
            .and_then(Value::as_str),
        payload.get("cwd").and_then(Value::as_str),
        payload
            .get("workspace")
            .and_then(|w| w.get("project_dir"))
            .and_then(Value::as_str),
    ];
    for c in candidates.into_iter().flatten() {
        let s = flatten(c.to_owned());
        if !s.trim().is_empty() {
            return s;
        }
    }
    String::new()
}

/// トークン配列の決定的な文字列表現(変更検知用フィンガープリント)。
pub fn tokens_fingerprint(tokens: &[(&str, Option<String>)]) -> String {
    let mut s = String::from("{");
    for (i, (k, v)) in tokens.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        pyjson::push_str(&mut s, k);
        s.push_str(": ");
        match v {
            Some(v) => pyjson::push_str(&mut s, v),
            None => s.push_str("null"),
        }
    }
    s.push('}');
    s
}

/// Antigravity CLI: `settings.json` の `title` コマンドが受ける単一 JSON から
/// Claude 相当のサイドバー全トークンを組み立てる。
pub fn plan_antigravity(
    payload: &Value,
    branch: impl FnOnce(&str) -> String,
    oshi: impl FnOnce(&str) -> String,
) -> Plan {
    let Value::Object(_) = payload else {
        return Plan::Skip;
    };
    let cwd = antigravity_cwd(payload);
    let (b, o) = if cwd.is_empty() {
        (String::new(), String::new())
    } else {
        (branch(&cwd), oshi(&cwd))
    };

    let cycle_mode = payload
        .get("cycle_mode")
        .and_then(Value::as_str)
        .map(|s| flatten(s.to_owned()).trim().to_owned())
        .unwrap_or_default();

    let mut mode_plan: Option<String> = None;
    let mut mode_default: Option<String> = None;
    let mut mode_accept: Option<String> = None;
    match cycle_mode.as_str() {
        "plan" => mode_plan = Some("\u{25c7} plan".to_owned()),
        "accept-edits" => mode_accept = Some("\u{2713} accept".to_owned()),
        "" => mode_default = Some("\u{25c6} default".to_owned()),
        "auto" => mode_default = Some("\u{25c6} auto".to_owned()),
        other => mode_default = Some(format!("\u{25c6} {other}")),
    }

    let model_obj = payload.get("model");
    let effort = model_obj
        .and_then(|m| m.get("effort"))
        .and_then(Value::as_str)
        .map(|s| flatten(s.to_owned()).trim().to_owned())
        .unwrap_or_default();
    let display_name = model_obj
        .and_then(|m| m.get("display_name"))
        .and_then(Value::as_str)
        .map(|s| flatten(s.to_owned()).trim().to_owned())
        .unwrap_or_default();
    let model_id = model_obj
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .map(|s| flatten(s.to_owned()).trim().to_owned())
        .unwrap_or_default();
    let raw_model = if !display_name.is_empty() {
        display_name
    } else {
        model_id
    };
    let model = strip_model_effort_suffix(&raw_model, &effort);

    let ctx = payload
        .get("context_window")
        .and_then(|c| c.get("used_percentage"))
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .map(|x| format!("{}%", x.round() as i64));

    let cost = payload
        .get("cost")
        .and_then(|c| c.get("total_usd"))
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .map(|x| format!("${x:.2}"));

    let tokens = vec![
        ("mode_plan", mode_plan),
        ("mode_default", mode_default),
        ("mode_accept", mode_accept),
        ("mode_bypass", None),
        ("model", opt(model)),
        ("branch", opt(b)),
        ("oshi", opt(o)),
        ("ctx", ctx),
        ("cost", cost),
        ("effort", opt(effort)),
    ];
    let fp = tokens_fingerprint(&tokens);
    Plan::Send(Report {
        source: "antigravity-title",
        tokens,
        ttl: true,
        remember: Some(fp),
    })
}

/// 状態ファイルがない・読めない・前回と異なる・30 分以上経過のいずれかなら送信する。
pub fn should_send_antigravity(state: &Path, fingerprint: &str, now: SystemTime) -> bool {
    let Ok(meta) = std::fs::metadata(state) else {
        return true;
    };
    let Ok(prev) = std::fs::read_to_string(state) else {
        return true;
    };
    if prev != fingerprint {
        return true;
    }
    let Ok(mtime) = meta.modified() else {
        return true;
    };
    match now.duration_since(mtime) {
        Ok(age) => age >= ANTIGRAVITY_REFRESH_INTERVAL,
        Err(_) => false,
    }
}

/// python 版 `json.dumps(request)` と同じ 1 行。
pub fn request_line(r: &Report, pane_id: &str, id: &str, seq: u128) -> String {
    let mut s = String::new();
    s.push_str("{\"id\": ");
    pyjson::push_str(&mut s, id);
    s.push_str(", \"method\": \"pane.report_metadata\", \"params\": {\"pane_id\": ");
    pyjson::push_str(&mut s, pane_id);
    s.push_str(", \"source\": ");
    pyjson::push_str(&mut s, r.source);
    s.push_str(&format!(", \"seq\": {seq}, \"tokens\": {{"));
    for (i, (k, v)) in r.tokens.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        pyjson::push_str(&mut s, k);
        s.push_str(": ");
        match v {
            Some(v) => pyjson::push_str(&mut s, v),
            None => s.push_str("null"),
        }
    }
    s.push('}');
    if r.ttl {
        s.push_str(&format!(", \"ttl_ms\": {}", herdr_client::TTL_MS));
    }
    s.push_str("}}");
    s
}

/// hook 本体。戻り値はなく、常に exit 0(失敗は無音)。
pub fn run(agent: Agent, action: &str, input: &str) {
    if agent == Agent::Antigravity {
        let Some(p) = parse_payload(input) else {
            return;
        };
        let title = antigravity_title(&p);
        if !title.is_empty() {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(format!("{title}\n").as_bytes());
            let _ = out.flush();
        }
        let Some((socket, pane)) = herdr_client::pane_env() else {
            return;
        };
        let Plan::Send(report) = plan_antigravity(&p, branch_for, oshi_for) else {
            return;
        };
        let sf = herdr_client::pane_state_file("herdr-antigravity-meta", &pane);
        let fp = report.remember.as_deref().unwrap_or("");
        if !should_send_antigravity(&sf, fp, SystemTime::now()) {
            return;
        }
        let line = request_line(
            &report,
            &pane,
            &herdr_client::request_id(report.source),
            herdr_client::seq_ns(),
        );
        if herdr_client::send_line(&socket, &line).is_ok() {
            let _ = std::fs::write(sf, fp);
        }
        return;
    }
    if agent == Agent::Copilot && !matches!(action, "report" | "clear") {
        return;
    }
    let Some((socket, pane)) = herdr_client::pane_env() else {
        return;
    };
    let payload = parse_payload(input);
    let mut state_file = None;
    let plan = match agent {
        Agent::Claude => {
            let Some(p) = payload else { return };
            let f = fields(&p, "permission_mode");
            if f.subagent {
                return;
            }
            let sf = herdr_client::pane_state_file("herdr-claude-mode", &pane);
            let last = match f.event.as_str() {
                "SessionEnd" => {
                    let _ = std::fs::remove_file(&sf);
                    None
                }
                _ if sf.is_file() => Some(
                    std::fs::read(&sf)
                        .map(|b| strip_trailing_newlines(&String::from_utf8_lossy(&b)).to_string())
                        .unwrap_or_default(),
                ),
                _ => None,
            };
            let cwd = f.cwd.clone();
            let plan = plan_claude(&f, last.as_deref(), || branch_for(&cwd), || oshi_for(&cwd));
            state_file = Some(sf);
            plan
        }
        Agent::Codex => {
            let Some(p) = payload else { return };
            let f = fields(&p, "model");
            let mode = codex_permission_mode(&p);
            let cwd = f.cwd.clone();
            plan_codex(&f, &mode, || branch_for(&cwd), || oshi_for(&cwd))
        }
        Agent::Copilot => plan_copilot(
            action,
            payload.as_ref(),
            copilot_settings_model,
            branch_for,
            oshi_for,
        ),
        Agent::Antigravity => unreachable!("handled above"),
    };
    let Plan::Send(report) = plan else { return };
    let line = request_line(
        &report,
        &pane,
        &herdr_client::request_id(report.source),
        herdr_client::seq_ns(),
    );
    if herdr_client::send_line(&socket, &line).is_ok() {
        if let (Some(sf), Some(mode)) = (state_file, report.remember) {
            let _ = std::fs::write(sf, mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(event: &str, value: &str, cwd: &str) -> Fields {
        Fields {
            event: event.into(),
            value: value.into(),
            subagent: false,
            cwd: cwd.into(),
        }
    }

    #[test]
    fn fields_follow_jq_semantics() {
        let p = json!({"hook_event_name":"Stop","permission_mode":false,"agent_id":0,"cwd":"a\nb"});
        let got = fields(&p, "permission_mode");
        assert_eq!(got.event, "Stop");
        assert_eq!(got.value, "");
        assert!(got.subagent, "0 は jq では truthy");
        assert_eq!(got.cwd, "a b");
        let got = fields(&json!({"model": 5}), "model");
        assert_eq!(got.value, "5");
        assert_eq!(fields(&Value::Null, "model"), Fields::default());
    }

    #[test]
    fn parse_payload_degrades_like_jq() {
        assert_eq!(parse_payload(""), Some(Value::Null));
        assert_eq!(parse_payload(" \n"), Some(Value::Null));
        assert_eq!(parse_payload("null"), Some(Value::Null));
        assert!(parse_payload("{").is_none());
        assert!(parse_payload("[1]").is_none());
        assert!(parse_payload("\"x\"").is_none());
    }

    #[test]
    fn talent_extraction() {
        assert_eq!(talent_of("/w/worktree-suisei-ab12"), Some("suisei"));
        assert_eq!(
            talent_of("/w/worktree-hakos-baelz-ab12"),
            Some("hakos-baelz")
        );
        assert_eq!(talent_of("/w/worktree--"), Some(""));
        assert_eq!(talent_of("/w/worktree-x"), None);
        assert_eq!(talent_of("/w/dotfiles"), None);
        assert_eq!(talent_of(""), None);
    }

    #[test]
    fn mark_lookup() {
        let m = "# c\nsuisei\tA\textra\nmarine\nx\tB";
        assert_eq!(lookup_mark(m, "suisei"), "A");
        assert_eq!(lookup_mark(m, "marine"), "");
        assert_eq!(lookup_mark(m, "x"), "B");
        assert_eq!(lookup_mark(m, "# c"), "");
        assert_eq!(lookup_mark(m, "none"), "");
    }

    #[test]
    fn claude_debounce_only_on_frequent_events() {
        let none = String::new;
        assert_eq!(
            plan_claude(&f("PreToolUse", "plan", ""), Some("plan"), none, none),
            Plan::Skip
        );
        assert!(matches!(
            plan_claude(&f("Stop", "plan", ""), Some("plan"), none, none),
            Plan::Send(_)
        ));
        assert_eq!(
            plan_claude(&f("Notification", "plan", ""), None, none, none),
            Plan::Skip
        );
    }

    #[test]
    fn claude_does_not_look_up_branch_without_cwd() {
        let p = plan_claude(
            &f("Stop", "", ""),
            None,
            || panic!("branch"),
            || panic!("oshi"),
        );
        assert!(matches!(p, Plan::Send(_)));
    }

    #[test]
    fn request_line_matches_python_dumps() {
        let r = Report {
            source: "codex-hook",
            tokens: vec![("model", Some("gpt-5".into())), ("branch", None)],
            ttl: true,
            remember: None,
        };
        assert_eq!(
            request_line(&r, "p\u{e9}", "codex-hook:1:000002", 3),
            "{\"id\": \"codex-hook:1:000002\", \"method\": \"pane.report_metadata\", \"params\": {\"pane_id\": \"p\\u00e9\", \"source\": \"codex-hook\", \"seq\": 3, \"tokens\": {\"model\": \"gpt-5\", \"branch\": null}, \"ttl_ms\": 14400000}}"
        );
    }

    #[test]
    fn copilot_clear_skips_lookups() {
        let p = plan_copilot(
            "clear",
            None,
            || panic!("settings"),
            |_| panic!("branch"),
            |_| panic!("oshi"),
        );
        let Plan::Send(r) = p else { panic!() };
        assert!(!r.ttl);
        assert!(r.tokens.iter().all(|(_, v)| v.is_none()));
        assert_eq!(
            plan_copilot("x", None, String::new, |_| String::new(), |_| String::new()),
            Plan::Skip
        );
    }

    #[test]
    fn strip_model_effort_suffix_cases() {
        assert_eq!(
            strip_model_effort_suffix("Gemini 4 Neon (High)", "high"),
            "Gemini 4 Neon"
        );
        assert_eq!(
            strip_model_effort_suffix("Gemini 4 Argon (Medium)", "medium"),
            "Gemini 4 Argon"
        );
        assert_eq!(
            strip_model_effort_suffix("Orchestrator (Neon)", "medium"),
            "Orchestrator (Neon)"
        );
        assert_eq!(
            strip_model_effort_suffix("Claude Opus 5.5", ""),
            "Claude Opus 5.5"
        );
    }

    #[test]
    fn should_send_antigravity_respects_fingerprint_and_ttl() {
        let d = tempfile::tempdir().unwrap();
        let sf = d.path().join("state");
        // ファイルなし → 送信
        assert!(should_send_antigravity(&sf, "fp1", SystemTime::now()));
        std::fs::write(&sf, "fp1").unwrap();
        let mtime = std::fs::metadata(&sf).unwrap().modified().unwrap();
        // 同一かつ 30 分未満 → スキップ
        assert!(!should_send_antigravity(&sf, "fp1", mtime));
        // 変化あり → 即送信
        assert!(should_send_antigravity(&sf, "fp2", mtime));
        // 30 分以上経過 → 再送
        assert!(should_send_antigravity(
            &sf,
            "fp1",
            mtime + ANTIGRAVITY_REFRESH_INTERVAL
        ));
    }
}
