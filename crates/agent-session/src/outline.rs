//! プラン(Markdown)の骨格を、**表示のために**読む(plan-view が使う)。
//!
//! `plan-scope-gate`(要求インベントリ)・`plan-precedent-gate`(先行例との対比)は、同じ節を**判定のために**
//! 別に読む。向きが違う: gate は書式の欠けを deny するために厳しく読み、ここは読めたものを見せるために
//! 寛容に読む(読めない行は黙って飛ばす。エラーにしない)。gate の抽出をここへ寄せて 1 本にする移行は、
//! メッセージのバイト一致のテスト(`plan-scope-gate/tests/cmd/*.toml`)を守る必要があり、この段では行わない
//! (docs/agents/plan-view.md「構造化」)。
//!
//! 行は `\n` 区切り。フェンス(```` ``` ````・`~~~`)の内側は、見出しにも項目にも数えない。

use std::collections::BTreeSet;

/// `^\s*(```|~~~)`。
fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// `## ` で始まる節に分ける(フェンスの内側の `##` は見出しにしない)。最初の `## ` より前は含めない。
/// 戻り値は (見出しの文, 見出しの次の行から次の見出しの前までの行)。`###` 以下は、節の本文に残る。
pub fn h2_sections(src: &str) -> Vec<(String, Vec<&str>)> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    let mut fence = false;
    for line in src.lines() {
        let fence_line = is_fence(line);
        let b = line.as_bytes();
        let is_h2 = b.len() >= 3 && b.starts_with(b"##") && b[2].is_ascii_whitespace();
        if !fence && !fence_line && is_h2 {
            out.push((line[2..].trim().to_string(), Vec::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push(line);
        }
        if fence_line {
            fence = !fence;
        }
    }
    out
}

/// 節の本文の、行頭から始まる項目(`- ` `* ` `1. `)だけを取り出す。入れ子・続きの行・表・フェンスの中は取らない。
/// `[ ]` `[x]` は外す(紙のチェック欄は、いつも未記入から始める)。
pub fn top_level_items(lines: &[&str]) -> Vec<String> {
    let mut items = Vec::new();
    let mut fence = false;
    for line in lines {
        if is_fence(line) {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let rest = if let Some(r) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            r
        } else {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            match line[digits..].strip_prefix(". ") {
                Some(r) if digits > 0 => r,
                _ => continue,
            }
        };
        let rest = rest.trim();
        let rest = ["[ ] ", "[x] ", "[X] "]
            .iter()
            .find_map(|p| rest.strip_prefix(p))
            .unwrap_or(rest)
            .trim();
        if !rest.is_empty() {
            items.push(rest.to_string());
        }
    }
    items
}

/// 要求の処分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// 実装する段(`段1`・`段1〜3`・`段1・2`)。
    Stages(Vec<u32>),
    /// 閉じたタグ(`Blocked-Upstream`・`Obsolete`・`User-Excluded`・`Reference-Only`)。
    Tag(String),
    /// 読み取れなかった(gate が deny する形。表示では「未記載」と出す)。
    Unspecified,
}

/// 要求インベントリの 1 項目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    /// `R1` の形。
    pub id: String,
    /// `R1:` の後ろの全文(継続行を空白でつないだもの)。
    pub text: String,
    pub disposition: Disposition,
}

/// 設計判断(`- Dn:` の項目)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// `D1` の形。
    pub id: String,
    /// `D1:` の後ろの 1 文。
    pub summary: String,
    /// `軸`・`本命` などの従属行(キー, 値)。出てきた順。
    pub fields: Vec<(String, String)>,
}

impl Decision {
    /// 従属行の値(最初の 1 行)。
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// 段(実装の単位)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub number: u32,
    pub title: String,
}

/// 従属行のキーの閉語彙(`plan-precedent-gate` が見るトークンと、technology-selection の重い欄)。
const DECISION_KEYS: [&str; 12] = [
    "本命",
    "対抗馬",
    "外した候補",
    "既存手段",
    "先行例",
    "先行例なし",
    "差分",
    "戻せない",
    "実測",
    "未実測",
    "軸",
    "構造",
];

