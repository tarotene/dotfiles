//! 改番で数字だけが変わった段落に、元の段落の「通した」記録を引き継ぐ(ADR-1387 D24)。
//!
//! 起草中の ADR は、`ADR-0000` の仮番号で書いて `ja-polish` を通し、PR を作ったあとの `adr-number-check --fix` が
//! PR の番号へ書き換える。記録は段落の本文のハッシュで引くので、意味が同じでも「通していない段落」に戻り、関所が
//! 通し直しを求めた(F80・F90)。ここでは、**数字だけが違う**段落の組を探し、新しい本文の記録を足す。
//!
//! 引き継ぐのは、書き直しで本文が変わったのでなく、数字だけが違う場合に限る(数字をすべて `#` に畳んで同じになる
//! 組)。それ以外の変更(語・文)は、通していない段落のままにする。

use crate::blocks::{self, Block};
use crate::records::Entry;
use std::collections::HashSet;

/// 数字の連なりをすべて `#` に畳む。改番だけで変わった段落かを見るための比較の鍵。
fn digits_folded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_digits = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            in_digits = false;
            out.push(c);
        }
    }
    out
}

/// `old`(改番の前の文書)と `new`(改番のあとの文書)で、段落の並びが同じで、数字だけが違う段落の組を探し、
/// 元の段落が `known`(通した段落の `sha` の集合)にあり、新しい段落がまだないものに、引き継ぎの記録を作る。
/// 段落の分け方は、基点なし(箇条書き全体)と基点つき(項目ごと)の両方で試す(記録はどちらの形でも書かれる)。
pub fn carried_entries(old: &str, new: &str, known: &HashSet<String>) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let splits: [fn(&str) -> Vec<Block>; 2] = [blocks::split, blocks::split_with_items];
    for split in splits {
        let (ob, nb) = (split(old), split(new));
        if ob.len() != nb.len() {
            continue;
        }
        for (o, n) in ob.iter().zip(&nb) {
            if o.text == n.text || o.verbatim || n.verbatim {
                continue;
            }
            if digits_folded(&o.text) != digits_folded(&n.text) {
                continue;
            }
            let (so, sn) = (blocks::hash(&o.text), blocks::hash(&n.text));
            if known.contains(&so) && !known.contains(&sn) && seen.insert(sn.clone()) {
                out.push(Entry::carried(sn));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(texts: &[&str]) -> HashSet<String> {
        texts.iter().map(|t| blocks::hash(t)).collect()
    }

    #[test]
    fn a_paragraph_that_only_changed_its_number_inherits_the_record() {
        let old =
            "# ADR-0000 — 題\n\n本文は ADR-0000 を参照して直すことができる。\n\n別の段落です。\n";
        let new =
            "# ADR-1729 — 題\n\n本文は ADR-1729 を参照して直すことができる。\n\n別の段落です。\n";
        let k = known(&[
            "本文は ADR-0000 を参照して直すことができる。",
            "別の段落です。",
        ]);
        let got = carried_entries(old, new, &k);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            got[0].sha,
            blocks::hash("本文は ADR-1729 を参照して直すことができる。")
        );
        assert!(got[0].carried && got[0].state == "polished");
    }

    #[test]
    fn a_changed_word_is_not_carried() {
        // 数字のほかに語が変わった段落は、通していない段落のまま(書き直しの記録は、本文の語を保証しない)。
        let old = "ADR-0000 を直すことができる。\n";
        let new = "ADR-1729 を直せる。\n";
        assert!(carried_entries(old, new, &known(&["ADR-0000 を直すことができる。"])).is_empty());
    }

    #[test]
    fn an_unrecorded_old_paragraph_and_an_already_recorded_new_one_are_not_carried() {
        let old = "ADR-0000 を参照する段落です。\n";
        let new = "ADR-1729 を参照する段落です。\n";
        assert!(carried_entries(old, new, &HashSet::new()).is_empty());
        let k = known(&[
            "ADR-0000 を参照する段落です。",
            "ADR-1729 を参照する段落です。",
        ]);
        assert!(carried_entries(old, new, &k).is_empty());
    }

    #[test]
    fn a_different_paragraph_count_carries_nothing() {
        let old = "ADR-0000 を参照する段落です。\n";
        let new = "ADR-1729 を参照する段落です。\n\n足した段落です。\n";
        assert!(carried_entries(old, new, &known(&["ADR-0000 を参照する段落です。"])).is_empty());
    }

    #[test]
    fn list_items_inherit_per_item_and_per_whole_list() {
        let old = "- ADR-0000 の項目です。\n- 別の項目です。\n";
        let new = "- ADR-1729 の項目です。\n- 別の項目です。\n";
        // 項目ごとの記録
        let got = carried_entries(old, new, &known(&["- ADR-0000 の項目です。"]));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].sha, blocks::hash("- ADR-1729 の項目です。"));
        // 箇条書き全体の記録
        let whole = known(&["- ADR-0000 の項目です。\n- 別の項目です。"]);
        let got = carried_entries(old, new, &whole);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].sha,
            blocks::hash("- ADR-1729 の項目です。\n- 別の項目です。")
        );
    }
}
