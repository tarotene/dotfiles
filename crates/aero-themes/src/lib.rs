//! Aero TUI のトークン(`config/web/themes/*.json`)を読み、Tailwind の設定を生成する。
//! Figma の変数との間は、正規形(1 変数 1 行のテキスト)とそのハッシュで照合する。
//!
//! - 中心: `core.json`。原始値(`primitive`)と、役割の集合(`theme`。既定のテーマの値)と、テーマの一覧を持つ。
//! - 派生: `<prefix>.json`。継ぐ先(`extends`)から変える値だけを持つ。役割の追加・削除はできない。
//!
//! 決定は `docs/adr/` の「Aero TUI を中心とし、テーマを差分として宣言する」。手順は `config/web/themes/README.md`。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

pub const TOKENS_DIR: &str = "config/web/themes";
pub const CONFIG_PATH: &str = "config/web/aero.tailwind.config.cjs";
const EXT: &str = "aero-tui";

/// トークンの型(Figma の変数の型に対応する)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Color,
    Number,
    String,
}

impl Ty {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "color" => Ok(Ty::Color),
            "number" => Ok(Ty::Number),
            "string" => Ok(Ty::String),
            _ => Err(format!("知らない型: {s}")),
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Ty::Color => "color",
            Ty::Number => "number",
            Ty::String => "string",
        }
    }
}

/// 値。`Lit` は正規形の文字列(色は `#RRGGBB`、数は最短の 10 進、文字列はそのまま)。`Alias` は原始値の名前。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Val {
    Lit(String),
    Alias(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Figma のモード名(例: `Blueprint Night`)。
    pub name: String,
    /// 設定の接頭辞(例: `blueprint-night`)。ファイル名は `<prefix>.json`。
    pub prefix: String,
    /// 継ぐ先のテーマの名前。既定のテーマ(一覧の先頭)だけが `None`。
    pub extends: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub ty: Ty,
    /// テーマの一覧と同じ順の、解決済みの値(原始値は 1 個)。
    pub values: Vec<Val>,
    pub description: String,
}

/// 読み込んだトークンの全体。役割の値は、テーマごとに解決済み。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub themes: Vec<Theme>,
    pub primitives: BTreeMap<String, Token>,
    pub roles: BTreeMap<String, Token>,
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn theme_file(prefix: &str) -> String {
    format!("{prefix}.json")
}

/// JSON の木を、`a/b/c` の名前から葉(`$value` を持つ対象)への写像に平らにする。
fn flatten<'a>(
    node: &'a Value,
    path: &mut Vec<&'a str>,
    out: &mut BTreeMap<String, &'a Map<String, Value>>,
) -> Result<(), String> {
    let obj = node
        .as_object()
        .ok_or_else(|| format!("{}: 対象(object)でない", path.join("/")))?;
    if obj.contains_key("$value") {
        out.insert(path.join("/"), obj);
        return Ok(());
    }
    for (k, v) in obj {
        if k.starts_with('$') {
            continue;
        }
        if k.contains('/') || k.contains('.') {
            return Err(format!("名前に / と . は使えない: {k}"));
        }
        path.push(k);
        flatten(v, path, out)?;
        path.pop();
    }
    Ok(())
}

fn number_to_canon(n: &serde_json::Number) -> Result<String, String> {
    if let Some(i) = n.as_i64() {
        return Ok(i.to_string());
    }
    let f = n.as_f64().ok_or("数を読めない")?;
    Ok(format!("{f}"))
}

fn canon_to_number(s: &str) -> Result<Value, String> {
    if let Ok(i) = s.parse::<i64>() {
        return Ok(json!(i));
    }
    let f: f64 = s.parse().map_err(|_| format!("数でない: {s}"))?;
    if !f.is_finite() {
        return Err(format!("数でない: {s}"));
    }
    Ok(json!(f))
}

fn check_color(s: &str) -> Result<(), String> {
    let ok = (s.len() == 7 || s.len() == 9)
        && s.starts_with('#')
        && s[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c));
    if ok {
        Ok(())
    } else {
        Err(format!("色は #RRGGBB(大文字の 16 進)で書く: {s}"))
    }
}

