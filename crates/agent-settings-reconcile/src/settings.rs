//! `permissions` / `statusLine` / `mcpServers` の reconcile。

use crate::json::J;
use indexmap::IndexMap;
use serde::Deserialize;

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct PermissionsSpec {
    /// `permissions.allow` から除外する旧ルール(完全一致)。
    #[serde(default)]
    pub retire_allow: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub retire_ask: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    /// `permissions.deny`。宣言どうし・撤回(完全一致)とも allow / ask と同じ扱い。
    #[serde(default)]
    pub retire_deny: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    /// 宣言があるときだけ `sandbox` を合わせる(Codex の `dotfiles` 権限 profile と
    /// 同じ層構造。docs/agents/agent-permissions.md の層別の対応表)。
    #[serde(default)]
    pub sandbox: Option<SandboxSpec>,
    /// `autoMode.classifyAllShell`。宣言があるときだけ書く。`autoMode.environment`
    /// など他のキーには触れない。
    #[serde(default)]
    pub auto_mode_classify_all_shell: Option<bool>,
    /// `autoMode.allow`(分類器への、自然言語の例外)。宣言があるときだけ書く。先頭に
    /// `"$defaults"` を置く(ないと既定の一覧が丸ごと消える。Anthropic, "Configure auto mode")。
    /// 本人が追加した要素は残す(和)。分類器は `~/.claude/settings.json` の `autoMode` だけを読む。
    #[serde(default)]
    pub auto_mode_allow: Vec<String>,
    /// `env`(Claude Code が起動時にプロセスの環境へ追加する環境変数)。宣言したキーだけを、
    /// 宣言の値に合わせる(set-if-different)。宣言にないキー(`claude-plan-model` が書く
    /// `ANTHROPIC_DEFAULT_*_MODEL` など)には触れない。値は展開されずそのまま渡る
    /// (Anthropic, "Settings reference" の `env`、取得 2026-11-05)ので、絶対パスで書く。
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// `showClearContextOnPlanAccept`(計画の承認の画面に、文脈を消して実装を始める選択肢を出す)。
    /// 宣言があるときだけ書く(set-if-different)。権限の設定ではないが、同じ「宣言したキーだけを
    /// 合わせる」適用に載せる(docs/claude/opusplan-model-aliases.md)。
    #[serde(default)]
    pub show_clear_context_on_plan_accept: Option<bool>,
    /// `tui`(端末の描画方式)。宣言があるときだけ書く(set-if-different)。`show_clear_context_on_plan_accept`
    /// と同じく、権限ではないが「宣言したキーだけを合わせる」適用に載せる。
    #[serde(default)]
    pub tui: Option<Tui>,
    /// 所有の記録のファイル。あれば、前回書いたが今回の宣言にない `allow` を消し、今回の
    /// 宣言を記録する(#1161。`mcp_allow` から除外した許可が残り続けた)。なければ従来どおり
    /// `retire_allow` の完全一致だけで消す。
    #[serde(default)]
    pub state: Option<String>,
}

/// Claude Code の `tui` の値(Anthropic, "Settings reference" の `tui`、取得 2026-12-15)。
/// 閉じた列挙にして、未知の値は spec の読み込みで拒否する。
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tui {
    /// alt-screen の描画。表示中のメッセージだけを描き、リサイズのたびに描き直す。
    Fullscreen,
    /// 従来の main-screen の描画。出力済みの行は端末のスクロールバックに残る。
    Default,
}

impl Tui {
    fn as_str(self) -> &'static str {
        match self {
            Tui::Fullscreen => "fullscreen",
            Tui::Default => "default",
        }
    }
}

/// 所有の記録の中で、`permissions.allow` の規則を表す種別。
pub const ALLOW: &str = "allow";

/// 宣言した `allow` の集合(所有の記録に書く値)。
pub fn declared_allow(spec: &PermissionsSpec) -> crate::hooks::Managed {
    spec.allow
        .iter()
        .map(|r| (ALLOW.to_owned(), r.clone()))
        .collect()
}

