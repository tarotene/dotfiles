#![forbid(unsafe_code)]
//! property-guard — 形式検証の「性質」のファイルを、エージェントが黙って書き換えないようにする検査(#1929)。
//!
//! 性質のファイル(仕様の不変条件・安全性の性質)は、実装と別に置き、配置の規約で決める([`is_property_path`])。
//! パスの一覧ではなく規約で決めるのは、新しく足したファイルや改名したファイルも漏れなく対象にするため。
//!
//! 守りは 3 つ(設計は docs/agents/property-guard.md):
//! 1. 編集の時点で本人を介在させる(Claude Code の `Edit` の ask 規則。`home/modules/claude.nix`)。
//! 2. 性質のファイルを変える PR は、本文に `Property-Change: <理由>` の行を必須にする([`check_pr`]。required の CI)。
//!    1 は sandbox の外で動く git の操作や `gh api` で迂回できるので、迂回はここで拾う。
//! 3. 逃げ道の語(`assume` など)を、許可リストと照合する([`scan`])。

use std::collections::BTreeMap;

/// PR 本文で理由を書く行の頭。
pub const REASON_TAG: &str = "Property-Change:";

/// 性質を自明にしてしまう逃げ道の語。語の境界で数える(`kani::assume` は `assume` として数える)。
/// `assume`: Quint の `assume` 宣言・Kani の `kani::assume`。`admit`: Coq 系。`sorry`: Lean。
/// `external_body`: Verus の `#[verifier::external_body]`。
pub const ESCAPE_WORDS: &[&str] = &["assume", "admit", "sorry", "external_body"];

/// 配置の規約: `props/` の下、`*_props.rs`、`spec/` 直下の `*.qnt`。パスは `/` 区切りのリポジトリ相対。
pub fn is_property_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let file = parts.last().copied().unwrap_or("");
    let under_props = parts[..parts.len().saturating_sub(1)].contains(&"props");
    let spec_qnt = parts.len() >= 2 && parts[parts.len() - 2] == "spec" && file.ends_with(".qnt");
    under_props || file.ends_with("_props.rs") || spec_qnt
}

/// 本文の `Property-Change: <理由>` の理由(空でないもの)。なければ `None`。
pub fn property_change_reason(body: &str) -> Option<&str> {
    body.lines()
        .filter_map(|l| l.trim_start().strip_prefix(REASON_TAG))
        .map(str::trim)
        .find(|r| !r.is_empty())
}

/// PR の差分(変更されたパスの一覧)と本文を照合する。性質のファイルを変えたのに理由がなければ、変えた性質の
/// ファイルの一覧を `Err` で返す。
pub fn check_pr<'a>(changed: &'a [String], body: &str) -> Result<(), Vec<&'a str>> {
    let touched: Vec<&str> = changed
        .iter()
        .map(String::as_str)
        .filter(|p| is_property_path(p))
        .collect();
    if touched.is_empty() || property_change_reason(body).is_some() {
        Ok(())
    } else {
        Err(touched)
    }
}

