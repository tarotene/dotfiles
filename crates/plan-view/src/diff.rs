//! 前の版との差分(段3)。節(`## `)の単位で、追加・削除・変更を数え、変更した節は行単位で見せる。
//!
//! 行の差分は `similar`(Myers 法)。節は、見出しの文で突き合わせる(同じ見出しが複数あるときは、
//! 出てきた順に組にする)。最初の `## ` より前(題名・メタ行)は比べない。
//!
//! 出力は、Markdown の中に差し込む raw HTML(`summary.rs` と同じ規則: **ブロックの中に空行を入れない**、
//! **見出し `h1`〜`h6` を使わない**)。差分の行は、空行も `<span>` で包むので、ブロックは割れない。

use crate::html_escape;
use crate::versions::Version;
use agent_session::outline::h2_sections;
use similar::{ChangeTag, TextDiff};

/// 変更した節に出す差分の、前後の文脈の行数。
const CONTEXT: usize = 1;
/// 1 つの節の差分に出す行の上限(超えたら、残りは省く)。
const MAX_LINES: usize = 120;

/// 節の見出しを、突き合わせ用に正規化する(Markdown の飾りと空白を落とす)。ページ内の JS も、同じ規則で
/// 見出しの文字列と突き合わせる(`plan-view.js` の `normTitle`)。
pub fn norm_title(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '`' | '*') && !c.is_whitespace())
        .collect()
}

/// 1 つの節の変更。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub title: String,
    pub added: usize,
    pub removed: usize,
    /// 差分の行(種類, 文)。前後の文脈つき。離れた変更の間は `Gap` で区切る。
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Add(String),
    Del(String),
    Eq(String),
    /// 変更と変更の間の省略。
    Gap,
    /// 行の上限で打ち切った。
    Cut,
}

/// 2 つの版の、節ごとの差分。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlanDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<Changed>,
}

impl PlanDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// 同じ見出しが複数あるときの突き合わせ用に、出てきた順の番号を付ける。
fn keyed(text: &str) -> Vec<(String, String, String)> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    h2_sections(text)
        .into_iter()
        .map(|(title, lines)| {
            let n = seen.entry(norm_title(&title)).or_insert(0);
            *n += 1;
            let key = format!("{}#{}", norm_title(&title), n);
            // 節の末尾の空行(次の見出しとの間の空き)だけの違いは、変更に数えない。
            (key, title, lines.join("\n").trim_end().to_string())
        })
        .collect()
}

/// `old` から `new` への、節ごとの差分。
pub fn diff_plans(old: &str, new: &str) -> PlanDiff {
    let (o, n) = (keyed(old), keyed(new));
    let mut out = PlanDiff::default();
    for (key, title, body) in &n {
        match o.iter().find(|(k, _, _)| k == key) {
            None => out.added.push(title.clone()),
            Some((_, _, old_body)) if old_body != body => {
                out.changed.push(changed_section(title, old_body, body));
            }
            Some(_) => {}
        }
    }
    for (key, title, _) in &o {
        if !n.iter().any(|(k, _, _)| k == key) {
            out.removed.push(title.clone());
        }
    }
    out
}

fn changed_section(title: &str, old: &str, new: &str) -> Changed {
    let diff = TextDiff::from_lines(old, new);
    let (mut added, mut removed) = (0, 0);
    let mut lines: Vec<Line> = Vec::new();
    for (gi, group) in diff.grouped_ops(CONTEXT).iter().enumerate() {
        if gi > 0 {
            lines.push(Line::Gap);
        }
        for op in group {
            for change in diff.iter_changes(op) {
                let text = change.value().trim_end_matches(['\n', '\r']).to_string();
                match change.tag() {
                    ChangeTag::Insert => {
                        added += 1;
                        lines.push(Line::Add(text));
                    }
                    ChangeTag::Delete => {
                        removed += 1;
                        lines.push(Line::Del(text));
                    }
                    ChangeTag::Equal => lines.push(Line::Eq(text)),
                }
            }
        }
    }
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        lines.push(Line::Cut);
    }
    Changed {
        title: title.to_string(),
        added,
        removed,
        lines,
    }
}

fn stat(d: &PlanDiff) -> String {
    if d.is_empty() {
        return "変更なし".into();
    }
    format!(
        "変更 {} 節・追加 {} 節・削除 {} 節",
        d.changed.len(),
        d.added.len(),
        d.removed.len()
    )
}

fn render_lines(lines: &[Line]) -> String {
    // 行は `display: block` の `<span>`(CSS)で、行の間に改行の文字を置かない(置くと、ブロックの間に空行ができる)。
    let mut s = String::from("<pre class=\"plan-diff-lines\">");
    for l in lines {
        // 行は、すべて `<span>` で包む(空行でも、HTML のブロックを割らない)。
        match l {
            Line::Add(t) => s.push_str(&format!(
                "<span class=\"plan-diff-add\">+ {}</span>",
                html_escape(t)
            )),
            Line::Del(t) => s.push_str(&format!(
                "<span class=\"plan-diff-del\">- {}</span>",
                html_escape(t)
            )),
            Line::Eq(t) => s.push_str(&format!(
                "<span class=\"plan-diff-eq\">  {}</span>",
                html_escape(t)
            )),
            Line::Gap => s.push_str("<span class=\"plan-diff-gap\">⋯</span>"),
            Line::Cut => s.push_str("<span class=\"plan-diff-gap\">(長いので、残りは省く)</span>"),
        }
    }
    s.push_str("</pre>");
    s
}