/// 葉の `$value` を値にする。別名は `{primitive.a.b}`。
fn parse_value(name: &str, ty: Ty, v: &Value) -> Result<Val, String> {
    if let Some(s) = v.as_str() {
        if let Some(inner) = s
            .strip_prefix("{primitive.")
            .and_then(|r| r.strip_suffix('}'))
        {
            return Ok(Val::Alias(inner.replace('.', "/")));
        }
        if s.starts_with('{') && s.ends_with('}') && ty != Ty::String {
            return Err(format!("{name}: 別名は {{primitive.…}} だけを指せる: {s}"));
        }
    }
    let lit = match (ty, v) {
        (Ty::Color, Value::String(s)) => {
            check_color(s).map_err(|e| format!("{name}: {e}"))?;
            s.clone()
        }
        (Ty::Number, Value::Number(n)) => number_to_canon(n).map_err(|e| format!("{name}: {e}"))?,
        (Ty::String, Value::String(s)) => s.clone(),
        _ => return Err(format!("{name}: 型 {} に合わない値: {v}", ty.as_str())),
    };
    if lit.contains('\t') || lit.contains('\n') {
        return Err(format!("{name}: 値にタブと改行は使えない"));
    }
    Ok(Val::Lit(lit))
}

fn leaf_type(name: &str, leaf: &Map<String, Value>) -> Result<Ty, String> {
    let t = leaf
        .get("$type")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{name}: $type がない"))?;
    Ty::parse(t).map_err(|e| format!("{name}: {e}"))
}

fn leaf_description(leaf: &Map<String, Value>) -> String {
    leaf.get("$description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn parse_themes(core: &Value) -> Result<Vec<Theme>, String> {
    let list = core
        .pointer(&format!("/$extensions/{EXT}/themes"))
        .and_then(Value::as_array)
        .ok_or("core.json: $extensions.aero-tui.themes(テーマの一覧)がない")?;
    let mut themes = Vec::new();
    for t in list {
        let field = |k: &str| t.get(k).and_then(Value::as_str).map(str::to_string);
        let name = field("name").ok_or("テーマに name がない")?;
        let prefix = field("prefix").ok_or_else(|| format!("{name}: prefix がない"))?;
        // `core` は、中心のファイル名(core.json)と重なる。
        if prefix.is_empty()
            || prefix == "core"
            || !prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(format!(
                "{name}: prefix は英小文字・数字・ハイフンで書く: {prefix}"
            ));
        }
        themes.push(Theme {
            name,
            prefix,
            extends: field("extends"),
        });
    }
    if themes.is_empty() {
        return Err("テーマの一覧が空".into());
    }
    if themes[0].extends.is_some() {
        return Err(format!(
            "{}: 一覧の先頭(既定のテーマ)は extends を持てない",
            themes[0].name
        ));
    }
    for (i, t) in themes.iter().enumerate() {
        if themes[..i]
            .iter()
            .any(|o| o.name == t.name || o.prefix == t.prefix)
        {
            return Err(format!("{}: テーマの名前か prefix が重複している", t.name));
        }
        match &t.extends {
            None if i > 0 => {
                return Err(format!(
                    "{}: extends がない(既定のテーマは先頭の 1 つだけ)",
                    t.name
                ))
            }
            // 継ぐ先は、一覧で自分より前にあるテーマに限る(循環を書けない)。
            Some(e) if !themes[..i].iter().any(|o| &o.name == e) => {
                return Err(format!(
                    "{}: extends の先 {e} が、一覧の自分より前にない",
                    t.name
                ));
            }
            _ => {}
        }
    }
    Ok(themes)
}