/// `text` の中で `word` が語として現れる回数(前後が英数字・`_` でないもの)。
pub fn count_word(text: &str, word: &str) -> usize {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word)
        .filter(|(i, _)| {
            let before = text[..*i].chars().next_back();
            let after = text[i + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .count()
}

/// 許可リスト。1 行 1 件、タブ区切りで `パス<TAB>語<TAB>回数<TAB>理由`。`#` で始まる行と空行は読まない。
pub type Allow = BTreeMap<(String, String), usize>;

pub fn parse_allow(text: &str) -> Result<Allow, String> {
    let mut allow = Allow::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let [path, word, count, reason] = cols[..] else {
            return Err(format!(
                "{} 行目: 4 列(パス・語・回数・理由)ではない",
                n + 1
            ));
        };
        if !ESCAPE_WORDS.contains(&word) {
            return Err(format!("{} 行目: 逃げ道の語ではない: {word}", n + 1));
        }
        if reason.trim().is_empty() {
            return Err(format!("{} 行目: 理由が空", n + 1));
        }
        let count = count
            .parse()
            .map_err(|_| format!("{} 行目: 回数が数ではない: {count}", n + 1))?;
        allow.insert((path.to_string(), word.to_string()), count);
    }
    Ok(allow)
}

/// 性質のファイルの中身(パス → 本文)を、許可リストと照合する。違反を 1 行ずつ返す(空なら合格)。
/// 回数は等しくなければならない: 増えたら許可していない逃げ道、減ったら許可リストが古い。
pub fn scan(files: &BTreeMap<String, String>, allow: &Allow) -> Vec<String> {
    let mut found = Allow::new();
    for (path, text) in files {
        for word in ESCAPE_WORDS {
            let n = count_word(text, word);
            if n > 0 {
                found.insert((path.clone(), (*word).to_string()), n);
            }
        }
    }
    let mut out = Vec::new();
    for ((path, word), n) in &found {
        match allow.get(&(path.clone(), word.clone())) {
            Some(a) if a == n => {}
            Some(a) => out.push(format!("{path}: `{word}` が {n} 回(許可リストは {a} 回)")),
            None => out.push(format!("{path}: `{word}` が {n} 回(許可リストにない)")),
        }
    }
    for ((path, word), a) in allow {
        if !found.contains_key(&(path.clone(), word.clone())) {
            out.push(format!(
                "{path}: 許可リストの `{word}`({a} 回)が、もう出てこない(許可リストから消す)"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_paths_follow_the_placement_rule() {
        for p in [
            "config/agents/mail-lifecycle/spec/lifecycle.qnt",
            "spec/a.qnt",
            "crates/x/src/props/mod.rs",
            "props/a.qnt",
            "crates/x/src/offer_props.rs",
        ] {
            assert!(is_property_path(p), "{p}");
        }
        for p in [
            "config/agents/mail-lifecycle/spec/vocab.jq",
            "spec/sub/a.qnt",
            "crates/x/src/props.rs",
            "crates/x/src/propsy/a.rs",
            "docs/props.md",
        ] {
            assert!(!is_property_path(p), "{p}");
        }
    }

    #[test]
    fn reason_line_must_have_text() {
        assert_eq!(
            property_change_reason("x\nProperty-Change: 期限を足した\n"),
            Some("期限を足した")
        );
        assert_eq!(
            property_change_reason("  Property-Change:   理由  "),
            Some("理由")
        );
        assert_eq!(property_change_reason("Property-Change:\n"), None);
        assert_eq!(property_change_reason("no tag"), None);
    }

    #[test]
    fn pr_touching_properties_needs_a_reason() {
        let changed = vec!["spec/a.qnt".to_string(), "src/lib.rs".to_string()];
        assert_eq!(check_pr(&changed, "本文"), Err(vec!["spec/a.qnt"]));
        assert_eq!(check_pr(&changed, "Property-Change: 性質を足す"), Ok(()));
        let code_only = vec!["src/lib.rs".to_string()];
        assert_eq!(check_pr(&code_only, "本文"), Ok(()));
    }

    #[test]
    fn words_are_counted_at_word_boundaries() {
        assert_eq!(count_word("kani::assume(x); assume y", "assume"), 2);
        assert_eq!(count_word("assumed assumes pre_assume", "assume"), 0);
        assert_eq!(count_word("#[verifier::external_body]", "external_body"), 1);
    }

    #[test]
    fn scan_compares_counts_both_ways() {
        let mut files = BTreeMap::new();
        files.insert("spec/a.qnt".to_string(), "assume ok = true\n".to_string());
        assert_eq!(scan(&files, &Allow::new()).len(), 1, "許可していない逃げ道");
        let allow = parse_allow("spec/a.qnt\tassume\t1\t環境の仮定\n").unwrap();
        assert!(scan(&files, &allow).is_empty());
        let stale =
            parse_allow("spec/a.qnt\tassume\t1\t環境の仮定\nspec/b.qnt\tadmit\t1\t古い\n").unwrap();
        assert_eq!(scan(&files, &stale).len(), 1, "古い許可");
        let more = parse_allow("spec/a.qnt\tassume\t2\t環境の仮定\n").unwrap();
        assert_eq!(scan(&files, &more).len(), 1, "回数の不一致");
    }

    #[test]
    fn allow_list_rejects_malformed_lines() {
        assert!(parse_allow("# comment\n\n").unwrap().is_empty());
        assert!(parse_allow("a\tassume\t1").is_err(), "列が足りない");
        assert!(parse_allow("a\tfoo\t1\tr").is_err(), "逃げ道の語ではない");
        assert!(parse_allow("a\tassume\tx\tr").is_err(), "回数が数ではない");
        assert!(parse_allow("a\tassume\t1\t ").is_err(), "理由が空");
    }
}