/// 1 つの比較(`from` の版 → 現在の版)のブロック。`hidden` でなければ、初めに見える。
fn render_block(from: &Version, current: u32, d: &PlanDiff, hidden: bool) -> String {
    let mut s = format!(
        "<div class=\"plan-diff-body\" data-from=\"{}\"{}>\n<p class=\"plan-diff-stat\">v{} → v{}: {}</p>\n",
        from.number,
        if hidden { " hidden" } else { "" },
        from.number,
        current,
        html_escape(&stat(d))
    );
    for t in &d.added {
        s.push_str(&format!(
            "<p class=\"plan-diff-note\"><span class=\"judge-badge\">追加</span> {}</p>\n",
            html_escape(t)
        ));
    }
    for t in &d.removed {
        s.push_str(&format!(
            "<p class=\"plan-diff-note\"><span class=\"judge-badge judge-badge-warn\">削除</span> {}</p>\n",
            html_escape(t)
        ));
    }
    for c in &d.changed {
        s.push_str(&format!(
            "<div class=\"plan-diff-section\">\n<p class=\"plan-diff-title\"><span class=\"judge-badge\">変更</span> {} <span class=\"plan-diff-count\">+{} −{}</span></p>\n{}\n</div>\n",
            html_escape(&c.title),
            c.added,
            c.removed,
            render_lines(&c.lines)
        ));
    }
    s.push_str("</div>");
    s
}

