//! 文書を段落(空行で区切られた塊)に分け、日本語かどうかの判定と、記録の鍵になる
//! ハッシュを出す。
//!
//! 分割は可逆にする: 各段落は「本文」と「後ろの区切り(空行の連続と、本文末の改行)」を持ち、
//! すべてを順に連結すると元の文書に戻る。書き直しは本文だけを差し替えるので、空行の数や
//! 末尾の改行が動かない。
//!
//! コードのフェンス(``` と ~~~)と、文書の先頭の front matter(`---` で囲む部分)と、
//! 生成区間(`<!-- BEGIN GENERATED … -->` から `<!-- END GENERATED -->` まで。`docs-index` などが
//! 書く索引)は、中に空行があっても 1 つの段落として扱い、`verbatim` を立てる。書き直しの対象にしない。
//! 生成区間は生成器が正本なので、書き直すと生成結果と食い違い、鮮度の検査が壊れる(ADR-1387 D22)。

use sha2::{Digest, Sha256};

/// 生成区間の開きと閉じを、フェンスの種類として区別する記号(行の中身ではない)。
const GENERATED: &str = "<!-- GENERATED -->";

/// 段落 1 つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// 本文(前後の空行と、末尾の改行を含まない)。
    pub text: String,
    /// 本文の後ろの区切り。本文末の改行と、続く空行。
    pub sep: String,
    /// フェンスか front matter を含む。書き直しの対象にしない。
    pub verbatim: bool,
}

/// 日本語の字(かな・漢字)がこの数に届いた段落を、日本語の段落とみなす。短い見出しや
/// 「検証」のような 1〜3 字の語だけの段落を、対象に巻き込まないため。
pub const MIN_JP_CHARS: usize = 4;

/// 文書を段落に分ける。[`join`] で元に戻る。
pub fn split(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur = String::new();
    let mut sep = String::new();
    let mut verbatim = false;
    let mut fence: Option<&'static str> = None;
    let mut in_sep = false;

    for (idx, line) in text.split_inclusive('\n').enumerate() {
        let content = line.trim_end_matches(['\n', '\r']);
        let blank = content.trim().is_empty();

        if in_sep {
            if blank {
                sep.push_str(line);
                continue;
            }
            blocks.push(Block {
                text: std::mem::take(&mut cur),
                sep: std::mem::take(&mut sep),
                verbatim,
            });
            verbatim = false;
            in_sep = false;
        }

        let trimmed = content.trim_start();
        if let Some(marker) = fence {
            let closes = if marker == "---" {
                trimmed.trim_end() == "---"
            } else if marker == GENERATED {
                trimmed.starts_with("<!-- END GENERATED")
            } else {
                trimmed.starts_with(marker)
            };
            if closes {
                fence = None;
            }
            cur.push_str(line);
            continue;
        }

        let opens = if idx == 0 && content.trim_end() == "---" {
            Some("---")
        } else if trimmed.starts_with("```") {
            Some("```")
        } else if trimmed.starts_with("~~~") {
            Some("~~~")
        } else if trimmed.starts_with("<!-- BEGIN GENERATED") {
            Some(GENERATED)
        } else {
            None
        };
        if let Some(marker) = opens {
            fence = Some(marker);
            verbatim = true;
            cur.push_str(line);
        } else if blank {
            // 本文末の改行は区切りの側へ移す(本文は改行を含まない)。
            sep.push_str(&take_trailing_newline(&mut cur));
            sep.push_str(line);
            in_sep = true;
        } else {
            cur.push_str(line);
        }
    }

    if in_sep || !cur.is_empty() {
        if !in_sep {
            sep.push_str(&take_trailing_newline(&mut cur));
        }
        blocks.push(Block {
            text: cur,
            sep,
            verbatim,
        });
    }
    blocks
}

/// 行が、箇条書き(`-`・`*`・`+`)か番号付き(`1.`・`1)`)の項目の先頭か。インデントは許す。
/// 記号のあとに空白が必要(`**太字**` や `---` を項目と読まない)。
fn is_item_line(line: &str) -> bool {
    let t = line.trim_start();
    let mut chars = t.chars();
    match chars.next() {
        Some('-' | '*' | '+') => matches!(chars.next(), Some(' ' | '\t')),
        Some(d) if d.is_ascii_digit() => {
            let rest = t.trim_start_matches(|c: char| c.is_ascii_digit());
            // 桁数の上限(日付や年号の `2026.` を番号と読まない)。
            t.len() - rest.len() <= 3
                && rest.starts_with(['.', ')'])
                && matches!(rest.chars().nth(1), Some(' ' | '\t'))
        }
        _ => false,
    }
}