/// `root` の下のトークンを読み、テーマごとの値を解決する。
pub fn load(root: &Path) -> Result<Tokens, String> {
    let dir = root.join(TOKENS_DIR);
    let core = read_json(&dir.join("core.json"))?;
    let themes = parse_themes(&core)?;

    let mut prim_leaves = BTreeMap::new();
    flatten(
        core.get("primitive").ok_or("core.json: primitive がない")?,
        &mut Vec::new(),
        &mut prim_leaves,
    )?;
    let mut primitives = BTreeMap::new();
    for (name, leaf) in &prim_leaves {
        let ty = leaf_type(name, leaf)?;
        let value = parse_value(name, ty, &leaf["$value"])?;
        primitives.insert(
            name.clone(),
            Token {
                ty,
                values: vec![value],
                description: leaf_description(leaf),
            },
        );
    }

    let mut core_leaves = BTreeMap::new();
    flatten(
        core.get("theme").ok_or("core.json: theme がない")?,
        &mut Vec::new(),
        &mut core_leaves,
    )?;
    let mut roles = BTreeMap::new();
    for (name, leaf) in &core_leaves {
        let ty = leaf_type(name, leaf)?;
        let value = parse_value(name, ty, &leaf["$value"])?;
        roles.insert(
            name.clone(),
            Token {
                ty,
                values: vec![value],
                description: leaf_description(leaf),
            },
        );
    }

    for (i, theme) in themes.iter().enumerate().skip(1) {
        let file = theme_file(&theme.prefix);
        let doc = read_json(&dir.join(&file))?;
        if doc.get("primitive").is_some() {
            return Err(format!("{file}: テーマは原始値(primitive)を持てない"));
        }
        let mut leaves = BTreeMap::new();
        if let Some(t) = doc.get("theme") {
            flatten(t, &mut Vec::new(), &mut leaves)?;
        }
        let parent = themes
            .iter()
            .position(|o| Some(&o.name) == theme.extends.as_ref())
            .expect("parse_themes が確かめた");
        for name in leaves.keys() {
            if !roles.contains_key(name) {
                return Err(format!("{file}: 中心にない役割は足せない: {name}"));
            }
        }
        for (name, token) in roles.iter_mut() {
            let inherited = token.values[parent].clone();
            let value = match leaves.get(name) {
                None => inherited,
                Some(leaf) => {
                    if leaf.contains_key("$type") && leaf_type(name, leaf)? != token.ty {
                        return Err(format!("{file}: {name}: 型が中心と違う"));
                    }
                    let v = parse_value(name, token.ty, &leaf["$value"])?;
                    if v == inherited {
                        return Err(format!(
                            "{file}: {name}: 継ぐ先({})と同じ値は書かない(差分だけを書く)",
                            themes[parent].name
                        ));
                    }
                    v
                }
            };
            debug_assert_eq!(token.values.len(), i);
            token.values.push(value);
        }
    }

    let tokens = Tokens {
        themes,
        primitives,
        roles,
    };
    tokens.validate()?;
    Ok(tokens)
}

impl Tokens {
    fn validate(&self) -> Result<(), String> {
        for (name, t) in self.primitives.iter().chain(self.roles.iter()) {
            if t.description.contains('\t') || t.description.contains('\n') {
                return Err(format!("{name}: 説明にタブと改行は使えない"));
            }
            for v in &t.values {
                if let Val::Alias(target) = v {
                    let p = self
                        .primitives
                        .get(target)
                        .ok_or_else(|| format!("{name}: 別名の先がない: {target}"))?;
                    if p.ty != t.ty {
                        return Err(format!("{name}: 別名の先 {target} と型が違う"));
                    }
                }
            }
        }
        // 原始値どうしの別名は 1 段まで(動きの役割 → 時間の値)。循環を書けないようにする。
        for (name, t) in &self.primitives {
            if let Val::Alias(target) = &t.values[0] {
                if matches!(self.primitives[target].values[0], Val::Alias(_)) {
                    return Err(format!(
                        "{name}: 別名の先 {target} が、さらに別名になっている"
                    ));
                }
            }
        }
        Ok(())
    }

    /// 別名をたどった、最終の値。
    pub fn resolve<'a>(&'a self, v: &'a Val) -> &'a str {
        match v {
            Val::Lit(s) => s,
            Val::Alias(name) => self.resolve(&self.primitives[name].values[0]),
        }
    }

    fn role_value(&self, name: &str, theme: usize) -> Result<&str, String> {
        let t = self
            .roles
            .get(name)
            .ok_or_else(|| format!("役割がない: {name}"))?;
        Ok(self.resolve(&t.values[theme]))
    }