/// `sandbox` のうち、宣言したキーだけを合わせる。真偽値は set-if-different、
/// 配列は「宣言との和 − 撤回」(本人が `/sandbox` や承認で追加した値は残す)。
/// 宣言にないキー(`allowUnsandboxedCommands` など)には触れない。
#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct SandboxSpec {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub fail_if_unavailable: Option<bool>,
    #[serde(default)]
    pub auto_allow_bash_if_sandboxed: Option<bool>,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub retire_allowed_domains: Vec<String>,
    #[serde(default)]
    pub deny_read: Vec<String>,
    #[serde(default)]
    pub retire_deny_read: Vec<String>,
    /// `sandbox.filesystem.allowWrite`。sandbox 内の道具が書く場所(エージェントが Bash で呼ぶ
    /// 自前の道具の状態ディレクトリなど)。宣言との和 − 撤回で、本人が追加した値は残す。
    #[serde(default)]
    pub allow_write: Vec<String>,
    #[serde(default)]
    pub retire_allow_write: Vec<String>,
    #[serde(default)]
    pub excluded_commands: Vec<String>,
    #[serde(default)]
    pub retire_excluded_commands: Vec<String>,
}

/// #461: 中間 `*` を含む allow rule(`Bash(git -C * add *)` のような、`(` か
/// 空白の直後の `*` に空白を挟んで `)` 以外が続くもの)。旧 jq の
/// `(\(| )\*[[:space:]]+[^)]` と同じ判定。
fn has_mid_wildcard(rule: &str) -> bool {
    let cs: Vec<char> = rule.chars().collect();
    for i in 0..cs.len() {
        if !(cs[i] == '(' || cs[i] == ' ') || cs.get(i + 1) != Some(&'*') {
            continue;
        }
        let rest = &cs[i + 2..];
        let ws = rest.iter().take_while(|c| c.is_whitespace()).count();
        // `[[:space:]]+[^)]`: 空白が 2 文字以上あれば最後の 1 文字が `[^)]` を
        // 兼ねる。ちょうど 1 文字なら、その次に `)` 以外の文字が必要。
        if ws >= 2 || (ws == 1 && rest.get(1).is_some_and(|c| *c != ')')) {
            return true;
        }
    }
    false
}

fn string_array<'a>(
    perms: &'a mut IndexMap<String, J>,
    key: &str,
) -> Result<&'a mut Vec<J>, String> {
    if matches!(perms.get(key), None | Some(J::Null)) {
        perms.insert(key.to_owned(), J::Arr(Vec::new()));
    }
    match perms.get_mut(key) {
        Some(J::Arr(a)) => Ok(a),
        _ => Err(format!(".permissions.{key} が配列ではない")),
    }
}

/// `permissions.allow` / `permissions.ask` を要素単位で冪等に同期する。
/// retire を除外し(allow は中間ワイルドカード入りも一律 strip)、宣言のうち
/// まだないものを末尾に追加する。`defaultMode` など他のキーには触らない。
/// 旧 bash と同じく、ない配列は空配列として作る。
pub fn permissions(
    root: &mut J,
    spec: &PermissionsSpec,
    previous: Option<&crate::hooks::Managed>,
) -> Result<(), String> {
    let top = root
        .as_obj_mut()
        .ok_or("トップレベルが JSON オブジェクトではない")?;
    if matches!(top.get("permissions"), None | Some(J::Null)) {
        top.insert("permissions".into(), J::Obj(IndexMap::new()));
    }
    let Some(J::Obj(perms)) = top.get_mut("permissions") else {
        return Err(".permissions がオブジェクトではない".into());
    };

    let allow = string_array(perms, "allow")?;
    // 前回の記録にあって今回の宣言にない規則は、宣言から外されたものなので消す。所有は記録だけで
    // 決める — 本人が手で追加した規則は記録にないので残る。
    let dropped = |s: &str| {
        previous.is_some_and(|p| {
            p.contains(&(ALLOW.to_owned(), s.to_owned())) && !spec.allow.iter().any(|a| a == s)
        })
    };
    allow.retain(|v| match v.as_str() {
        Some(s) => !spec.retire_allow.iter().any(|r| r == s) && !has_mid_wildcard(s) && !dropped(s),
        None => true,
    });
    for r in &spec.allow {
        if !allow.iter().any(|v| v.as_str() == Some(r)) {
            allow.push(J::str(r));
        }
    }
    // 宣言どうしの重複は旧 jq と同じく(kept に対してだけ照合するので)そのまま
    // 追加される…が、ここでは追加の都度照合する。nix 側の宣言は一意なので差は出ない。

    let ask = string_array(perms, "ask")?;
    ask.retain(|v| match v.as_str() {
        Some(s) => !spec.retire_ask.iter().any(|r| r == s),
        None => true,
    });
    for r in &spec.ask {
        if !ask.iter().any(|v| v.as_str() == Some(r)) {
            ask.push(J::str(r));
        }
    }

    // deny は宣言も撤回も空なら配列を作らない(allow / ask と違い、宣言のない
    // 環境に空配列を追加しない)。
    if !spec.deny.is_empty() || !spec.retire_deny.is_empty() {
        sync_strings(string_array(perms, "deny")?, &spec.deny, &spec.retire_deny);
    }

    if let Some(sandbox) = &spec.sandbox {
        apply_sandbox(top, sandbox)?;
    }
    if let Some(classify) = spec.auto_mode_classify_all_shell {
        let auto = object_entry(top, "autoMode")?;
        set_bool(auto, "classifyAllShell", classify);
    }
    if !spec.auto_mode_allow.is_empty() {
        apply_auto_mode_allow(top, &spec.auto_mode_allow)?;
    }
    if !spec.env.is_empty() {
        let env = object_entry(top, "env")?;
        for (key, value) in &spec.env {
            if env.get(key.as_str()) != Some(&J::str(value)) {
                env.insert(key.clone(), J::str(value));
            }
        }
    }
    if let Some(show) = spec.show_clear_context_on_plan_accept {
        set_bool(top, "showClearContextOnPlanAccept", show);
    }
    if let Some(tui) = spec.tui {
        if top.get("tui") != Some(&J::str(tui.as_str())) {
            top.insert("tui".into(), J::str(tui.as_str()));
        }
    }
    Ok(())
}