/// 箇条書き・番号付きの項目を含む段落を、項目ごとの段落に分ける(項目の前の導入の行も 1 つの段落)。
/// 項目に続く、記号のない行(折り返し)は、前の項目に付く。ネストした項目も別の段落になる。
/// [`join`] で元に戻る(項目の間の区切りは、その行末の改行)。フェンスと front matter は分けない。
///
/// 基点との比較を、項目の単位にするために使う: 承認済みの 7 項目の箇条書きに 1 項目追加しただけで、
/// 段落全体が書き直しの対象になっていた(2026-11-12 の実測)。
pub fn split_items(blocks: Vec<Block>) -> Vec<Block> {
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        if b.verbatim || !b.text.lines().any(is_item_line) {
            out.push(b);
            continue;
        }
        let mut units: Vec<(String, String)> = Vec::new();
        let mut cur = String::new();
        for line in b.text.split_inclusive('\n') {
            if is_item_line(line) && !cur.is_empty() {
                units.push(finish_unit(std::mem::take(&mut cur)));
            }
            cur.push_str(line);
        }
        for (text, sep) in units {
            out.push(Block {
                text,
                sep,
                verbatim: false,
            });
        }
        out.push(Block {
            text: cur,
            sep: b.sep,
            verbatim: false,
        });
    }
    out
}

/// 項目 1 つ分の行の並びを、(本文, 行末の改行)にする。
fn finish_unit(mut s: String) -> (String, String) {
    let sep = take_trailing_newline(&mut s);
    (s, sep)
}

/// [`split`] してから、箇条書き・番号付きを項目ごとに分ける([`split_items`])。
pub fn split_with_items(text: &str) -> Vec<Block> {
    split_items(split(text))
}

/// [`split`] の逆。
pub fn join(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        out.push_str(&b.text);
        out.push_str(&b.sep);
    }
    out
}

fn take_trailing_newline(s: &mut String) -> String {
    if s.ends_with("\r\n") {
        s.truncate(s.len() - 2);
        "\r\n".to_string()
    } else if s.ends_with('\n') {
        s.pop();
        "\n".to_string()
    } else {
        String::new()
    }
}

/// Markdown の表の段落か(空でない行がすべて `|` で始まる)。表は、セルの切れ目を LLM に書き直させると、
/// 行頭の記法や列がずれ、依頼の書式(`<before>`・`<after>`)も応答に混ざりやすい(2026-11-16 に、表のある計画ファイルの
/// 8 段落が素通しになった)。書き直しの対象にしない。
pub fn is_table(text: &str) -> bool {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty()).peekable();
    lines.peek().is_some() && lines.all(|l| l.trim_start().starts_with('|'))
}

/// かな・漢字の字数(半角カナを含む)。
pub fn jp_count(s: &str) -> usize {
    s.chars().filter(|c| is_jp(*c)).count()
}

/// 日本語の字が、(伏せ字を除いた)空白でない字のうち、この割合に届いた段落を、日本語の段落とみなす
/// (字数の [`MIN_JP_CHARS`] に加えて満たす条件)。英語の段落に、「先行例」「差分」のような日本語のラベルの語が
/// 数文字入っているだけで、書き直しを求めないため(2026-11-20、英語の ADR の段落が日本語の段落として数えられ、
/// 無料枠の上限を超えたあとの往復で何も変わらなかった)。テストの例では、識別子を伏せ字にした日本語の文と
/// 箇条書きの項目は 2 割を超え、英語の段落にラベルの語が入った例は 2 割を大きく下回る。
pub const MIN_JP_SHARE: f64 = 0.2;

/// 伏せ字(`⟦…⟧`)と空白を除いた字のうち、かな・漢字の割合。字がなければ 0。
pub fn jp_share(s: &str) -> f64 {
    let (mut total, mut jp, mut in_mask) = (0usize, 0usize, false);
    for c in s.chars() {
        match c {
            '⟦' => in_mask = true,
            '⟧' => in_mask = false,
            _ if in_mask || c.is_whitespace() => {}
            _ => {
                total += 1;
                if is_jp(c) {
                    jp += 1;
                }
            }
        }
    }
    if total == 0 {
        0.0
    } else {
        jp as f64 / total as f64
    }
}