    fn primitive_value(&self, name: &str) -> Result<&str, String> {
        let t = self
            .primitives
            .get(name)
            .ok_or_else(|| format!("原始値がない: {name}"))?;
        Ok(self.resolve(&t.values[0]))
    }
}

// ---- 正規形(Figma の変数と照合する形) ----

fn canon_value(v: &Val) -> String {
    match v {
        Val::Lit(s) => s.clone(),
        Val::Alias(name) => format!("{{primitive:{name}}}"),
    }
}

/// 正規形の行(並べ替え済み)。先頭の 2 行は、コレクションごとのモード名。
pub fn canon_lines(t: &Tokens) -> Vec<String> {
    let mut lines = vec![
        "@modes\tprimitive\tvalue".to_string(),
        format!(
            "@modes\ttheme\t{}",
            t.themes
                .iter()
                .map(|x| x.name.as_str())
                .collect::<Vec<_>>()
                .join("\t")
        ),
    ];
    for (collection, map) in [("primitive", &t.primitives), ("theme", &t.roles)] {
        for (name, tok) in map {
            let mut cols = vec![
                collection.to_string(),
                name.clone(),
                tok.ty.as_str().to_string(),
            ];
            cols.extend(tok.values.iter().map(canon_value));
            cols.push(tok.description.clone());
            lines.push(cols.join("\t"));
        }
    }
    lines.sort();
    lines
}

/// FNV-1a(32 bit)。Figma の側のスクリプト(JavaScript の `charCodeAt`)と同じく、UTF-16 の符号単位を 1 つずつ混ぜる。
pub fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for unit in s.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(16_777_619);
    }
    h
}

/// 行の鍵(`collection|name`。モードの行は `@modes|collection`)。
pub fn line_key(line: &str) -> String {
    let mut it = line.split('\t');
    format!("{}|{}", it.next().unwrap_or(""), it.next().unwrap_or(""))
}

/// 正規形の行から、トークンの全体を組む。テーマの一覧(prefix・extends)は、手元の一覧 `themes` から引く。
pub fn from_canon(lines: &[String], themes: &[Theme]) -> Result<Tokens, String> {
    let mut modes: Option<Vec<&str>> = None;
    let mut primitives = BTreeMap::new();
    let mut roles = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for line in lines {
        if !seen.insert(line_key(line)) {
            return Err(format!("同じ名前の行が 2 つある: {}", line_key(line)));
        }
        let cols: Vec<&str> = line.split('\t').collect();
        match cols.as_slice() {
            ["@modes", "primitive", "value"] => {}
            ["@modes", "theme", rest @ ..] => modes = Some(rest.to_vec()),
            ["@modes", ..] => return Err(format!("知らないコレクションかモード: {line}")),
            _ => {}
        }
    }
    let modes = modes.ok_or("正規形に、theme のモードの行がない")?;
    let expect: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
    if modes != expect {
        return Err(format!(
            "Figma のモード {modes:?} が、手元のテーマの一覧 {expect:?} と違う。テーマを足す・消す・改名するときは、先に core.json の一覧を直す"
        ));
    }
    let parse = |ty: Ty, raw: &str, name: &str| -> Result<Val, String> {
        if let Some(inner) = raw
            .strip_prefix("{primitive:")
            .and_then(|r| r.strip_suffix('}'))
        {
            return Ok(Val::Alias(inner.to_string()));
        }
        match ty {
            Ty::Color => check_color(raw).map_err(|e| format!("{name}: {e}"))?,
            Ty::Number => {
                canon_to_number(raw).map_err(|e| format!("{name}: {e}"))?;
            }
            Ty::String => {}
        }
        Ok(Val::Lit(raw.to_string()))
    };
    for line in lines {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols[0] == "@modes" {
            continue;
        }
        let (map, n) = match cols[0] {
            "primitive" => (&mut primitives, 1),
            "theme" => (&mut roles, themes.len()),
            other => return Err(format!("知らないコレクション: {other}")),
        };
        if cols.len() != n + 4 {
            return Err(format!(
                "列の数が合わない({} 列。{} 列のはず): {}",
                cols.len(),
                n + 4,
                line_key(line)
            ));
        }
        let name = cols[1];
        if name
            .split('/')
            .any(|seg| seg.is_empty() || seg.starts_with('$') || seg.contains('.'))
        {
            return Err(format!("名前を JSON の木にできない: {name}"));
        }
        let ty = Ty::parse(cols[2]).map_err(|e| format!("{name}: {e}"))?;
        let values = cols[3..3 + n]
            .iter()
            .map(|raw| parse(ty, raw, name))
            .collect::<Result<Vec<_>, _>>()?;
        map.insert(
            name.to_string(),
            Token {
                ty,
                values,
                description: cols[3 + n].to_string(),
            },
        );
    }
    let tokens = Tokens {
        themes: themes.to_vec(),
        primitives,
        roles,
    };
    tokens.validate()?;
    Ok(tokens)
}

