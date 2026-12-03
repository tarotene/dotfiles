//! `--all-owners` の所有者: 持ち主の表(`~/.config/dotfiles/github-owners.toml`)の、機体の契約と
//! 同じ側の持ち主(ADR-1608、`docs/agents/repo-scope-guard.md`)。
//!
//! 所有者の一覧を `github-audit` の設定に複写しない(単一正本)。個人の契約の機体では、会社側の
//! 持ち主は構造上入らない(会社側の非公開リポジトリを読まない規則に反しない)。表のファイルが
//! ない機体は、この規則を配っていないので、`--all-owners` を使えない(`Err`)。

use repo_scope::{load_policy, load_policy_from, machine_side, Policy, Side};
use std::path::Path;

/// この機体の側と同じ側の持ち主(小文字、昇順)。
pub fn same_side_owners() -> Result<Vec<String>, String> {
    owners_of(load_policy(machine_side()))
}

/// [`same_side_owners`] の、表の場所と側を注入できる版。
pub fn same_side_owners_from(table: &Path, side: Side) -> Result<Vec<String>, String> {
    owners_of(load_policy_from(table, side))
}

fn owners_of(policy: Result<Option<Policy>, String>) -> Result<Vec<String>, String> {
    let Some(policy) = policy? else {
        return Err(
            "持ち主の表(~/.config/dotfiles/github-owners.toml)がないので、--all-owners は使えません"
                .to_string(),
        );
    };
    let owners: Vec<String> = policy
        .same_side_owners()
        .into_iter()
        .map(str::to_owned)
        .collect();
    if owners.is_empty() {
        return Err(format!(
            "持ち主の表に、この機体と同じ側({})の持ち主がいません",
            policy.side.as_str()
        ));
    }
    Ok(owners)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(dir: &Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("github-owners.toml");
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn only_the_machine_side() {
        let d = tempfile::tempdir().unwrap();
        let t = table(
            d.path(),
            "[owners]\nMe = \"personal\"\nMy-Org = \"personal\"\nWork = \"company\"\n",
        );
        assert_eq!(
            same_side_owners_from(&t, Side::Personal).unwrap(),
            vec!["me", "my-org"],
            "個人の機体は、個人側だけ(小文字、昇順)"
        );
        assert_eq!(
            same_side_owners_from(&t, Side::Company).unwrap(),
            vec!["work"]
        );
    }

    #[test]
    fn missing_table_or_empty_side_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let none = d.path().join("none.toml");
        assert!(same_side_owners_from(&none, Side::Personal).is_err());
        let t = table(d.path(), "[owners]\nWork = \"company\"\n");
        assert!(same_side_owners_from(&t, Side::Personal).is_err());
    }
}