fn is_jp(c: char) -> bool {
    matches!(c,
        '\u{3041}'..='\u{3096}'   // ひらがな
        | '\u{30A1}'..='\u{30FA}' // カタカナ
        | '\u{30FC}'              // 長音
        | '\u{FF66}'..='\u{FF9F}' // 半角カナ
        | '\u{3400}'..='\u{4DBF}' // CJK 統合漢字拡張 A
        | '\u{4E00}'..='\u{9FFF}' // CJK 統合漢字
        | '\u{F900}'..='\u{FAFF}' // CJK 互換漢字
    )
}

/// ハッシュの前に空白をそろえる。折り返しの位置やインデントが変わっても、同じ段落として扱う。
pub fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 段落の記録の鍵。正規化した本文の SHA-256 の先頭 32 桁(16 進)。
pub fn hash(text: &str) -> String {
    let digest = Sha256::digest(normalize(text).as_bytes());
    let mut hex = String::with_capacity(32);
    for b in digest.iter().take(16) {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_join_round_trip() {
        for src in [
            "",
            "a",
            "a\n",
            "一段落目です。\n二行目。\n\n二段落目。\n",
            "\n\n先頭に空行。\n\n\n\n三つの空行の後。",
            "前。\n\n```\ncode\n\nmore code\n```\n\n後。\n",
            "---\ntitle: x\n\nkey: y\n---\n\n本文です。\n",
            "未閉じのフェンス。\n\n```\ncode\n\nまだコード。\n",
            "CRLF の行。\r\n\r\n次。\r\n",
        ] {
            assert_eq!(join(&split(src)), src, "round trip: {src:?}");
        }
    }

    fn texts(blocks: &[Block]) -> Vec<&str> {
        blocks.iter().map(|b| b.text.as_str()).collect()
    }

    #[test]
    fn a_generated_region_is_one_verbatim_block_even_with_blank_lines_inside() {
        let src = "手で書いた段落です。\n\n<!-- BEGIN GENERATED: docs-index adr -->\n- [ADR-1](a.md) — 索引の行です\n\n- [ADR-2](b.md) — 空行の後の行です\n<!-- END GENERATED -->\n\n後ろの段落です。\n";
        let blocks = split(src);
        assert_eq!(join(&blocks), src, "round trip");
        let verbatim: Vec<&Block> = blocks.iter().filter(|b| b.verbatim).collect();
        assert_eq!(verbatim.len(), 1, "{blocks:?}");
        assert!(verbatim[0].text.starts_with("<!-- BEGIN GENERATED"));
        assert!(verbatim[0].text.ends_with("<!-- END GENERATED -->"));
        // 区間の外は、これまでどおり本文として残る。
        assert_eq!(
            texts(&blocks)
                .iter()
                .filter(|t| t.contains("段落です"))
                .count(),
            2
        );
        assert!(blocks.iter().filter(|b| !b.verbatim).count() == 2);
    }

    #[test]
    fn an_unclosed_generated_region_keeps_the_rest_verbatim_like_a_fence() {
        let src =
            "前の段落です。\n\n<!-- BEGIN GENERATED: x -->\n中の行です。\n\nまだ区間の中です。\n";
        let blocks = split(src);
        assert_eq!(join(&blocks), src);
        assert!(blocks.last().unwrap().verbatim);
        assert!(!blocks[0].verbatim);
    }

    #[test]
    fn items_split_bullets_numbers_and_the_intro_line() {
        let src = "手順:\n- 一つ目。\n- 二つ目\n  折り返しの行。\n  - ネストした項目。\n1. 番号付き。\n2) 別の記号。\n\n次の段落。\n";
        let blocks = split_with_items(src);
        assert_eq!(
            texts(&blocks),
            vec![
                "手順:",
                "- 一つ目。",
                "- 二つ目\n  折り返しの行。",
                "  - ネストした項目。",
                "1. 番号付き。",
                "2) 別の記号。",
                "次の段落。",
            ]
        );
        assert_eq!(join(&blocks), src, "往復で元に戻る");
    }

    #[test]
    fn items_round_trip_for_crlf_and_trailing_blank_lines() {
        for src in [
            "- 一\r\n- 二\r\n\r\n次。\r\n",
            "- 一\n- 二",
            "- 一\n- 二\n\n\n\n",
            "前置き\n* a\n+ b\n\n末尾。",
            "1. a\n\n```\n- code\n\n- more\n```\n\n- b\n",
        ] {
            assert_eq!(join(&split_with_items(src)), src, "{src:?}");
        }
    }

    #[test]
    fn items_leave_non_lists_fences_and_lookalikes_alone() {
        // 太字・水平線・年号・記号のあとに空白がない行は、項目でない。フェンスの中の `- ` も分けない。
        let src = "**太字**で始まる段落。\n\n---\n\n2026.11 のメモ。\n\n-記号の直後に字。\n\n```\n- code\n- more\n```\n";
        assert_eq!(split_with_items(src), split(src));
        // 項目が 1 つだけの段落は、そのまま 1 つ。
        let one = "- 唯一の項目。\n";
        assert_eq!(texts(&split_with_items(one)), vec!["- 唯一の項目。"]);
    }

    #[test]
    fn fence_with_blank_lines_is_one_verbatim_block() {
        let blocks = split("前。\n\n```\ncode\n\nmore\n```\n\n後。\n");
        assert_eq!(blocks.len(), 3);
        assert!(!blocks[0].verbatim);
        assert!(blocks[1].verbatim);
        assert_eq!(blocks[1].text, "```\ncode\n\nmore\n```");
        assert!(!blocks[2].verbatim);
    }

    #[test]
    fn a_table_is_a_paragraph_whose_lines_all_start_with_a_pipe() {
        assert!(is_table("| 項目 | 値 |\n|---|---|\n| 件数 | 3 |"));
        assert!(is_table("  | インデントした表 |"));
        assert!(
            !is_table("表の前の説明です。\n| 項目 | 値 |"),
            "導入の行が混ざる段落は表でない"
        );
        assert!(!is_table("日本語の段落です。"));
        assert!(!is_table(""));
    }

    #[test]
    fn front_matter_is_verbatim_only_at_the_start() {
        let blocks = split("---\ntitle: 題名\n---\n\n本文\n\n---\n\n罫線のあと\n");
        assert!(blocks[0].verbatim);
        assert!(!blocks[1].verbatim);
        assert!(
            !blocks[2].verbatim,
            "文書の途中の --- は front matter でない"
        );
    }

    #[test]
    fn block_text_has_no_trailing_newline() {
        let blocks = split("一行目\n二行目\n\n次\n");
        assert_eq!(blocks[0].text, "一行目\n二行目");
        assert_eq!(blocks[0].sep, "\n\n");
        assert_eq!(blocks[1].text, "次");
        assert_eq!(blocks[1].sep, "\n");
    }

    #[test]
    fn counts_kana_and_kanji_only() {
        assert_eq!(jp_count("Hello, world 123"), 0);
        assert_eq!(jp_count("日本語です。"), 5);
        assert_eq!(jp_count("カタカナ・ｶﾀｶﾅ"), 8);
        assert!(jp_count("検証") < MIN_JP_CHARS);
    }

    #[test]
    fn share_ignores_masks_and_whitespace() {
        assert_eq!(jp_share(""), 0.0);
        assert_eq!(jp_share("   "), 0.0);
        assert_eq!(jp_share("日本語"), 1.0);
        // 伏せ字の中の字と、空白は、分母に入れない。
        assert_eq!(jp_share("⟦P0⟧ ⟦P1⟧ を ⟦P2⟧ に"), 1.0);
        assert!((jp_share("日本 ab") - 0.5).abs() < 1e-9);
    }

    #[test]
    fn share_separates_english_with_japanese_labels_from_japanese_prose() {
        // 実際に、日本語の段落として数えられて、関所が整形を求めた英語の段落(ラベルの語だけが日本語)。
        let english = "既存手段: main.tf — 拡張: the site list and its `d1` mark already exist; the declaration hangs off them.";
        assert!(jp_count(english) >= MIN_JP_CHARS);
        assert!(jp_share(english) < MIN_JP_SHARE, "{}", jp_share(english));
        let adr = "先行例: owner/project `main.tf` before this change (one list, one token per entry)\n差分: 異なる — the entry changes from a repository name to `{ repo, d1 }`.";
        assert!(jp_share(adr) < MIN_JP_SHARE, "{}", jp_share(adr));
        // 日本語の文は、識別子が多くても(伏せ字にした後で)割合を満たす。
        let prose = "⟦P0⟧ は、サイトの一覧の ⟦P1⟧ から ⟦P2⟧ を宣言し、最初の配信より前に作る。";
        assert!(jp_share(prose) >= MIN_JP_SHARE, "{}", jp_share(prose));
        let list_item = "R1: #32 I1: D1 を tofu(または配信の action)が作る — 段1で実装";
        assert!(
            jp_share(list_item) >= MIN_JP_SHARE,
            "{}",
            jp_share(list_item)
        );
    }

    #[test]
    fn hash_ignores_wrapping_and_indentation() {
        assert_eq!(hash("これは\n  文です。"), hash("これは 文です。"));
        assert_ne!(hash("これは文です。"), hash("これは文でした。"));
        assert_eq!(hash("x").len(), 32);
    }
}