// ---- 書き出し(トークンのファイル) ----

fn value_json(ty: Ty, v: &Val) -> Result<Value, String> {
    Ok(match v {
        Val::Alias(name) => json!(format!("{{primitive.{}}}", name.replace('/', "."))),
        Val::Lit(s) if ty == Ty::Number => canon_to_number(s)?,
        Val::Lit(s) => json!(s),
    })
}

fn insert_leaf(tree: &mut Map<String, Value>, name: &str, leaf: Value) {
    let mut parts: Vec<&str> = name.split('/').collect();
    let last = parts.pop().expect("名前は空でない");
    let mut node = tree;
    for p in parts {
        node = node
            .entry(p.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("葉と枝が同じ名前を持たない");
    }
    node.insert(last.to_string(), leaf);
}

fn leaf(ty: Option<Ty>, value: Value, description: &str) -> Value {
    let mut m = Map::new();
    if !description.is_empty() {
        m.insert("$description".into(), json!(description));
    }
    if let Some(ty) = ty {
        m.insert("$type".into(), json!(ty.as_str()));
    }
    m.insert("$value".into(), value);
    Value::Object(m)
}

/// トークンのファイルの中身(ファイル名 → JSON の文字列)。テーマのファイルは、継ぐ先から変える値だけを持つ。
pub fn to_files(t: &Tokens) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    let mut primitive = Map::new();
    for (name, tok) in &t.primitives {
        insert_leaf(
            &mut primitive,
            name,
            leaf(
                Some(tok.ty),
                value_json(tok.ty, &tok.values[0])?,
                &tok.description,
            ),
        );
    }
    let mut core_theme = Map::new();
    for (name, tok) in &t.roles {
        insert_leaf(
            &mut core_theme,
            name,
            leaf(
                Some(tok.ty),
                value_json(tok.ty, &tok.values[0])?,
                &tok.description,
            ),
        );
    }
    let themes: Vec<Value> = t
        .themes
        .iter()
        .map(|th| match &th.extends {
            Some(e) => json!({ "name": th.name, "prefix": th.prefix, "extends": e }),
            None => json!({ "name": th.name, "prefix": th.prefix }),
        })
        .collect();
    let core = json!({
        "$description": "Aero TUI の中心。原始値(primitive)と、役割の集合(theme。既定のテーマの値)と、テーマの一覧。生成物: aero-themes import が Figma の変数から書く。手で直したら aero-themes render で設定を作り直す。",
        "$extensions": { EXT: { "themes": themes } },
        "primitive": primitive,
        "theme": core_theme,
    });
    files.insert("core.json".to_string(), pretty(&core));
    for (i, th) in t.themes.iter().enumerate().skip(1) {
        let parent = t
            .themes
            .iter()
            .position(|o| Some(&o.name) == th.extends.as_ref())
            .ok_or_else(|| format!("{}: extends の先がない", th.name))?;
        let mut tree = Map::new();
        for (name, tok) in &t.roles {
            if tok.values[i] != tok.values[parent] {
                insert_leaf(
                    &mut tree,
                    name,
                    leaf(None, value_json(tok.ty, &tok.values[i])?, ""),
                );
            }
        }
        let doc = json!({
            "$description": format!("Aero TUI のテーマ {}。{} から変える値だけを持つ(役割の追加・削除はできない)。", th.name, t.themes[parent].name),
            "theme": tree,
        });
        files.insert(theme_file(&th.prefix), pretty(&doc));
    }
    Ok(files)
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("JSON にできる");
    s.push('\n');
    s
}