/// 閉じたタグ。
const CLOSED_TAGS: [&str; 4] = [
    "Blocked-Upstream",
    "Obsolete",
    "User-Excluded",
    "Reference-Only",
];

/// `R12:`・`R12.`・`R12)`・`**R12**:` の形の行頭(箇条書きの記号と空白は任意)から、(番号, 残り)を取る。
fn split_id(line: &str, letter: char) -> Option<(String, &str)> {
    let t = line.trim_start();
    let t = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .unwrap_or(t)
        .trim_start();
    let t = t.trim_start_matches('*');
    let t = t.strip_prefix(letter)?;
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let (num, rest) = t.split_at(digits);
    let rest = rest.trim_start_matches('*');
    let rest = rest
        .strip_prefix(':')
        .or_else(|| rest.strip_prefix('：'))
        .or_else(|| rest.strip_prefix('.'))
        .or_else(|| rest.strip_prefix(')'))?;
    Some((format!("{letter}{num}"), rest.trim()))
}

/// 文中の `段N`(`段1〜3`・`段1・2`・`段1、2` を含む)を、番号の集合にする。`段階`・`段落` のような数字のない語は飛ばす。
pub fn stages_in(text: &str) -> BTreeSet<u32> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = BTreeSet::new();
    let number = |from: usize| -> Option<(u32, usize)> {
        let mut i = from;
        let mut n: u32 = 0;
        while i < chars.len() && chars[i].is_ascii_digit() {
            n = n.saturating_mul(10).saturating_add(chars[i].to_digit(10)?);
            i += 1;
        }
        (i > from).then_some((n, i))
    };
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '段' {
            i += 1;
            continue;
        }
        let Some((first, mut j)) = number(i + 1) else {
            i += 1;
            continue;
        };
        out.insert(first);
        let mut last = first;
        // `〜`(範囲)と、`・`・`、`(並び)に、数字が直接続く間だけ読む。
        while j < chars.len() {
            let sep = chars[j];
            let Some((n, k)) = number(j + 1) else { break };
            match sep {
                '〜' | '~' | '-' | '–' if n >= last && n - last <= 20 => {
                    out.extend(last..=n);
                    last = n;
                }
                '・' | '、' | ',' | '/' => {
                    out.insert(n);
                    last = n;
                }
                _ => break,
            }
            j = k;
        }
        i = j.max(i + 1);
    }
    out
}

fn disposition_of(rest: &str) -> Disposition {
    let stages = stages_in(rest);
    if !stages.is_empty() {
        return Disposition::Stages(stages.into_iter().collect());
    }
    CLOSED_TAGS
        .iter()
        .find(|t| rest.contains(&format!("{t}:")))
        .map_or(Disposition::Unspecified, |t| Disposition::Tag((*t).into()))
}

/// `## 要求インベントリ` の項目。節がなければ空。
pub fn requirements(plan: &str) -> Vec<Requirement> {
    let mut out: Vec<Requirement> = Vec::new();
    for (title, lines) in h2_sections(plan) {
        if !title.starts_with("要求インベントリ") {
            continue;
        }
        let mut fence = false;
        for line in lines {
            if is_fence(line) {
                fence = !fence;
                continue;
            }
            if fence {
                continue;
            }
            if let Some((id, rest)) = split_id(line, 'R') {
                out.push(Requirement {
                    id,
                    text: rest.to_string(),
                    disposition: Disposition::Unspecified,
                });
            } else if line.starts_with([' ', '\t']) && !line.trim().is_empty() {
                // 折り返した継続行(処分が継続行にあることがある)。
                if let Some(r) = out.last_mut() {
                    r.text.push(' ');
                    r.text.push_str(line.trim());
                }
            }
        }
        break;
    }
    for r in &mut out {
        r.disposition = disposition_of(&r.text);
    }
    out
}

