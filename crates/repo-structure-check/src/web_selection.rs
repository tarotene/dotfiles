//! 選び方の対応表の不変条件: `vendor/design/web/selection.toml` は、作業の種類ごとに、ブラウザ標準・共有の部品・
//! 外部ライブラリ(同梱するファイル、または npm のパッケージ)・手書き・使わない、のどれを選ぶかを、
//! 閉じた語彙で持つ(ADR-1703)。
//!
//! - 表のキーと値は閉じている。未知のキー・語彙の外の `way`・`reason`・重複した `id` は失敗する。
//! - `platform` の行は、`baseline = "widely"` を持つ。Widely available でない機能は、標準の行にできない。
//! - `shared` の行は、正本の `web/` の下の、実在するファイルを `files` に持つ(このリポジトリでは、複写の置き場 `vendor/design/` の下で確かめる)。
//! - `external` の行は、版(`pin`)と、同梱するファイルの `sha256`(64 桁の 16 進)を持つ。
//! - `package` の行は、npm のパッケージの名前(`package`)・完全な版(`pin`。`MAJOR.MINOR.PATCH` だけ)・
//!   ロックファイルの `integrity`(`sha512-` と base64)を持つ。同じ `package` を持つ行は、同じ `pin` と
//!   `integrity` を持つ(単一の正本)。
//! - `not-used` の行は、`reason` が `requirement` なら、`page-types.toml` に実在する要件の ID を `req` に持ち、
//!   `no-surface` なら `req` を持たない。
//! - `handwritten` の行は、`reason = "few-surfaces"` を持つ。
//! - 行ごとに、書けるキーが決まっている(`platform` の行に `files` を書けない、など)。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use toml::{Table, Value};

use crate::manifest::Violation;

/// 正本の複写の置き場(リポジトリのルートから。`design-pin.toml` が固定する)。対応表の `files` は、この下の相対パス。
pub const DESIGN_ROOT: &str = "vendor/design";
/// 対応表のパス(リポジトリのルートから)。
pub const SELECTION_PATH: &str = "vendor/design/web/selection.toml";
/// 要件の一覧のパス(`not-used` の `req` の突き合わせ先)。
pub const PAGE_TYPES_PATH: &str = "vendor/design/web/page-types.toml";

/// 選び方(`way`)の語彙。
const WAYS: [&str; 6] = [
    "platform",
    "shared",
    "external",
    "package",
    "handwritten",
    "not-used",
];
/// 理由(`reason`)の語彙。
const REASONS: [&str; 3] = ["requirement", "no-surface", "few-surfaces"];
/// 行が持てるキーの全体。
const TASK_KEYS: [&str; 13] = [
    "id",
    "title",
    "way",
    "use",
    "baseline",
    "files",
    "pin",
    "sha256",
    "package",
    "integrity",
    "reason",
    "req",
    "note",
];

fn violation(path: &str, detail: String) -> Violation {
    Violation {
        subject: path.to_string(),
        detail,
    }
}

/// `way` ごとの、必須のキーと、書いてよいキー(必須を除く)。
fn keys_of(way: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match way {
        "platform" => (&["use", "baseline"], &["note"]),
        "shared" => (&["use", "files"], &["note"]),
        "external" => (&["use", "pin", "sha256"], &["note"]),
        "package" => (&["use", "package", "pin", "integrity"], &["note"]),
        "handwritten" => (&["reason"], &["use", "note"]),
        // `not-used` の `req` は、`reason = "requirement"` のときだけ(別に検査する)。
        _ => (&["reason"], &["req", "note"]),
    }
}

fn string_of<'a>(task: &'a Table, key: &str) -> Option<&'a str> {
    match task.get(key) {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn is_kebab(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// npm のパッケージ名: `name` か `@scope/name`。各部分は小文字・数字・`-`・`.`・`_`・`~` で、`.` と `_` で始めない。
fn is_npm_name(s: &str) -> bool {
    fn part(p: &str) -> bool {
        !p.is_empty()
            && !p.starts_with(['.', '_'])
            && p.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_' | '~')
            })
    }
    match s.strip_prefix('@') {
        Some(rest) => {
            matches!(rest.split_once('/'), Some((scope, name)) if part(scope) && part(name))
        }
        None => part(s),
    }
}