/// トークンのファイルを書く。一覧にないテーマのファイルが残っていれば消す。
pub fn write_files(root: &Path, t: &Tokens) -> Result<Vec<PathBuf>, String> {
    let dir = root.join(TOKENS_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let files = to_files(t)?;
    let mut written = Vec::new();
    for (name, text) in &files {
        let path = dir.join(name);
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        written.push(path);
    }
    for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".json") && !files.contains_key(&name) {
            fs::remove_file(entry.path()).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(written)
}

// ---- 生成(Tailwind の設定) ----

fn px(s: &str) -> String {
    format!("{s}px")
}

fn js_str(s: &str) -> Result<String, String> {
    if s.contains('\'') || s.contains('\\') {
        return Err(format!("値に ' と \\ は使えない: {s}"));
    }
    Ok(format!("'{s}'"))
}

/// 役割の名前を、群(`color` など)の下の名前で集める。`type` は、文字の名前(`display-lg`)まで。
fn group_names(t: &Tokens, group: &str) -> Vec<String> {
    let prefix = format!("{group}/");
    let mut set = BTreeSet::new();
    for name in t.roles.keys() {
        if let Some(rest) = name.strip_prefix(&prefix) {
            set.insert(rest.split('/').next().unwrap_or(rest).to_string());
        }
    }
    set.into_iter().collect()
}

/// 設定の鍵。既定のテーマは接頭辞なし(`default` は Tailwind の `DEFAULT`)。ほかのテーマは `<prefix>-<役割>`。
fn key(t: &Tokens, theme: usize, role: &str) -> String {
    if theme == 0 {
        if role == "default" {
            "DEFAULT".to_string()
        } else {
            role.to_string()
        }
    } else {
        format!("{}-{role}", t.themes[theme].prefix)
    }
}

/// Tailwind の設定(`config/web/aero.tailwind.config.cjs`)の中身。
pub fn render_config(t: &Tokens) -> Result<String, String> {
    let mut o = String::new();
    let w = &mut o;
    writeln!(w, "/** @type {{import('tailwindcss').Config}} */").unwrap();
    writeln!(w, "// 生成物。手で編集しない。正本は config/web/themes/*.json で、`aero-themes render` が作る").unwrap();
    writeln!(w, "// (コミットした内容との一致を、`cargo test -p aero-themes` が確かめる。手順は config/web/themes/README.md)。").unwrap();
    writeln!(w, "// 色は `<テーマ>-<役割>`。形・余白・書体・文字は、接頭辞なしが既定のテーマ({})で、ほかは `<テーマ>-<役割>`。", t.themes[0].name).unwrap();
    writeln!(w, "globalThis.tailwind = globalThis.tailwind || {{}};").unwrap();
    writeln!(w, "globalThis.tailwind.config = {{").unwrap();
    writeln!(w, "  darkMode: 'class',").unwrap();
    writeln!(w, "  theme: {{").unwrap();
    writeln!(w, "    extend: {{").unwrap();

    writeln!(w, "      colors: {{").unwrap();
    let colors = group_names(t, "color");
    for (i, th) in t.themes.iter().enumerate() {
        writeln!(w, "        // {}", th.name).unwrap();
        for role in &colors {
            let v = t.role_value(&format!("color/{role}"), i)?;
            writeln!(w, "        '{}-{role}': {},", th.prefix, js_str(v)?).unwrap();
        }
    }
    writeln!(w, "      }},").unwrap();

    for (section, group) in [("borderRadius", "radius"), ("spacing", "spacing")] {
        writeln!(w, "      {section}: {{").unwrap();
        let names = group_names(t, group);
        for i in 0..t.themes.len() {
            for role in &names {
                let v = t.role_value(&format!("{group}/{role}"), i)?;
                writeln!(w, "        '{}': {},", key(t, i, role), js_str(&px(v))?).unwrap();
            }
        }
        writeln!(w, "      }},").unwrap();
    }

    writeln!(w, "      fontFamily: {{").unwrap();
    let fonts = group_names(t, "font");
    for i in 0..t.themes.len() {
        for role in &fonts {
            let family = t.role_value(&format!("font/{role}"), i)?;
            if family.contains('"') {
                return Err(format!("font/{role}: 書体名に \" は使えない: {family}"));
            }
            let mut stack = vec![js_str(&format!("\"{family}\""))?];
            for part in t
                .role_value(&format!("font-fallback/{role}"), i)?
                .split(", ")
            {
                stack.push(js_str(part)?);
            }
            writeln!(w, "        '{}': [{}],", key(t, i, role), stack.join(", ")).unwrap();
        }
    }
    writeln!(w, "      }},").unwrap();

    writeln!(w, "      fontSize: {{").unwrap();
    let types = group_names(t, "type");
    for i in 0..t.themes.len() {
        for name in &types {
            let f = |field: &str| t.role_value(&format!("type/{name}/{field}"), i);
            writeln!(
                w,
                "        '{}': [{}, {{ lineHeight: {}, letterSpacing: {}, fontWeight: {} }}],",
                key(t, i, name),
                js_str(&px(f("size")?))?,
                js_str(&px(f("line-height")?))?,
                js_str(&px(f("letter-spacing")?))?,
                js_str(f("weight")?)?,
            )
            .unwrap();
        }
    }
    writeln!(w, "      }},").unwrap();

    // 動きは中心の値(原始値の側の役割)。テーマは変えない。
    let mut motions = BTreeSet::new();
    for name in t.primitives.keys() {
        if let Some(rest) = name.strip_prefix("motion/duration/") {
            motions.insert(rest.to_string());
        }
    }
    for (section, kind, unit) in [
        ("transitionDuration", "duration", "ms"),
        ("transitionDelay", "delay", "ms"),
        ("transitionTimingFunction", "easing", ""),
    ] {
        writeln!(w, "      {section}: {{").unwrap();
        for m in &motions {
            let v = t.primitive_value(&format!("motion/{kind}/{m}"))?;
            writeln!(w, "        '{m}': {},", js_str(&format!("{v}{unit}"))?).unwrap();
        }
        writeln!(w, "      }},").unwrap();
    }

    writeln!(w, "    }},").unwrap();
    writeln!(w, "  }},").unwrap();
    writeln!(w, "}};").unwrap();
    writeln!(
        w,
        "if (typeof module !== 'undefined') module.exports = globalThis.tailwind.config;"
    )
    .unwrap();
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Tokens {
        let themes = vec![
            Theme {
                name: "Daylight".into(),
                prefix: "daylight".into(),
                extends: None,
            },
            Theme {
                name: "Night".into(),
                prefix: "night".into(),
                extends: Some("Daylight".into()),
            },
            Theme {
                name: "Deep Sea".into(),
                prefix: "deep-sea".into(),
                extends: Some("Night".into()),
            },
        ];
        let lines: Vec<String> = [
            "@modes\tprimitive\tvalue",
            "@modes\ttheme\tDaylight\tNight\tDeep Sea",
            "primitive\tduration/100\tnumber\t100\t",
            "primitive\teasing/out\tstring\tease-out\t",
            "primitive\tfont-family/mono\tstring\tIBM Plex Mono\t",
            "primitive\tmotion/delay/state\tnumber\t0\t",
            "primitive\tmotion/duration/state\tnumber\t{primitive:duration/100}\t動き",
            "primitive\tmotion/easing/state\tstring\t{primitive:easing/out}\t",
            "primitive\tradius/4\tnumber\t4\t",
            "primitive\tradius/8\tnumber\t8\t",
            "theme\tcolor/primary\tcolor\t#005182\t#98CBFF\t#8ED5FF\t",
            "theme\tcolor/surface\tcolor\t#F5FAFD\t#0F1416\t#0F1416\t",
            "theme\tfont-fallback/label\tstring\tsans-serif\tsans-serif\t\"Noto Sans JP\", sans-serif\t",
            "theme\tfont/label\tstring\t{primitive:font-family/mono}\t{primitive:font-family/mono}\t{primitive:font-family/mono}\t",
            "theme\tradius/default\tnumber\t{primitive:radius/8}\t{primitive:radius/8}\t{primitive:radius/4}\t",
            "theme\tspacing/gutter\tnumber\t12\t12\t12\t",
            "theme\ttype/body/letter-spacing\tnumber\t-0.75\t-0.75\t0.1\t",
            "theme\ttype/body/line-height\tnumber\t21\t21\t21\t",
            "theme\ttype/body/size\tnumber\t14\t14\t14\t",
            "theme\ttype/body/weight\tnumber\t400\t400\t400\t",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        from_canon(&lines, &themes).unwrap()
    }

    #[test]
    fn fnv1a_matches_the_javascript_side() {
        // node -e で、Figma の側と同じ式(charCodeAt を 1 つずつ混ぜる)を計算した値。
        assert_eq!(fnv1a(""), 2_166_136_261);
        assert_eq!(fnv1a("a"), 3_826_002_220);
        assert_eq!(
            fnv1a("theme\tcolor/primary\tcolor\t#005182\t動き"),
            4_267_355_064
        );
    }

    #[test]
    fn files_round_trip_to_the_same_canonical_lines() {
        let t = sample();
        let dir = tempfile::tempdir().unwrap();
        write_files(dir.path(), &t).unwrap();
        let loaded = load(dir.path()).unwrap();
        assert_eq!(loaded, t);
        assert_eq!(canon_lines(&loaded), canon_lines(&t));
    }

    #[test]
    fn theme_files_hold_only_the_values_that_differ_from_the_parent() {
        let files = to_files(&sample()).unwrap();
        let night: Value = serde_json::from_str(&files["night.json"]).unwrap();
        // Night は、色の 2 つだけが Daylight と違う。
        assert_eq!(
            night["theme"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["color"]
        );
        let deep: Value = serde_json::from_str(&files["deep-sea.json"]).unwrap();
        // Deep Sea は Night を継ぐ。surface は Night と同じなので書かない。
        assert!(deep["theme"]["color"].get("surface").is_none());
        assert_eq!(deep["theme"]["color"]["primary"]["$value"], "#8ED5FF");
        assert_eq!(
            deep["theme"]["radius"]["default"]["$value"],
            "{primitive.radius.4}"
        );
    }

    #[test]
    fn a_theme_cannot_add_a_role_or_repeat_the_parent_value() {
        let t = sample();
        let dir = tempfile::tempdir().unwrap();
        write_files(dir.path(), &t).unwrap();
        let path = dir.path().join(TOKENS_DIR).join("night.json");
        fs::write(
            &path,
            r##"{"theme":{"color":{"brand":{"$value":"#000000"}}}}"##,
        )
        .unwrap();
        assert!(load(dir.path())
            .unwrap_err()
            .contains("中心にない役割は足せない"));
        fs::write(
            &path,
            r##"{"theme":{"color":{"primary":{"$value":"#005182"}}}}"##,
        )
        .unwrap();
        assert!(load(dir.path()).unwrap_err().contains("差分だけを書く"));
    }

    #[test]
    fn modes_must_match_the_declared_theme_list() {
        let t = sample();
        let mut lines = canon_lines(&t);
        lines[1] = "@modes\ttheme\tDaylight\tNight\tAbyss".into();
        assert!(from_canon(&lines, &t.themes)
            .unwrap_err()
            .contains("手元のテーマの一覧"));
    }

    #[test]
    fn config_uses_theme_prefixes_and_keeps_the_default_theme_unprefixed() {
        let c = render_config(&sample()).unwrap();
        assert!(c.contains("'daylight-primary': '#005182',"));
        assert!(c.contains("'deep-sea-primary': '#8ED5FF',"));
        assert!(c.contains("'DEFAULT': '8px',"));
        assert!(c.contains("'deep-sea-default': '4px',"));
        assert!(c.contains("'label': ['\"IBM Plex Mono\"', 'sans-serif'],"));
        assert!(c.contains(
            "'deep-sea-label': ['\"IBM Plex Mono\"', '\"Noto Sans JP\"', 'sans-serif'],"
        ));
        assert!(c.contains("'body': ['14px', { lineHeight: '21px', letterSpacing: '-0.75px', fontWeight: '400' }],"));
        assert!(c.contains("'state': '100ms',"));
        assert!(c.contains("'state': 'ease-out',"));
    }
}