/// `autoMode.allow` を「`"$defaults"` + 宣言との和」にする。先頭に `"$defaults"` がなければ
/// 追加する。本人が追加した要素は残し、宣言のうちないものを末尾に追加する。
fn apply_auto_mode_allow(top: &mut IndexMap<String, J>, entries: &[String]) -> Result<(), String> {
    let auto = object_entry(top, "autoMode")?;
    if matches!(auto.get("allow"), None | Some(J::Null)) {
        auto.insert("allow".into(), J::Arr(Vec::new()));
    }
    let Some(J::Arr(allow)) = auto.get_mut("allow") else {
        return Err(".autoMode.allow が配列ではない".into());
    };
    if !allow.iter().any(|v| v.as_str() == Some("$defaults")) {
        allow.insert(0, J::str("$defaults"));
    }
    for e in entries {
        if !allow.iter().any(|v| v.as_str() == Some(e)) {
            allow.push(J::str(e));
        }
    }
    Ok(())
}

/// 配列から撤回の完全一致を除外し、宣言のうちないものを末尾に追加する。
fn sync_strings(arr: &mut Vec<J>, add: &[String], retire: &[String]) {
    arr.retain(|v| match v.as_str() {
        Some(s) => !retire.iter().any(|r| r == s),
        None => true,
    });
    for a in add {
        if !arr.iter().any(|v| v.as_str() == Some(a)) {
            arr.push(J::str(a));
        }
    }
}

/// `key` のオブジェクトを返す。ない・null なら空のオブジェクトを作る。
fn object_entry<'a>(
    parent: &'a mut IndexMap<String, J>,
    key: &str,
) -> Result<&'a mut IndexMap<String, J>, String> {
    if matches!(parent.get(key), None | Some(J::Null)) {
        parent.insert(key.to_owned(), J::Obj(IndexMap::new()));
    }
    match parent.get_mut(key) {
        Some(J::Obj(o)) => Ok(o),
        _ => Err(format!(".{key} がオブジェクトではない")),
    }
}

fn set_bool(obj: &mut IndexMap<String, J>, key: &str, value: bool) {
    if obj.get(key) != Some(&J::Bool(value)) {
        obj.insert(key.to_owned(), J::Bool(value));
    }
}

fn apply_sandbox(top: &mut IndexMap<String, J>, spec: &SandboxSpec) -> Result<(), String> {
    let sandbox = object_entry(top, "sandbox")?;
    for (key, value) in [
        ("enabled", spec.enabled),
        ("failIfUnavailable", spec.fail_if_unavailable),
        (
            "autoAllowBashIfSandboxed",
            spec.auto_allow_bash_if_sandboxed,
        ),
    ] {
        if let Some(v) = value {
            set_bool(sandbox, key, v);
        }
    }
    if !spec.excluded_commands.is_empty() || !spec.retire_excluded_commands.is_empty() {
        sync_strings(
            string_array(sandbox, "excludedCommands")?,
            &spec.excluded_commands,
            &spec.retire_excluded_commands,
        );
    }
    if !spec.allowed_domains.is_empty() || !spec.retire_allowed_domains.is_empty() {
        let network = object_entry(sandbox, "network")?;
        sync_strings(
            string_array(network, "allowedDomains")?,
            &spec.allowed_domains,
            &spec.retire_allowed_domains,
        );
    }
    if !spec.deny_read.is_empty()
        || !spec.retire_deny_read.is_empty()
        || !spec.allow_write.is_empty()
        || !spec.retire_allow_write.is_empty()
    {
        let filesystem = object_entry(sandbox, "filesystem")?;
        if !spec.deny_read.is_empty() || !spec.retire_deny_read.is_empty() {
            sync_strings(
                string_array(filesystem, "denyRead")?,
                &spec.deny_read,
                &spec.retire_deny_read,
            );
        }
        if !spec.allow_write.is_empty() || !spec.retire_allow_write.is_empty() {
            sync_strings(
                string_array(filesystem, "allowWrite")?,
                &spec.allow_write,
                &spec.retire_allow_write,
            );
        }
    }
    Ok(())
}

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct StatusLineSpec {
    /// 空なら宣言なし(撤回だけ行う)。
    #[serde(default)]
    pub desired: String,
    #[serde(default)]
    pub retired: Vec<String>,
}