/// 完全な版: `MAJOR.MINOR.PATCH` の 3 つの数だけ(範囲・タグ・プレリリースは書けない。先頭の 0 も書けない)。
fn is_exact_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars().all(|c| c.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
        })
}

/// npm のロックファイルの `integrity`: `sha512-` と、64 バイトの base64(88 文字。末尾は `==`)。
fn is_sha512_integrity(s: &str) -> bool {
    let Some(b64) = s.strip_prefix("sha512-") else {
        return false;
    };
    b64.is_ascii()
        && b64.len() == 88
        && b64.ends_with("==")
        && b64[..86]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
}

/// 文字列だけの配列を取る。配列でない・文字列でない要素があれば `None`。
fn string_array(task: &Table, key: &str) -> Option<Vec<String>> {
    let Some(Value::Array(items)) = task.get(key) else {
        return None;
    };
    items
        .iter()
        .map(|v| match v {
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// 要件の一覧(`page-types.toml`)から、要件の ID の集合を取る。
pub fn requirement_ids(page_types: &str) -> Result<BTreeSet<String>, String> {
    let table: Table = page_types
        .parse()
        .map_err(|e| format!("{PAGE_TYPES_PATH} を TOML として読めない: {e}"))?;
    let mut out = BTreeSet::new();
    let Some(Value::Array(types)) = table.get("type") else {
        return Err(format!("{PAGE_TYPES_PATH} に `[[type]]` がない"));
    };
    for t in types {
        let Value::Table(t) = t else { continue };
        let Some(Value::Array(reqs)) = t.get("requirement") else {
            continue;
        };
        for r in reqs {
            if let Value::Table(r) = r {
                if let Some(id) = string_of(r, "id") {
                    out.insert(id.to_string());
                }
            }
        }
    }
    Ok(out)
}

/// 対応表の文字列を検査する。`requirement_ids` は要件の ID の集合、`exists` は、リポジトリのルートからの
/// 相対パスが実在するファイルかを返す。
pub fn check_selection(
    path: &str,
    text: &str,
    requirement_ids: &BTreeSet<String>,
    exists: &dyn Fn(&str) -> bool,
) -> Vec<Violation> {
    let table: Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return vec![violation(path, format!("TOML として読めない: {e}"))],
    };
    let mut out = Vec::new();
    for key in table.keys() {
        if key != "task" {
            out.push(violation(
                path,
                format!("未知のキー `{key}` がある(表の先頭に書けるのは `[[task]]` だけ)"),
            ));
        }
    }
    let Some(Value::Array(tasks)) = table.get("task") else {
        out.push(violation(path, "`[[task]]` が 1 つもない".to_string()));
        return out;
    };
    if tasks.is_empty() {
        out.push(violation(path, "`[[task]]` が 1 つもない".to_string()));
    }

    let mut seen: BTreeSet<String> = BTreeSet::new();
    // `package` の行ごとの (版, integrity, 最初に書いた行の id)。同じ package の行は、同じ値を持つ。
    let mut packages: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    for (i, task) in tasks.iter().enumerate() {
        let Value::Table(task) = task else {
            out.push(violation(
                path,
                format!("{} 番目の `task` が表でない", i + 1),
            ));
            continue;
        };
        let id = string_of(task, "id").unwrap_or("");
        let label = if id.is_empty() {
            format!("{} 番目の task", i + 1)
        } else {
            format!("task `{id}`")
        };
        let mut bad = |detail: String| out.push(violation(path, format!("{label}: {detail}")));

        for key in task.keys() {
            if !TASK_KEYS.contains(&key.as_str()) {
                bad(format!("未知のキー `{key}` がある"));
            }
        }
        if id.is_empty() {
            bad("`id` がない(文字列で書く)".to_string());
        } else {
            if !is_kebab(id) {
                bad("`id` は小文字・数字・`-` だけで、小文字で始める".to_string());
            }
            if !seen.insert(id.to_string()) {
                bad("`id` が重複している".to_string());
            }
        }
        if string_of(task, "title").is_none_or(|t| t.trim().is_empty()) {
            bad("`title` がない、または空".to_string());
        }
        let Some(way) = string_of(task, "way") else {
            bad("`way` がない".to_string());
            continue;
        };
        if !WAYS.contains(&way) {
            bad(format!("`way = \"{way}\"` は語彙の外(使えるのは {WAYS:?})"));
            continue;
        }

        let (required, optional) = keys_of(way);
        for key in required {
            if !task.contains_key(*key) {
                bad(format!("`way = \"{way}\"` の行には `{key}` が必要"));
            }
        }
        for key in task.keys() {
            let k = key.as_str();
            let base = ["id", "title", "way"].contains(&k);
            if TASK_KEYS.contains(&k) && !base && !required.contains(&k) && !optional.contains(&k) {
                bad(format!("`{key}` は、`way = \"{way}\"` の行には書けない"));
            }
        }
        // 文字列であるべき欄が文字列でない形も拒否する。
        for key in ["use", "note", "pin", "package", "integrity"] {
            if task.contains_key(key) && string_of(task, key).is_none_or(|s| s.trim().is_empty()) {
                bad(format!("`{key}` は、空でない文字列で書く"));
            }
        }

        match way {
            "platform" => {
                let baseline = string_of(task, "baseline").unwrap_or("");
                if baseline != "widely" {
                    bad(format!(
                        "`baseline = \"{baseline}\"`: Baseline が widely でない機能は、platform の行にできない(使えるのは `widely` だけ)"
                    ));
                }
            }
            "shared" => match string_array(task, "files") {
                Some(files) if !files.is_empty() => {
                    for f in files {
                        if !f.starts_with("web/") || f.split('/').any(|seg| seg == "..") {
                            bad(format!(
                                "`files` の `{f}` は、正本の `web/` の下のファイルでない"
                            ));
                        } else if !exists(&f) {
                            bad(format!("`files` の `{f}` が実在しない"));
                        }
                    }
                }
                _ => bad("`files` は、空でない文字列の配列で書く".to_string()),
            },
            "external" => {
                if !string_of(task, "sha256").is_some_and(is_sha256) {
                    bad("`sha256` は、64 桁の小文字の 16 進で書く".to_string());
                }
            }
            "package" => {
                let package = string_of(task, "package").unwrap_or("");
                let pin = string_of(task, "pin").unwrap_or("");
                let integrity = string_of(task, "integrity").unwrap_or("");
                if !is_npm_name(package) {
                    bad("`package` は、npm のパッケージ名(`name` か `@scope/name`。小文字・数字・`-`・`.`・`_`・`~`)で書く".to_string());
                }
                if !is_exact_version(pin) {
                    bad(format!(
                        "`pin = \"{pin}\"`: 完全な版(`MAJOR.MINOR.PATCH` の 3 つの数だけ)で書く。範囲・タグ・プレリリースは書けない"
                    ));
                }
                if !is_sha512_integrity(integrity) {
                    bad("`integrity` は、ロックファイルの値(`sha512-` と、88 文字の base64。末尾は `==`)で書く".to_string());
                }
                match packages.get(package) {
                    Some((p, i, first)) if p != pin || i != integrity => bad(format!(
                        "`package = \"{package}\"` の `pin`・`integrity` が、task `{first}` と食い違う(同じ package は、同じ版と integrity を持つ)"
                    )),
                    Some(_) => {}
                    None => {
                        packages.insert(
                            package.to_string(),
                            (pin.to_string(), integrity.to_string(), id.to_string()),
                        );
                    }
                }
            }
            "handwritten" => {
                let reason = string_of(task, "reason").unwrap_or("");
                if reason != "few-surfaces" {
                    bad(format!(
                        "`reason = \"{reason}\"`: handwritten の理由は `few-surfaces` だけ"
                    ));
                }
            }
            _ => {
                let reason = string_of(task, "reason").unwrap_or("");
                if !REASONS.contains(&reason) || reason == "few-surfaces" {
                    bad(format!(
                        "`reason = \"{reason}\"`: not-used の理由は `requirement` か `no-surface`"
                    ));
                } else if reason == "requirement" {
                    match string_array(task, "req") {
                        Some(reqs) if !reqs.is_empty() => {
                            for r in reqs {
                                if !requirement_ids.contains(&r) {
                                    bad(format!(
                                        "`req` の `{r}` が `{PAGE_TYPES_PATH}` に実在しない"
                                    ));
                                }
                            }
                        }
                        _ => bad(
                            "`reason = \"requirement\"` の行には、要件の ID の配列 `req` が必要"
                                .to_string(),
                        ),
                    }
                } else if task.contains_key("req") {
                    bad("`reason = \"no-surface\"` の行に `req` は書けない".to_string());
                }
            }
        }
    }
    out
}

/// ツリーの対応表を、要件の一覧と、共有のファイルの実在に突き合わせて検査する。
pub fn check_tree(root: &Path) -> Result<Vec<Violation>, String> {
    let read = |rel: &str| {
        let p = root.join(rel);
        fs::read_to_string(&p).map_err(|e| format!("{} を読めない: {e}", p.display()))
    };
    let text = read(SELECTION_PATH)?;
    let ids = requirement_ids(&read(PAGE_TYPES_PATH)?)?;
    // `files` は、正本のリポジトリの中の相対パス(`web/…`)。このリポジトリでは、複写の置き場の下にある。
    Ok(check_selection(SELECTION_PATH, &text, &ids, &|rel| {
        root.join(DESIGN_ROOT).join(rel).is_file()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
[[task]]
id = "dialog"
title = "ダイアログ"
way = "platform"
use = "`<dialog>`"
baseline = "widely"

[[task]]
id = "buttons"
title = "ボタン"
way = "shared"
use = "`.btn`"
files = ["web/specimen.input.css"]

[[task]]
id = "chart-lib"
title = "グラフ(外部)"
way = "external"
use = "chart"
pin = "1.2.3"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"

[[task]]
id = "app-form-validation"
title = "フォームの検証(app の面)"
way = "package"
use = "`@mantine/form` の `useForm`"
package = "@mantine/form"
pin = "9.8.3"
integrity = "sha512-p6T0dKNiD82X2U3rllxYTC6SbRbsLyazWr2xgzVoTSLkKnYL07U+EiPulyK6r+SrkgWZ2WB9j/wBF9DCP3BrQQ=="

[[task]]
id = "tabs"
title = "タブ"
way = "handwritten"
reason = "few-surfaces"

[[task]]
id = "toast"
title = "トースト"
way = "not-used"
reason = "requirement"
req = ["F3"]

[[task]]
id = "drawer"
title = "引き出し"
way = "not-used"
reason = "no-surface"
"#;

    fn ids() -> BTreeSet<String> {
        ["F3", "C8"].iter().map(|s| s.to_string()).collect()
    }

    fn details(text: &str) -> String {
        check_selection(SELECTION_PATH, text, &ids(), &|p| {
            p == "web/specimen.input.css"
        })
        .iter()
        .map(|v| v.detail.clone())
        .collect::<Vec<_>>()
        .join("\n")
    }

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn a_table_with_every_way_is_clean() {
        assert_eq!(details(GOOD), "");
    }

    #[test]
    fn the_real_table_passes() {
        let vs = check_tree(&root()).expect("read the tree");
        let report: Vec<String> = vs.iter().map(ToString::to_string).collect();
        assert!(vs.is_empty(), "{}", report.join("\n"));
    }

    #[test]
    fn a_way_outside_the_vocabulary_is_reported() {
        let d = details(&GOOD.replace("way = \"platform\"", "way = \"library\""));
        assert!(d.contains("語彙の外"), "{d}");
    }

    #[test]
    fn a_platform_row_must_be_widely_available() {
        let d = details(&GOOD.replace("baseline = \"widely\"", "baseline = \"newly\""));
        assert!(
            d.contains("widely でない機能は、platform の行にできない"),
            "{d}"
        );
    }

    #[test]
    fn a_platform_row_without_a_baseline_is_reported() {
        let d = details(&GOOD.replace("baseline = \"widely\"\n", ""));
        assert!(d.contains("`baseline` が必要"), "{d}");
    }

    #[test]
    fn a_shared_row_must_name_an_existing_file_under_config_web() {
        let missing = details(&GOOD.replace("web/specimen.input.css", "web/gone.css"));
        assert!(missing.contains("が実在しない"), "{missing}");
        let outside = details(&GOOD.replace("web/specimen.input.css", "docs/a.css"));
        assert!(
            outside.contains("正本の `web/` の下のファイルでない"),
            "{outside}"
        );
    }

    #[test]
    fn an_external_row_needs_a_pin_and_a_sha256() {
        let no_pin = details(&GOOD.replace("pin = \"1.2.3\"\n", ""));
        assert!(no_pin.contains("`pin` が必要"), "{no_pin}");
        let bad_hash = details(&GOOD.replace(
            "sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"",
            "sha256 = \"ABC\"",
        ));
        assert!(bad_hash.contains("64 桁"), "{bad_hash}");
    }

    const FORM_INTEGRITY: &str = "sha512-p6T0dKNiD82X2U3rllxYTC6SbRbsLyazWr2xgzVoTSLkKnYL07U+EiPulyK6r+SrkgWZ2WB9j/wBF9DCP3BrQQ==";

    #[test]
    fn a_package_row_needs_a_name_a_pin_and_an_integrity() {
        let lines = [
            ("package", "package = \"@mantine/form\"".to_string()),
            ("pin", "pin = \"9.8.3\"".to_string()),
            ("integrity", format!("integrity = \"{FORM_INTEGRITY}\"")),
        ];
        for (key, line) in lines {
            assert!(GOOD.contains(&format!("{line}\n")), "{line}");
            let d = details(&GOOD.replace(&format!("{line}\n"), ""));
            assert!(d.contains(&format!("`{key}` が必要")), "{key}: {d}");
        }
    }

    #[test]
    fn a_package_row_must_use_an_npm_name_an_exact_version_and_a_real_integrity() {
        let name =
            details(&GOOD.replace("package = \"@mantine/form\"", "package = \"Mantine Form\""));
        assert!(name.contains("npm のパッケージ名"), "{name}");
        // 範囲・短い版・プレリリースは、完全な版でない。
        for pin in ["^9.8.3", "9.8", "9.8.3-rc.1", "latest", "09.8.3"] {
            let d = details(&GOOD.replace("pin = \"9.8.3\"", &format!("pin = \"{pin}\"")));
            assert!(d.contains("完全な版"), "{pin}: {d}");
        }
        // sha256 の値や、短い値や、末尾の `==` の無い値は、integrity でない。
        for bad in [
            "sha512-abc",
            "sha256-p6T0dKNiD82X2U3rllxYTC6SbRbsLyazWr2xgzVoTSLkKnYL07U+EiPulyK6r+SrkgWZ2WB9j/wBF9DCP3BrQQ==",
            &FORM_INTEGRITY.replace("==", "AA"),
            &"0".repeat(64),
        ] {
            let d = details(&GOOD.replace(FORM_INTEGRITY, bad));
            assert!(d.contains("`integrity` は"), "{bad}: {d}");
        }
    }

    #[test]
    fn a_package_row_cannot_carry_a_sha256_or_files() {
        let sha = details(&GOOD.replace(
            "pin = \"9.8.3\"",
            &format!("pin = \"9.8.3\"\nsha256 = \"{}\"", "0".repeat(64)),
        ));
        assert!(
            sha.contains("`sha256` は、`way = \"package\"` の行には書けない"),
            "{sha}"
        );
        let files = details(&GOOD.replace(
            "pin = \"9.8.3\"",
            "pin = \"9.8.3\"\nfiles = [\"web/specimen.input.css\"]",
        ));
        assert!(
            files.contains("`files` は、`way = \"package\"` の行には書けない"),
            "{files}"
        );
    }

    #[test]
    fn rows_of_the_same_package_share_one_pin_and_integrity() {
        let row = |id: &str, pin: &str, integrity: &str| {
            format!(
                "\n[[task]]\nid = \"{id}\"\ntitle = \"別の作業\"\nway = \"package\"\nuse = \"x\"\npackage = \"@mantine/form\"\npin = \"{pin}\"\nintegrity = \"{integrity}\"\n"
            )
        };
        // 同じ値なら通る。
        let same = format!("{GOOD}{}", row("app-form-again", "9.8.3", FORM_INTEGRITY));
        assert_eq!(details(&same), "");
        // 版が違う・integrity が違うと、食い違いとして落ちる。
        let other_pin = format!("{GOOD}{}", row("app-form-again", "9.8.4", FORM_INTEGRITY));
        assert!(
            details(&other_pin).contains("task `app-form-validation` と食い違う"),
            "{}",
            details(&other_pin)
        );
        let other_integrity = format!(
            "{GOOD}{}",
            row(
                "app-form-again",
                "9.8.3",
                &FORM_INTEGRITY.replace("p6T0", "p6T1")
            )
        );
        assert!(
            details(&other_integrity).contains("食い違う"),
            "{}",
            details(&other_integrity)
        );
    }

    #[test]
    fn a_requirement_reason_needs_known_requirement_ids() {
        let unknown = details(&GOOD.replace("req = [\"F3\"]", "req = [\"F99\"]"));
        assert!(unknown.contains("`F99` が"), "{unknown}");
        let none = details(&GOOD.replace("req = [\"F3\"]\n", ""));
        assert!(none.contains("`req` が必要"), "{none}");
    }

    #[test]
    fn a_no_surface_row_cannot_carry_requirements() {
        let d = details(&GOOD.replace(
            "reason = \"no-surface\"",
            "reason = \"no-surface\"\nreq = [\"F3\"]",
        ));
        assert!(d.contains("`req` は書けない"), "{d}");
    }

    #[test]
    fn a_handwritten_row_needs_its_reason() {
        let d = details(&GOOD.replace("reason = \"few-surfaces\"", "reason = \"no-surface\""));
        assert!(d.contains("few-surfaces"), "{d}");
    }

    #[test]
    fn a_key_the_way_does_not_allow_is_reported() {
        let d = details(&GOOD.replace(
            "baseline = \"widely\"",
            "baseline = \"widely\"\nfiles = [\"web/specimen.input.css\"]",
        ));
        assert!(
            d.contains("`files` は、`way = \"platform\"` の行には書けない"),
            "{d}"
        );
    }

    #[test]
    fn unknown_keys_duplicate_ids_and_bad_ids_are_reported() {
        let unknown =
            details(&GOOD.replace("title = \"タブ\"", "title = \"タブ\"\ncolor = \"red\""));
        assert!(unknown.contains("未知のキー `color`"), "{unknown}");
        let dup = details(&GOOD.replace("id = \"drawer\"", "id = \"toast\""));
        assert!(dup.contains("`id` が重複"), "{dup}");
        let bad = details(&GOOD.replace("id = \"drawer\"", "id = \"Drawer_1\""));
        assert!(bad.contains("小文字・数字・`-`"), "{bad}");
        let top = details(&format!("version = 1\n{GOOD}"));
        assert!(top.contains("未知のキー `version`"), "{top}");
    }

    #[test]
    fn an_empty_or_unparsable_table_is_reported() {
        assert!(details("").contains("`[[task]]` が 1 つもない"));
        assert!(details("[[task").contains("TOML として読めない"));
    }

    #[test]
    fn requirement_ids_are_read_from_the_real_page_types() {
        let text = fs::read_to_string(root().join(PAGE_TYPES_PATH)).expect("read page types");
        let ids = requirement_ids(&text).expect("parse");
        for expected in ["C1", "C12", "F3", "F4", "D6", "L8"] {
            assert!(
                ids.contains(expected),
                "{expected} が読まれていない: {ids:?}"
            );
        }
    }
}