/// `## 先行例との対比` の設計判断(`- Dn:`)。節がなければ空。
pub fn decisions(plan: &str) -> Vec<Decision> {
    let mut out: Vec<Decision> = Vec::new();
    for (title, lines) in h2_sections(plan) {
        if !title.starts_with("先行例との対比") {
            continue;
        }
        let mut fence = false;
        for line in lines {
            if is_fence(line) {
                fence = !fence;
                continue;
            }
            if fence {
                continue;
            }
            if let Some((id, rest)) = split_id(line, 'D') {
                out.push(Decision {
                    id,
                    summary: rest.to_string(),
                    fields: Vec::new(),
                });
                continue;
            }
            let Some(d) = out.last_mut() else { continue };
            if !line.starts_with([' ', '\t']) || line.trim().is_empty() {
                continue;
            }
            let t = line.trim();
            let key_end = t.find([':', '：']);
            let key = key_end.map(|e| &t[..e]);
            if let (Some(e), Some(k)) = (key_end, key) {
                if DECISION_KEYS.contains(&k) {
                    let value = t[e..].trim_start_matches([':', '：']).trim().to_string();
                    d.fields.push((k.to_string(), value));
                    continue;
                }
            }
            // キーでない字下げの行は、直前の値(なければ要約)の続き。
            match d.fields.last_mut() {
                Some((_, v)) => {
                    v.push(' ');
                    v.push_str(t);
                }
                None => {
                    d.summary.push(' ');
                    d.summary.push_str(t);
                }
            }
        }
        break;
    }
    out
}

/// 段の一覧(番号の昇順、同じ番号は最初の見出し・項目を採る)。
/// 拾う形は 2 つ: 見出し `## 段1: …`・`### 段1: …`(`####` まで)と、行頭の項目 `- 段1: …`。
pub fn stages(plan: &str) -> Vec<Stage> {
    let mut found: Vec<Stage> = Vec::new();
    let mut fence = false;
    for line in plan.lines() {
        if is_fence(line) {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let t = line.trim_start();
        let (body, heading) = if t.starts_with('#') {
            let hashes = t.bytes().take_while(|b| *b == b'#').count();
            if !(2..=4).contains(&hashes) {
                continue;
            }
            (t[hashes..].trim_start(), true)
        } else if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            (r.trim_start().trim_start_matches('*'), false)
        } else {
            continue;
        };
        let Some(after) = body.strip_prefix('段') else {
            continue;
        };
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let Ok(number) = after[..digits].parse::<u32>() else {
            continue;
        };
        let rest = after[digits..].trim_start_matches('*');
        // 番号の直後は、`:`(項目も見出しも)か、空白(見出しだけ)。`段1〜4 は…` のような、段の範囲を述べる文は、段の項目ではない。
        let title = match rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
            Some(t) => t,
            None if heading && rest.starts_with(char::is_whitespace) => rest,
            None if heading && rest.is_empty() => rest,
            None => continue,
        }
        .trim()
        .to_string();
        if !found.iter().any(|s| s.number == number) {
            found.push(Stage { number, title });
        }
    }
    found.sort_by_key(|s| s.number);
    found
}

/// `## 本人の番` の項目(行頭の項目だけ)。節がなければ空。
pub fn human_turn(plan: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (title, lines) in h2_sections(plan) {
        if title.starts_with("本人の番") {
            out.extend(top_level_items(&lines));
        }
    }
    out
}

/// 見本の候補(`#### S1-A: …`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// `S1-A` の形。
    pub id: String,
    /// `S1-A:` の後ろ(見出しの文)。
    pub title: String,
}

/// 見本(`## 見本` の中の `### S1: …`)。候補を持たない見本は、見本そのものに OK・NG・保留を返す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// `S1` の形。
    pub id: String,
    /// `S1:` の後ろ(見出しの文。決めること)。
    pub title: String,
    pub candidates: Vec<Candidate>,
}

/// 見本の ID の文法。見本は `S` と数字(`S1`)、候補はその後ろに `-` と `A`〜`E` の 1 字(`S1-A`)。
/// 戻り値は (番号, 候補の字)。ページ内の JS が受ける形(`^S\d+(-[A-E])?$`)と同じに保つ。
fn parse_sample_id(s: &str) -> Option<(u32, Option<char>)> {
    let rest = s.strip_prefix('S')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let number: u32 = rest[..digits].parse().ok()?;
    match &rest[digits..] {
        "" => Some((number, None)),
        tail => {
            let mut cs = tail.strip_prefix('-')?.chars();
            let c = cs.next().filter(|c| ('A'..='E').contains(c))?;
            cs.next().is_none().then_some((number, Some(c)))
        }
    }
}

