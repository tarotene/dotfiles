//! naming ドメイン(ADR-0014 の命名クラス + ADR-0020 の閉語彙 + ADR-0026 の codename/coined 分割)。
//!
//! 命名クラスはリポジトリ名から導く(ADR-0000)。GitHub topics の宣言(`naming-*`)は読まない —
//! 宣言と名前の食い違いを表せなくするため。名前が「その責務に合っているか」という意味の判断は、
//! この監査では決めない(github-audit-triage で人が裁定する)。

use crate::model::{Detail, Finding, Verdict};
use regex::Regex;
use std::sync::OnceLock;

/// ADR-0020 の閉語彙(実行全体で 1 回読む)。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NamingVocab {
    /// descriptive-species.tsv
    pub species: Vec<String>,
    /// codename-registry.tsv + .local.tsv
    pub registry: Vec<String>,
    /// site-domains.tsv + .local.tsv
    pub site_domains: Vec<String>,
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

/// 名前から命名クラスを導く。どの形にも当たらなければ `None`。
///
/// 判定の順序に意味がある: `pj-a-b` は descriptive の形にも当たるので、pj を先に見る。
/// 1 トークンの名前は、codename の登録一覧にあれば codename、なければ coined
/// (ADR-0026: 意味を持たない符丁は登録済みのキャストから採番し、それ以外の 1 語は造語)。
pub fn derive_class(repo: &str, vocab: &NamingVocab) -> Option<&'static str> {
    static PJ: OnceLock<Regex> = OnceLock::new();
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    static DESC: OnceLock<Regex> = OnceLock::new();
    static SITE: OnceLock<Regex> = OnceLock::new();
    if re(&PJ, r"^pj-[a-z0-9]+(-[a-z0-9]+)*$").is_match(repo) {
        Some("naming-pj")
    } else if re(&SITE, r"^[a-z0-9]+(\.[a-z0-9]+)+$").is_match(repo) {
        Some("naming-site")
    } else if re(&DESC, r"^[a-z0-9]+(-[a-z0-9]+)+$").is_match(repo) {
        Some("naming-descriptive")
    } else if re(&TOKEN, r"^[a-z0-9]+$").is_match(repo) {
        if vocab.registry.iter().any(|r| r == repo) {
            Some("naming-codename")
        } else {
            Some("naming-coined")
        }
    } else {
        None
    }
}

/// 名前だけから判定する。topics・作成日・アーカイブの有無は判定に使わない。
pub fn judge_naming(repo: &str, vocab: &NamingVocab) -> Finding {
    let mut missing: Vec<String> = Vec::new();
    let class = derive_class(repo, vocab).unwrap_or_default();
    match class {
        "" => missing.push("name-unclassifiable".into()),
        "naming-descriptive" => {
            let species = repo.rsplit('-').next().unwrap_or(repo);
            if !vocab.species.iter().any(|s| s == species) {
                missing.push(format!("species-unrecognized:{species}"));
            }
        }
        "naming-site" if !vocab.site_domains.iter().any(|d| d == repo) => {
            missing.push("domain-unrecognized".into());
        }
        _ => {}
    }

    Finding {
        verdict: if missing.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Drifted
        },
        missing,
        detail: Detail::Naming {
            class: class.to_string(),
        },
    }
}
