//! overrides.tsv と閉語彙 .tsv の読み込み(bash 版 read_overrides /
//! read_tsv_col1 / read_closed_set_json / is_exempt)。
//!
//! どれも「ファイルがない = 空」(エラーにしない)。コメント行・空行
//! (`grep -Ev '^[[:space:]]*(#|$)'`)は除去する。

use crate::jq;
use crate::model::Domain;
use std::path::Path;

fn data_lines(path: &Path) -> Vec<String> {
    if !path.is_file() {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .split('\n')
        .filter(|l| {
            // 末尾改行の後ろの空文字列もここで除去される(空行扱い)。
            let t = l.trim_start_matches(jq::is_space);
            !(t.is_empty() || t.starts_with('#'))
        })
        .map(str::to_string)
        .collect()
}

/// overrides.tsv の 1 行(`<repo>\t<domain-or-*>\t<directive>`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Override {
    pub repo: String,
    pub domain: String,
    pub directive: String,
}

/// bash: `read_overrides`。
pub fn read_overrides(path: &Path) -> Vec<Override> {
    data_lines(path)
        .into_iter()
        .map(|l| {
            let mut f = l.split('\t');
            Override {
                repo: f.next().unwrap_or("").to_string(),
                domain: f.next().unwrap_or("").to_string(),
                directive: f.next().unwrap_or("").to_string(),
            }
        })
        .collect()
}

/// bash: `read_tsv_col1`(1 列目、タブがなければ行全体)。
pub fn read_tsv_col1(path: &Path) -> Vec<String> {
    data_lines(path)
        .into_iter()
        .map(|l| l.split('\t').next().unwrap_or("").to_string())
        .collect()
}

/// bash: `read_closed_set_json`。PUBLIC 版と .local.tsv(PRIVATE)の和集合を
/// `LC_ALL=C sort -u` して空要素を除去する。
pub fn read_closed_set(repo_file: &Path, local_file: Option<&Path>) -> Vec<String> {
    let mut v = read_tsv_col1(repo_file);
    if let Some(l) = local_file {
        v.extend(read_tsv_col1(l));
    }
    jq::unique_strings(v.into_iter().filter(|s| !s.is_empty()).collect())
}

/// overrides の 1 列目が、この所有者のこのリポジトリを指すか。`repo`(所有者なし)は、すべての
/// 所有者のその名前のリポジトリに効く(`.github` のように複数の所有者にある名前を一度に免除できる)。
/// `owner/repo` は、その所有者のそのリポジトリだけに効く。所有者は大文字小文字を区別しない。
fn override_matches(key: &str, owner: &str, repo: &str) -> bool {
    match key.split_once('/') {
        Some((o, r)) => o.eq_ignore_ascii_case(owner) && r == repo,
        None => key == repo,
    }
}

/// bash: `is_exempt`(所有者の鍵を足した)。`.github` は naming / charters から恒久除外
/// (GitHub の予約名で、宣言し得るクラスがない)。
pub fn is_exempt(owner: &str, repo: &str, domain: Domain, overrides: &[Override]) -> bool {
    if repo == ".github" && matches!(domain, Domain::Naming | Domain::Charters) {
        return true;
    }
    overrides.iter().any(|o| {
        override_matches(&o.repo, owner, repo)
            && (o.domain == domain.as_str() || o.domain == "*")
            && o.directive == "exempt"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_set_union_sorted() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a.tsv");
        let b = d.path().join("b.tsv");
        std::fs::write(&a, "# c\nzeta\tx\n\n  \nalpha\n").unwrap();
        std::fs::write(&b, "alpha\nbeta\t1\n").unwrap();
        assert_eq!(read_closed_set(&a, Some(&b)), vec!["alpha", "beta", "zeta"]);
        assert!(read_closed_set(&d.path().join("none"), None).is_empty());
    }

    #[test]
    fn exempt_rules() {
        let o = vec![Override {
            repo: "x".into(),
            domain: "*".into(),
            directive: "exempt".into(),
        }];
        assert!(is_exempt("me", "x", Domain::Settings, &o));
        assert!(
            is_exempt("other", "x", Domain::Settings, &o),
            "所有者なしの鍵は全所有者に効く"
        );
        assert!(!is_exempt("me", "y", Domain::Settings, &o));
        assert!(is_exempt("me", ".github", Domain::Naming, &[]));
        assert!(!is_exempt("me", ".github", Domain::Settings, &[]));
        // `owner/repo` は、その所有者のそのリポジトリだけ。
        let q = vec![Override {
            repo: "Me/x".into(),
            domain: "settings".into(),
            directive: "exempt".into(),
        }];
        assert!(is_exempt("me", "x", Domain::Settings, &q));
        assert!(!is_exempt("other", "x", Domain::Settings, &q));
        assert!(!is_exempt("me", "x", Domain::Naming, &q));
    }
}