/// 見本の ID(`S1`・`S1-A`)の形か。
pub fn is_sample_id(s: &str) -> bool {
    parse_sample_id(s).is_some()
}

/// 見出し行(`###`・`####`)から、(ID, 見出しの文)を取る。ID は `:`・`：`・空白の手前まで。
fn sample_heading(line: &str) -> Option<(&str, String)> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if !(3..=4).contains(&hashes) || !line.as_bytes().get(hashes)?.is_ascii_whitespace() {
        return None;
    }
    let rest = line[hashes..].trim_start();
    let end = rest
        .find(|c: char| c == ':' || c == '：' || c.is_whitespace())
        .unwrap_or(rest.len());
    let (id, after) = rest.split_at(end);
    let after = after.trim_start();
    let after = after
        .strip_prefix(':')
        .or_else(|| after.strip_prefix('：'))
        .unwrap_or(after);
    Some((id, after.trim().to_string()))
}

/// `## 見本` の見本(`### Sn:`)と、その候補(`#### Sn-X:`)。節がなければ空。
/// 寛容に読む: ID の形に合わない見出し・見本のない候補・同じ ID の 2 つ目は、黙って飛ばす(見出しの段は問わない)。
pub fn samples(plan: &str) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    for (title, lines) in h2_sections(plan) {
        if !title.starts_with("見本") {
            continue;
        }
        let mut fence = false;
        for line in lines {
            if is_fence(line) {
                fence = !fence;
                continue;
            }
            if fence {
                continue;
            }
            let Some((id, title)) = sample_heading(line) else {
                continue;
            };
            let Some((number, candidate)) = parse_sample_id(id) else {
                continue;
            };
            if candidate.is_none() {
                if out.iter().any(|s| s.id == id) {
                    continue;
                }
                out.push(Sample {
                    id: id.to_string(),
                    title,
                    candidates: Vec::new(),
                });
                continue;
            }
            // 候補は、直前の見本のものだけ(別の見本の候補や、見本のない候補は飛ばす)。
            let owner = format!("S{number}");
            let Some(sample) = out.last_mut().filter(|s| s.id == owner) else {
                continue;
            };
            if sample.candidates.iter().any(|c| c.id == id) {
                continue;
            }
            sample.candidates.push(Candidate {
                id: id.to_string(),
                title,
            });
        }
        break;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# 題\n\n## Context\n\n- 載らない\n\n## 要求インベントリ\n\n- R1: 「依頼」 — 段1〜3(全体)\n- R2: 回答 — 段2・4\n- R3: 保留 — Obsolete: 済\n- R4: 処分なし\n- R5: 折り返し\n  — 段5で実装\n- **R6**: 太字 — 段6\n\n## 先行例との対比\n\n構造: single-column — 軸: independence=interdependent\n\n- D1: 前処理で行う\n  本命: なし — 延長\n  対抗馬: Lua フィルタ(内蔵)\n  先行例: crates/x/src/lib.rs (取得 2026-11-30)\n  差分: 一致\n  軸: 表現不可能 — 型\n- D2: 待受けは自前\n  先行例なし: 探した範囲\n  戻せない: 人手 — 手順\n  続きの行\n  軸: 還元\n\n## 段(stacked PR)\n\n- 段0: 済\n- 段1: 土台と印刷。印刷ボタン\n- **段2**: 構造化\n\n### 段3: 版の差分\n\n```text\n- 段9: フェンスの中\n## 見出しでない\n```\n\n## 本人の番\n\n- S0 の使い捨てセッションで 1 回抜ける\n  - 入れ子\n- [ ] 既定を決める\n";

    #[test]
    fn requirements_and_dispositions() {
        let r = requirements(PLAN);
        let ids: Vec<_> = r.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["R1", "R2", "R3", "R4", "R5", "R6"]);
        assert_eq!(r[0].disposition, Disposition::Stages(vec![1, 2, 3]));
        assert_eq!(r[1].disposition, Disposition::Stages(vec![2, 4]));
        assert_eq!(r[2].disposition, Disposition::Tag("Obsolete".into()));
        assert_eq!(r[3].disposition, Disposition::Unspecified);
        // 処分が継続行にあっても、同じ項目として読む。
        assert_eq!(r[4].disposition, Disposition::Stages(vec![5]));
        assert!(r[4].text.contains("折り返し"));
        assert_eq!(r[5].id, "R6");
        assert_eq!(r[5].disposition, Disposition::Stages(vec![6]));
        assert_eq!(requirements("# t\n\n## 設計\n\n- R1: x — 段1\n"), vec![]);
    }

    #[test]
    fn stages_in_text() {
        let s = |t: &str| stages_in(t).into_iter().collect::<Vec<_>>();
        assert_eq!(s("段1"), [1]);
        assert_eq!(s("段1〜5(全体)"), [1, 2, 3, 4, 5]);
        assert_eq!(s("段1・2"), [1, 2]);
        assert_eq!(s("段2と段4"), [2, 4]);
        assert_eq!(s("段階が違う。段落も"), Vec::<u32>::new());
        assert_eq!(s("段12"), [12]);
        // 逆順・極端に広い範囲は、範囲として読まない(最初の番号だけ)。
        assert_eq!(s("段5〜2"), [5]);
        assert_eq!(s("段1〜999"), [1]);
    }

    #[test]
    fn decisions_with_fields() {
        let d = decisions(PLAN);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].id, "D1");
        assert_eq!(d[0].summary, "前処理で行う");
        assert_eq!(d[0].field("本命"), Some("なし — 延長"));
        assert_eq!(d[0].field("対抗馬"), Some("Lua フィルタ(内蔵)"));
        assert_eq!(d[0].field("軸"), Some("表現不可能 — 型"));
        assert_eq!(d[0].field("戻せない"), None);
        assert_eq!(d[1].field("先行例なし"), Some("探した範囲"));
        // キーでない字下げの行は、直前の値に続く。
        assert_eq!(d[1].field("戻せない"), Some("人手 — 手順 続きの行"));
        // `構造:` の行は、Dn に属さない。
        assert!(d.iter().all(|x| x.field("構造").is_none()));
    }

    #[test]
    fn stage_list_from_headings_and_bullets() {
        let s = stages(PLAN);
        let nums: Vec<_> = s.iter().map(|x| x.number).collect();
        assert_eq!(nums, [0, 1, 2, 3]);
        assert_eq!(s[1].title, "土台と印刷。印刷ボタン");
        assert_eq!(s[2].title, "構造化");
        assert_eq!(s[3].title, "版の差分");
        // フェンスの中の `段9:` は、段に数えない。
        assert!(s.iter().all(|x| x.number != 9));
    }

    #[test]
    fn a_sentence_about_a_range_of_stages_is_not_a_stage() {
        let plan = "## 設計の骨子\n\n- 段1〜4 は **サーバーなしの静的 HTML**。段5 だけが待受けを持つ。\n- 段2 のあとで決める\n\n## 段\n\n- 段1: 土台\n- **段2**: 構造化\n\n### 段3 版の差分\n\n#### 段4\n";
        let s = stages(plan);
        let got: Vec<(u32, &str)> = s.iter().map(|x| (x.number, x.title.as_str())).collect();
        assert_eq!(
            got,
            vec![(1, "土台"), (2, "構造化"), (3, "版の差分"), (4, "")]
        );
    }

    #[test]
    fn human_turn_items() {
        assert_eq!(
            human_turn(PLAN),
            ["S0 の使い捨てセッションで 1 回抜ける", "既定を決める"]
        );
        assert!(human_turn("# t\n\n## 検証\n\n- a\n").is_empty());
    }

    const SAMPLES: &str = "# 題\n\n## 設計\n\n### S9: 見本の節の外は読まない\n\n## 見本\n\n本文\n\n### S1: 状態の表示位置\n\n#### S1-A: ヘッダに常時表示\n\n```html mock\n<p>a</p>\n```\n\n#### S1-B：項目の横に出す\n\n#### S1-F: 範囲の外の字\n\n#### S1-A: 重複\n\n### S2: 配色\n\n```text\n### S3: フェンスの中\n```\n\n#### S5-A: 見本のない候補\n\n#### S2-C: 直前の見本の候補\n\n### S1: 重複した見本\n\n### 見出しだが ID でない\n\n##### S7: 5 段は読まない\n\n### S10 空白だけで続く\n\n## 検証\n\n### S11: 節の外\n";

    #[test]
    fn samples_and_their_candidates() {
        let s = samples(SAMPLES);
        let got: Vec<(&str, &str, Vec<&str>)> = s
            .iter()
            .map(|x| {
                (
                    x.id.as_str(),
                    x.title.as_str(),
                    x.candidates.iter().map(|c| c.id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("S1", "状態の表示位置", vec!["S1-A", "S1-B"]),
                ("S2", "配色", vec!["S2-C"]),
                ("S10", "空白だけで続く", vec![]),
            ]
        );
        // 全角のコロンでも読み、候補の文は見出しの文。重複は最初のものを採る。
        assert_eq!(s[0].candidates[0].title, "ヘッダに常時表示");
        assert_eq!(s[0].candidates[1].title, "項目の横に出す");
    }

    #[test]
    fn samples_need_the_section() {
        assert!(samples("# t\n\n## 設計\n\n### S1: x\n").is_empty());
        assert!(samples("# t\n\n## 見本\n\n本文だけ\n").is_empty());
    }

    #[test]
    fn sample_id_grammar() {
        for ok in ["S1", "S12", "S1-A", "S10-E"] {
            assert!(is_sample_id(ok), "{ok}");
        }
        for ng in [
            "",
            "S",
            "s1",
            "S1-",
            "S1-F",
            "S1-a",
            "S1-AB",
            "S1A",
            "S-1",
            "D1",
            "S1-A-B",
            "S1 ",
            "S99999999999",
        ] {
            assert!(!is_sample_id(ng), "{ng:?}");
        }
    }

    #[test]
    fn sections_skip_fences_and_deeper_headings() {
        let src = "# t\n\n前置き\n\n## 一\n\n本文\n\n```bash\n## これは見出しでない\n```\n\n### 子\n\n## 二\n- x\n";
        let s = h2_sections(src);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, "一");
        assert!(s[0].1.contains(&"### 子"));
        assert!(s[0].1.contains(&"## これは見出しでない"));
        assert_eq!(s[1].0, "二");
        assert_eq!(s[1].1, vec!["- x"]);
    }

    #[test]
    fn top_level_items_only() {
        let lines = [
            "- 一つ目",
            "  - 入れ子",
            "* 二つ目",
            "12. 三つ目",
            "- [ ] 四つ目",
            "- [x] 五つ目",
            "| 表 | 行 |",
            "続きの文",
            "```",
            "- 中",
            "```",
            "-",
            "1.x",
        ];
        assert_eq!(
            top_level_items(&lines),
            ["一つ目", "二つ目", "三つ目", "四つ目", "五つ目"]
        );
    }

    #[test]
    fn this_repos_real_plan_shape_is_readable() {
        // 実際のプランの形(2026-11-30 の計画)で、骨格が空にならないことの回帰。
        let plan = "# t\n\n## 要求インベントリ\n\n- R1: 「…」 — 段1〜5(全体)\n- R3: 「…」 — 段0(済。案の一覧はチャット)\n\n## 先行例との対比\n\n構造: single-column — 軸: a=b — 退けた: step(理由)\n\n- D1: 構造化は Rust\n  本命: なし — 延長\n  軸: 表現不可能 — 型\n\n## 段(stacked PR の単一チェーン)\n\n- 段0: 済(提示)。\n- 段1: 土台と印刷。\n";
        assert_eq!(requirements(plan).len(), 2);
        assert_eq!(decisions(plan).len(), 1);
        assert_eq!(stages(plan).len(), 2);
    }
}