/// ページ内の JS が読む、見出しの印の一覧(`from` ごとの、追加・変更した節の正規化した見出し)。
fn marks_json(blocks: &[(u32, &PlanDiff)]) -> String {
    let arr: Vec<serde_json::Value> = blocks
        .iter()
        .map(|(from, d)| {
            serde_json::json!({
                "from": from,
                "added": d.added.iter().map(|t| norm_title(t)).collect::<Vec<_>>(),
                "changed": d.changed.iter().map(|c| norm_title(&c.title)).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::to_string(&arr)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c")
}

/// 前の版との差分のブロック全体(空行で区切らない、1 つの `<details>`)。前の版がなければ `None`。
/// `earlier` は、番号の昇順。初めに見えるのは、いちばん新しい前の版との差分。
pub fn render(earlier: &[Version], current_number: u32, current_text: &str) -> Option<String> {
    let last = earlier.last()?;
    let diffs: Vec<(&Version, PlanDiff)> = earlier
        .iter()
        .map(|v| (v, diff_plans(&v.text, current_text)))
        .collect();
    let mut s = format!(
        "<details class=\"plan-diff\" open>\n<summary>前の版との差分(v{} → v{}: {})</summary>\n",
        last.number,
        current_number,
        html_escape(&stat(&diffs.last().expect("last").1))
    );
    s.push_str("<p class=\"plan-diff-pick\"><label>比べる版 <select id=\"plan-diff-select\">\n");
    for (v, _) in diffs.iter().rev() {
        s.push_str(&format!(
            "<option value=\"{n}\" data-saved=\"{}\"{}>v{n}</option>\n",
            v.saved,
            if v.number == last.number {
                " selected"
            } else {
                ""
            },
            n = v.number,
        ));
    }
    s.push_str("</select></label></p>\n");
    for (v, d) in &diffs {
        s.push_str(&render_block(v, current_number, d, v.number != last.number));
        s.push('\n');
    }
    let marks: Vec<(u32, &PlanDiff)> = diffs.iter().map(|(v, d)| (v.number, d)).collect();
    s.push_str(&format!(
        "<script type=\"application/json\" id=\"plan-diff-marks\">{}</script>\n</details>",
        marks_json(&marks)
    ));
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(number: u32, text: &str) -> Version {
        Version {
            number,
            saved: 1_700_000_000 + u64::from(number),
            text: text.to_string(),
        }
    }

    const OLD: &str = "# 題\n\n## 一\n\n本文 A\n本文 B\n\n## 二\n\n- x\n\n## 消える\n\n古い\n";
    const NEW: &str = "# 題\n\n## 一\n\n本文 A\n本文 B'\n\n## 二\n\n- x\n\n## 増える\n\n新しい\n";

    #[test]
    fn titles_are_normalized() {
        assert_eq!(
            norm_title("`plan-view` の **版**  差分"),
            "plan-viewの版差分"
        );
    }

    #[test]
    fn sections_are_added_removed_and_changed() {
        let d = diff_plans(OLD, NEW);
        assert_eq!(d.added, ["増える"]);
        assert_eq!(d.removed, ["消える"]);
        assert_eq!(d.changed.len(), 1);
        let c = &d.changed[0];
        assert_eq!(c.title, "一");
        assert_eq!((c.added, c.removed), (1, 1));
        assert!(c.lines.contains(&Line::Del("本文 B".into())));
        assert!(c.lines.contains(&Line::Add("本文 B'".into())));
        // 変更のない節(`二`)は出ない。
        assert!(d.changed.iter().all(|x| x.title != "二"));
        assert!(diff_plans(OLD, OLD).is_empty());
    }

    #[test]
    fn trailing_blank_lines_are_not_a_change() {
        let a = "## 一\n\n本文\n\n## 二\n\nx\n";
        let b = "## 一\n\n本文\n## 二\n\nx\n\n\n";
        assert!(diff_plans(a, b).is_empty(), "{:?}", diff_plans(a, b));
    }

    #[test]
    fn duplicate_titles_pair_by_occurrence() {
        let old = "## 段\n\nA\n\n## 段\n\nB\n";
        let new = "## 段\n\nA\n\n## 段\n\nB2\n";
        let d = diff_plans(old, new);
        assert_eq!(d.changed.len(), 1);
        assert!(d.changed[0].lines.contains(&Line::Add("B2".into())));
        assert!(d.added.is_empty() && d.removed.is_empty());
    }

    #[test]
    fn far_apart_changes_get_a_gap_and_context() {
        let body = |a: &str, b: &str| {
            let mut s = String::from("## 長い\n\n");
            s.push_str(&format!("{a}\n"));
            for i in 0..10 {
                s.push_str(&format!("同じ {i}\n"));
            }
            s.push_str(&format!("{b}\n"));
            s
        };
        let d = diff_plans(&body("先頭", "末尾"), &body("先頭'", "末尾'"));
        let lines = &d.changed[0].lines;
        assert!(lines.contains(&Line::Gap), "{lines:?}");
        // 文脈は前後 1 行まで。離れた「同じ 5」は出ない。
        assert!(!lines.contains(&Line::Eq("同じ 5".into())));
    }

    #[test]
    fn long_diffs_are_cut() {
        let old = String::from("## 長い\n\n行\n");
        let new = String::from("## 長い\n\n")
            + &(0..400).map(|i| format!("新 {i}\n")).collect::<String>();
        let d = diff_plans(&old, &new);
        let lines = &d.changed[0].lines;
        assert_eq!(lines.len(), MAX_LINES + 1);
        assert_eq!(lines.last(), Some(&Line::Cut));
    }

    #[test]
    fn render_needs_an_earlier_version() {
        assert_eq!(render(&[], 1, NEW), None);
    }

    #[test]
    fn render_selects_the_latest_earlier_version_and_hides_the_rest() {
        let earlier = [v(1, OLD), v(2, NEW)];
        let h = render(&earlier, 3, NEW).unwrap();
        assert!(h.contains("前の版との差分(v2 → v3: 変更なし)"), "{h}");
        assert!(
            h.contains("<option value=\"2\" data-saved=\"1700000002\" selected>v2</option>"),
            "{h}"
        );
        assert!(
            h.contains("<option value=\"1\" data-saved=\"1700000001\">v1</option>"),
            "{h}"
        );
        // v2 のブロックは見え、v1 のブロックは hidden。
        assert!(
            h.contains("<div class=\"plan-diff-body\" data-from=\"2\">"),
            "{h}"
        );
        assert!(
            h.contains("<div class=\"plan-diff-body\" data-from=\"1\" hidden>"),
            "{h}"
        );
        assert!(
            h.contains("v1 → v3: 変更 1 節・追加 1 節・削除 1 節"),
            "{h}"
        );
    }

    #[test]
    fn marks_json_is_safe_inside_a_script_element() {
        let earlier = [v(1, "## 前\n\nx\n")];
        let h = render(&earlier, 2, "## </script> 後\n\ny\n").unwrap();
        let start = h.find("id=\"plan-diff-marks\">").unwrap() + "id=\"plan-diff-marks\">".len();
        let end = start + h[start..].find("</script>").unwrap();
        let json = &h[start..end];
        assert!(!json.contains('<'), "{json}");
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(v[0]["from"], 1);
        assert_eq!(v[0]["added"][0], "</script>後");
    }

    #[test]
    fn html_is_escaped_and_blocks_have_no_blank_lines_or_headings() {
        let earlier = [v(1, "## 一\n\n<b>古い</b>\n\n\n末\n")];
        let h = render(&earlier, 2, "## 一\n\n<i>新しい</i>\n\n\n末\n").unwrap();
        assert!(h.contains("- &lt;b&gt;古い&lt;/b&gt;"), "{h}");
        assert!(h.contains("+ &lt;i&gt;新しい&lt;/i&gt;"), "{h}");
        assert!(!h.contains("<b>") && !h.contains("<i>"), "{h}");
        for tag in ["<h1", "<h2", "<h3", "<h4", "<h5", "<h6"] {
            assert!(!h.contains(tag), "{tag}");
        }
        // 元の本文の空行は、`<span>` で包まれて、空行のまま残らない。
        assert!(!h.contains("\n\n"), "HTML のブロックが空行で割れる: {h:?}");
    }
}