/// `statusLine` / `title` の共通実装。retired を先に処理し、`.<key>.command` が
/// retired のいずれかに完全一致したときだけキーを削除する(無条件 del にしない
/// のは、`/statusline` や `/title` で本人が設定した値を「宣言なし」の switch で
/// 奪わないため)。desired が非空なら最後に command が違うときだけ set する。
fn command_setting(root: &mut J, key: &str, spec: &StatusLineSpec) -> Result<(), String> {
    let top = root
        .as_obj_mut()
        .ok_or("トップレベルが JSON オブジェクトではない")?;
    let mut current = top
        .get(key)
        .and_then(|s| s.as_obj())
        .and_then(|s| s.get("command"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_owned();
    if spec.retired.contains(&current) {
        // null 代入ではなくキーの削除: 「この機能を入れる前の形に戻す」が撤回の
        // 意味で、/statusline・/title による後からの設定も素直に効く。
        top.shift_remove(key);
        current.clear();
    }
    if !spec.desired.is_empty() && current != spec.desired {
        let mut sl = IndexMap::new();
        sl.insert("type".to_owned(), J::str("command"));
        sl.insert("command".to_owned(), J::str(&spec.desired));
        top.insert(key.to_owned(), J::Obj(sl));
    }
    Ok(())
}

/// `statusLine` を宣言に合わせる。
pub fn statusline(root: &mut J, spec: &StatusLineSpec) -> Result<(), String> {
    command_setting(root, "statusLine", spec)
}

/// `title`(Antigravity CLI の `settings.json`)を宣言に合わせる。
pub fn title(root: &mut J, spec: &StatusLineSpec) -> Result<(), String> {
    command_setting(root, "title", spec)
}

fn deep_merge(base: &mut J, new: &J) {
    match (base, new) {
        (J::Obj(b), J::Obj(n)) => {
            for (k, v) in n {
                match b.get_mut(k) {
                    Some(bv) => deep_merge(bv, v),
                    None => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, n) => *b = n.clone(),
    }
}

/// `.mcpServers` を宣言集合に reconcile する。宣言外のキーは削除(削除名を
/// 返す — 不可逆なので呼び出し側が stderr に残す)、宣言したキーは宣言値を
/// 既存値の上に deep merge する(Claude Code が認証時に書き加える `oauth` 等を
/// 剥がさないため)。`.mcpServers` がなく宣言も空なら何も作らない。
/// `.projects` 配下(project scope)には触れない。
pub fn mcp_servers(root: &mut J, new: &IndexMap<String, J>) -> Result<Vec<String>, String> {
    let top = root
        .as_obj_mut()
        .ok_or("トップレベルが JSON オブジェクトではない")?;
    let current: IndexMap<String, J> = match top.get("mcpServers") {
        None | Some(J::Null) => IndexMap::new(),
        Some(J::Obj(m)) => m.clone(),
        Some(_) => return Err(".mcpServers がオブジェクトではない".into()),
    };
    let removed: Vec<String> = current
        .keys()
        .filter(|k| !new.contains_key(*k))
        .cloned()
        .collect();
    let mut merged = J::Obj(
        current
            .into_iter()
            .filter(|(k, _)| new.contains_key(k))
            .collect(),
    );
    deep_merge(&mut merged, &J::Obj(new.clone()));
    let empty_before = matches!(top.get("mcpServers"), None | Some(J::Null));
    if empty_before && merged == J::Obj(IndexMap::new()) {
        return Ok(removed);
    }
    top.insert("mcpServers".into(), merged);
    Ok(removed)
}
