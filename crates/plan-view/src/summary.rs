//! プランの冒頭に足す、構造化した要約(段2)。
//!
//! 入れるのは次の 4 つ。どれも、プランの本文を**読み取って**並べ直すだけで、LLM は呼ばない。本文の行は
//! 書き換えない(元の節は、そのまま下に残る)。読み取れなかったものは、黙って出さない(エラーにしない)。
//!
//! 1. 要約(段の数・要求の処分の内訳・設計判断の数・戻せないものの有無・本人の番の件数)
//! 2. 本人の番(`## 本人の番` の項目。節がなければ、そう書く)
//! 3. 要求と段の対応表(`<details>`。要求ごとに、実装する段に印を付ける)
//! 4. 設計判断のカード(軸・本命と対抗馬の横並び・先行例・戻せないもの)
//!
//! 読み取りは `agent_session::outline`(gate とは別の、寛容な読み)。
//!
//! 出力は、Markdown の中に差し込む raw HTML。**HTML のブロックの中に空行を入れない**(空行で、
//! commonmark の HTML ブロックが終わり、続きが Markdown として読まれる)。例外は `<aside class="judge-turn">`
//! で、中身を Markdown として描かせるために、わざと空行で挟む(項目に `code` やリンクがあるため)。
//! 生成する HTML に `h1`〜`h6` は使わない(ページ内の JS が、本文の `h2` と原文の `## ` を数で突き合わせるため)。

use crate::html_escape;
use agent_session::outline::{self, Decision, Disposition, Requirement, Sample, Stage};

/// 表・カードの 1 行の長さの上限(文字数)。長い文は、全文が本文にあるので、ここでは切る。
const CELL_CHARS: usize = 34;
const CARD_SUMMARY_CHARS: usize = 64;
const CARD_VALUE_CHARS: usize = 44;

/// 表示用に、Markdown の飾りを外して、長ければ切る。
fn plain(s: &str, max: usize) -> String {
    let t = s.replace(['`', '*'], "");
    let t = t.trim();
    if t.chars().count() <= max {
        t.to_string()
    } else {
        let head: String = t.chars().take(max).collect();
        format!("{head}…")
    }
}

/// `値 — 理由` の、値だけ。
fn head_of(s: &str) -> &str {
    s.split(" — ").next().unwrap_or(s).trim()
}

fn dt_dd(label: &str, value: &str) -> String {
    format!(
        "<div><dt>{}</dt><dd>{}</dd></div>\n",
        html_escape(label),
        html_escape(value)
    )
}

fn grid(
    reqs: &[Requirement],
    decs: &[Decision],
    samples: &[Sample],
    stages: &[Stage],
    turn: &[String],
) -> String {
    let mut s =
        String::from("<section class=\"judge-summary\" aria-label=\"プランの要約\">\n<dl>\n");
    if !stages.is_empty() {
        s.push_str(&dt_dd("段", &format!("{} 段", stages.len())));
    }
    if !reqs.is_empty() {
        let staged = reqs
            .iter()
            .filter(|r| matches!(r.disposition, Disposition::Stages(_)))
            .count();
        let tagged = reqs
            .iter()
            .filter(|r| matches!(r.disposition, Disposition::Tag(_)))
            .count();
        let none = reqs.len() - staged - tagged;
        let mut v = format!(
            "{} 件(段に割当 {staged}・棄却や参照のみ {tagged}",
            reqs.len()
        );
        if none > 0 {
            v.push_str(&format!("・未記載 {none}"));
        }
        v.push(')');
        s.push_str(&dt_dd("要求", &v));
    }
    if !decs.is_empty() {
        s.push_str(&dt_dd("設計判断", &format!("{} 件", decs.len())));
        let irreversible: Vec<&str> = decs
            .iter()
            .filter(|d| d.field("戻せない").is_some())
            .map(|d| d.id.as_str())
            .collect();
        let v = if irreversible.is_empty() {
            "なし".to_string()
        } else {
            format!("あり({})", irreversible.join("・"))
        };
        s.push_str(&dt_dd("戻せないもの", &v));
    }
    if !samples.is_empty() {
        s.push_str(&dt_dd("見本", &format!("{} 件", samples.len())));
    }
    let v = if turn.is_empty() {
        "なし".to_string()
    } else {
        format!("{} 件", turn.len())
    };
    s.push_str(&dt_dd("本人の番", &v));
    s.push_str("</dl>\n</section>");
    s
}

/// 本人の番。中身は Markdown として描かせる(空行で挟む)。
///
/// 項目がないとき(「なし」と書く枠)は、class `judge-turn-empty` を足す。画面では、節がないことを言う枠として残すが、
/// 紙では、要約の枠の「本人の番: なし」が同じことを言うので、CSS が刷らない(2026-12-02、実 Chrome の PDF で、
/// 太い枠が 1 ページ目に刷られるのを確認した)。
fn turn_block(turn: &[String]) -> String {
    let class = if turn.is_empty() {
        "judge-turn judge-turn-empty"
    } else {
        "judge-turn"
    };
    let mut s = format!("<aside class=\"{class}\" aria-label=\"本人の番\">\n\n**本人の番**\n\n");
    if turn.is_empty() {
        s.push_str("なし(`## 本人の番` の節がありません)\n");
    } else {
        for t in turn {
            s.push_str(&format!("- {t}\n"));
        }
    }
    s.push_str("\n</aside>");
    s
}

fn matrix(reqs: &[Requirement], stages: &[Stage]) -> Option<String> {
    let any = reqs
        .iter()
        .any(|r| matches!(&r.disposition, Disposition::Stages(v) if v.iter().any(|n| stages.iter().any(|s| s.number == *n))));
    if !any {
        return None;
    }
    let mut s = format!(
        "<details class=\"plan-matrix\">\n<summary>要求と段の対応({} 件 × {} 段)</summary>\n<div class=\"plan-matrix-scroll\">\n<table>\n<thead>\n<tr><th scope=\"col\">要求</th>",
        reqs.len(),
        stages.len()
    );
    for st in stages {
        s.push_str(&format!(
            "<th scope=\"col\" title=\"{}\">段{}</th>",
            html_escape(&plain(&st.title, 40)).replace('"', "&quot;"),
            st.number
        ));
    }
    s.push_str("<th scope=\"col\">その他</th></tr>\n</thead>\n<tbody>\n");
    for r in reqs {
        let label = plain(head_of(&r.text), CELL_CHARS);
        s.push_str(&format!(
            "<tr><th scope=\"row\">{} {}</th>",
            html_escape(&r.id),
            html_escape(&label)
        ));
        let assigned: &[u32] = match &r.disposition {
            Disposition::Stages(v) => v,
            _ => &[],
        };
        for st in stages {
            if assigned.contains(&st.number) {
                s.push_str(&format!("<td aria-label=\"段{}で実装\">●</td>", st.number));
            } else {
                s.push_str("<td></td>");
            }
        }
        let other = match &r.disposition {
            Disposition::Tag(t) => t.clone(),
            Disposition::Unspecified => "未記載".to_string(),
            // 段の一覧にない番号(例: 段0)だけを指す要求は、番号を出す。
            Disposition::Stages(v) => v
                .iter()
                .filter(|n| !stages.iter().any(|s| s.number == **n))
                .map(|n| format!("段{n}"))
                .collect::<Vec<_>>()
                .join("・"),
        };
        s.push_str(&format!("<td>{}</td></tr>\n", html_escape(&other)));
    }
    s.push_str("</tbody>\n</table>\n</div>\n</details>");
    Some(s)
}

fn card(d: &Decision) -> String {
    let mut s = String::from("<article class=\"judge-card\">\n<header>");
    s.push_str(&format!(
        "<span class=\"judge-card-id\">{}</span>",
        html_escape(&d.id)
    ));
    if let Some(axis) = d.field("軸") {
        let a = head_of(axis);
        if !a.is_empty() {
            s.push_str(&format!(
                "<span class=\"judge-badge\">軸: {}</span>",
                html_escape(&plain(a, 12))
            ));
        }
    }
    if let Some(irr) = d.field("戻せない") {
        s.push_str(&format!(
            "<span class=\"judge-badge judge-badge-warn\">戻せない: {}</span>",
            html_escape(&plain(head_of(irr), 12))
        ));
    }
    s.push_str("</header>\n");
    s.push_str(&format!(
        "<p class=\"judge-card-summary\">{}</p>\n",
        html_escape(&plain(&d.summary, CARD_SUMMARY_CHARS))
    ));
    let (honmei, taikoba) = (d.field("本命"), d.field("対抗馬"));
    if honmei.is_some() || taikoba.is_some() {
        s.push_str("<dl class=\"plan-card-vs\">\n");
        for (label, v) in [("本命", honmei), ("対抗馬", taikoba)] {
            s.push_str(&format!(
                "<div><dt>{label}</dt><dd>{}</dd></div>\n",
                html_escape(&plain(v.unwrap_or("—"), CARD_VALUE_CHARS))
            ));
        }
        s.push_str("</dl>\n");
    }
    let src = if d.field("先行例なし").is_some() {
        "先行例なし".to_string()
    } else if d.field("先行例").is_some() {
        match d.field("差分").map(head_of) {
            Some(diff) if !diff.is_empty() => format!("先行例あり(差分: {})", plain(diff, 8)),
            _ => "先行例あり".to_string(),
        }
    } else {
        "先行例の記載なし".to_string()
    };
    s.push_str(&format!(
        "<p class=\"plan-card-src\">{}</p>\n",
        html_escape(&src)
    ));
    s.push_str(&review_fieldset(&d.id));
    s.push_str("</article>\n");
    s
}

/// 設計判断ごとの裁定の入力欄。初めは**どれも選ばない**(未決を、OK にしない。共通基準 F2)。ページ内の JS が、
/// 差し戻しの文の組み立てに読む(`data-dn`)。
fn review_fieldset(id: &str) -> String {
    let id = html_escape(id);
    format!(
        "<fieldset class=\"plan-card-review\" data-dn=\"{id}\">\n<legend>{id} の裁定</legend>\n<label><input type=\"radio\" name=\"review-{id}\" value=\"OK\"> OK</label>\n<label><input type=\"radio\" name=\"review-{id}\" value=\"NG\"> NG</label>\n<label><input type=\"radio\" name=\"review-{id}\" value=\"保留\"> 保留</label>\n<input type=\"text\" class=\"plan-card-memo\" aria-label=\"{id} のメモ\" placeholder=\"メモ(NG・保留の理由)\" autocomplete=\"off\">\n</fieldset>\n"
    )
}

/// フィードバックの文を組み立てる枠(`<details>`)。ページ内の JS が、設計判断の裁定・文へのメモ・全体のメモから、
/// 端末に貼る文を作る。**送信はしない**(コピーするだけ)。プランに骨格がなくても、文へのメモのために、常に出す。
pub fn review_panel() -> String {
    "<details class=\"plan-review\">\n<summary>フィードバックの文を組み立てる</summary>\n<p class=\"plan-review-help\">設計判断の OK・NG・保留、文を選んで付けたメモ、全体のメモから、端末の差し戻しの欄に貼る文を作ります(この画面から送りはしません)。文は、画面の上の「選んだ文にメモ」で付けます。</p>\n<ul class=\"plan-notes\" aria-label=\"文へのメモ\"></ul>\n<p class=\"plan-review-overall\"><label>全体へのメモ<textarea class=\"plan-review-overall-text\" rows=\"3\"></textarea></label></p>\n<p class=\"plan-review-actions\"><button type=\"button\" class=\"btn btn-main\" data-act=\"build-feedback\">文を組み立ててコピー</button><button type=\"button\" class=\"btn btn-sub\" data-act=\"clear-review\">入力を消す</button><span class=\"status\" role=\"status\" hidden></span></p>\n<textarea class=\"plan-review-preview\" rows=\"9\" readonly hidden aria-label=\"組み立てた文\"></textarea>\n</details>".to_string()
}

/// 設計判断のカードの一覧。開いた状態の `<details>`(高いので、閉じられるようにする)。
fn cards(decs: &[Decision]) -> String {
    let mut s = format!(
        "<details class=\"plan-decisions\" open>\n<summary>設計判断の一覧({} 件。全文は「先行例との対比」の節)</summary>\n<div class=\"judge-cards\">\n",
        decs.len()
    );
    for d in decs {
        s.push_str(&card(d));
    }
    s.push_str("</div>\n</details>");
    s
}

/// 見本の裁定の入力欄。候補があれば、採用する候補(ラジオ。「どれも採らない」を持つ)と、OK・NG・保留とメモ。
/// 初めは、**どれも選ばない**(未決を OK にしない。共通基準 F2)。ページ内の JS が、差し戻しの文の組み立てと、
/// 承認の枠の「未決の見本」の表示に読む(`data-sample`・`data-role`)。
fn sample_review_fieldset(s: &Sample) -> String {
    let id = html_escape(&s.id);
    let mut f = format!(
        "<fieldset class=\"plan-sample-review\" data-sample=\"{id}\">\n<legend>{id} の裁定</legend>\n"
    );
    if !s.candidates.is_empty() {
        f.push_str("<span class=\"plan-sample-label\">採用する候補</span>\n");
        for c in &s.candidates {
            let cid = html_escape(&c.id);
            let letter = c.id.rsplit_once('-').map_or("", |(_, l)| l);
            f.push_str(&format!(
                "<label><input type=\"radio\" name=\"sample-pick-{id}\" data-role=\"pick\" value=\"{cid}\"> {}: {}</label>\n",
                html_escape(letter),
                html_escape(&plain(&c.title, CARD_VALUE_CHARS))
            ));
        }
        f.push_str(&format!(
            "<label><input type=\"radio\" name=\"sample-pick-{id}\" data-role=\"pick\" value=\"none\"> どれも採らない</label>\n"
        ));
    }
    f.push_str("<span class=\"plan-sample-label\">裁定</span>\n");
    for v in ["OK", "NG", "保留"] {
        f.push_str(&format!(
            "<label><input type=\"radio\" name=\"sample-verdict-{id}\" data-role=\"verdict\" value=\"{v}\"> {v}</label>\n"
        ));
    }
    f.push_str(&format!(
        "<input type=\"text\" class=\"plan-card-memo\" aria-label=\"{id} のメモ\" placeholder=\"メモ(理由・直す点)\" autocomplete=\"off\">\n</fieldset>\n"
    ));
    f
}

/// 見本のカード。決めること(見出しの文)・候補の一覧・本文の見本への移動・裁定の入力欄。
fn sample_card(s: &Sample) -> String {
    let id = html_escape(&s.id);
    let mut c = format!(
        "<article class=\"judge-card plan-sample\" data-sample=\"{id}\">\n<header><span class=\"judge-card-id\">{id}</span></header>\n<p class=\"judge-card-summary\">{}</p>\n",
        html_escape(&plain(&s.title, CARD_SUMMARY_CHARS))
    );
    // 候補の名前は、下の「採用する候補」のラジオが持つ(ここに並べると、同じ文が 2 度出る)。
    c.push_str(&format!(
        "<p class=\"plan-card-src\"><button type=\"button\" class=\"btn-link\" data-act=\"goto-sample\" data-sample=\"{id}\">本文の {id} を見る</button></p>\n"
    ));
    c.push_str(&sample_review_fieldset(s));
    c.push_str("</article>\n");
    c
}

/// 見本のカードの一覧。設計判断のカードと同じ型の、開いた状態の `<details>`。
fn sample_cards(samples: &[Sample]) -> String {
    let mut s = format!(
        "<details class=\"plan-samples\" open>\n<summary>見本の一覧({} 件。見本は本文の「見本」の節)</summary>\n<div class=\"judge-cards\">\n",
        samples.len()
    );
    for sample in samples {
        s.push_str(&sample_card(sample));
    }
    s.push_str("</div>\n</details>");
    s
}

/// 冒頭に足すブロック(空行で区切った raw HTML と Markdown)。読み取れる骨格が何もなければ `None`。
pub fn summary_blocks(plan: &str) -> Option<String> {
    summary_blocks_with(plan, None)
}

/// [`summary_blocks`] に、要約の 1 行(枠)の次へ差し込むブロック(段の連鎖図)を足せる版。
pub fn summary_blocks_with(plan: &str, after_grid: Option<String>) -> Option<String> {
    let reqs = outline::requirements(plan);
    let decs = outline::decisions(plan);
    let stages: Vec<Stage> = outline::stages(plan)
        .into_iter()
        .filter(|s| s.number >= 1)
        .collect();
    let turn = outline::human_turn(plan);
    let samples = outline::samples(plan);
    if reqs.is_empty()
        && decs.is_empty()
        && samples.is_empty()
        && stages.is_empty()
        && turn.is_empty()
    {
        return None;
    }
    let mut blocks = vec![grid(&reqs, &decs, &samples, &stages, &turn)];
    blocks.extend(after_grid);
    blocks.push(turn_block(&turn));
    if let Some(m) = matrix(&reqs, &stages) {
        blocks.push(m);
    }
    if !decs.is_empty() {
        blocks.push(cards(&decs));
    }
    if !samples.is_empty() {
        blocks.push(sample_cards(&samples));
    }
    Some(blocks.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# 題\n\n## 要求インベントリ\n\n- R1: 「依頼 <1>」 — 段1〜2\n- R2: 回答 — 段2\n- R3: 保留 — Obsolete: 済\n- R4: 処分なし\n\n## 先行例との対比\n\n- D1: 前処理で行う\n  本命: なし — 延長\n  対抗馬: Lua フィルタ\n  先行例: crates/x/src/lib.rs (取得 2026-11-30)\n  差分: 一致\n  軸: 表現不可能 — 型\n- D2: 待受けは自前 <script>\n  先行例なし: 探した範囲\n  戻せない: 人手 — 手順\n  軸: 還元\n\n## 段\n\n- 段1: 土台\n- 段2: 構造化\n\n## 本人の番\n\n- 1 回抜ける `claude`\n";

    #[test]
    fn plain_text_has_no_summary() {
        assert_eq!(summary_blocks("# 題\n\n本文だけ\n"), None);
    }

    #[test]
    fn grid_counts() {
        let b = summary_blocks(PLAN).unwrap();
        assert!(b.contains("<dt>段</dt><dd>2 段</dd>"), "{b}");
        assert!(
            b.contains("<dt>要求</dt><dd>4 件(段に割当 2・棄却や参照のみ 1・未記載 1)</dd>"),
            "{b}"
        );
        assert!(b.contains("<dt>設計判断</dt><dd>2 件</dd>"), "{b}");
        assert!(b.contains("<dt>戻せないもの</dt><dd>あり(D2)</dd>"), "{b}");
        assert!(b.contains("<dt>本人の番</dt><dd>1 件</dd>"), "{b}");
    }

    #[test]
    fn turn_is_markdown_and_empty_is_said() {
        let b = summary_blocks(PLAN).unwrap();
        assert!(b.contains("<aside class=\"judge-turn\" aria-label=\"本人の番\">\n\n**本人の番**\n\n- 1 回抜ける `claude`\n\n</aside>"), "{b}");
        let none = summary_blocks("# t\n\n## 要求インベントリ\n\n- R1: x — 段1\n").unwrap();
        assert!(
            none.contains("なし(`## 本人の番` の節がありません)"),
            "{none}"
        );
        // 空の枠にだけ、紙で隠す印が付く。項目のある枠には付かない(紙に刷る)。
        assert!(
            none.contains("<aside class=\"judge-turn judge-turn-empty\" aria-label=\"本人の番\">"),
            "{none}"
        );
        assert!(!b.contains("judge-turn-empty"), "{b}");
        assert!(none.contains("<dt>本人の番</dt><dd>なし</dd>"), "{none}");
    }

    #[test]
    fn matrix_marks_stages_and_other() {
        let b = summary_blocks(PLAN).unwrap();
        assert!(
            b.contains("<summary>要求と段の対応(4 件 × 2 段)</summary>"),
            "{b}"
        );
        // R1(段1〜2): 両方に印。R2(段2): 段2 だけ。R3: その他に Obsolete。R4: 未記載。
        assert!(b.contains("<th scope=\"row\">R1 「依頼 &lt;1&gt;」</th><td aria-label=\"段1で実装\">●</td><td aria-label=\"段2で実装\">●</td><td></td></tr>"), "{b}");
        assert!(b.contains("<th scope=\"row\">R2 回答</th><td></td><td aria-label=\"段2で実装\">●</td><td></td></tr>"), "{b}");
        assert!(
            b.contains("<th scope=\"row\">R3 保留</th><td></td><td></td><td>Obsolete</td></tr>"),
            "{b}"
        );
        assert!(
            b.contains("<th scope=\"row\">R4 処分なし</th><td></td><td></td><td>未記載</td></tr>"),
            "{b}"
        );
    }

    #[test]
    fn matrix_is_omitted_without_staged_requirements() {
        let b = summary_blocks("# t\n\n## 要求インベントリ\n\n- R1: x — Obsolete: 済\n").unwrap();
        assert!(!b.contains("plan-matrix"), "{b}");
    }

    #[test]
    fn cards_show_axis_pair_and_irreversible() {
        let b = summary_blocks(PLAN).unwrap();
        assert!(b.contains("<span class=\"judge-card-id\">D1</span><span class=\"judge-badge\">軸: 表現不可能</span></header>"), "{b}");
        assert!(b.contains("<dl class=\"plan-card-vs\">\n<div><dt>本命</dt><dd>なし — 延長</dd></div>\n<div><dt>対抗馬</dt><dd>Lua フィルタ</dd></div>\n</dl>"), "{b}");
        assert!(b.contains("先行例あり(差分: 一致)"), "{b}");
        assert!(
            b.contains("<span class=\"judge-badge judge-badge-warn\">戻せない: 人手</span>"),
            "{b}"
        );
        assert!(b.contains("先行例なし</p>"), "{b}");
        // 本命・対抗馬のないカードに、空の対を出さない。
        let d2 = &b[b.find("<span class=\"judge-card-id\">D2</span>").unwrap()..];
        assert!(!d2.contains("plan-card-vs"), "{d2}");
    }

    #[test]
    fn user_text_is_escaped_and_no_heading_or_blank_inside_html() {
        let b = summary_blocks(PLAN).unwrap();
        // プラン由来の `<script>` は、そのまま出ない。
        assert!(!b.contains("<script>"), "{b}");
        assert!(b.contains("待受けは自前 &lt;script&gt;"), "{b}");
        // 生成する HTML に見出しを使わない(ページ内の JS が `h2` の数を原文と突き合わせる)。
        for tag in ["<h1", "<h2", "<h3", "<h4", "<h5", "<h6"] {
            assert!(!b.contains(tag), "{tag}");
        }
        // 空行で終わる HTML ブロックは、ブロックの間(と、本人の番の Markdown の前後)にしかない。
        for block in b.split("\n\n") {
            let first = block.lines().next().unwrap_or("");
            assert!(
                first.starts_with('<')
                    || first.starts_with("**")
                    || first.starts_with("- ")
                    || first.starts_with("なし"),
                "HTML ブロックが空行で割れた: {block}"
            );
        }
    }

    #[test]
    fn each_card_has_an_undecided_review_fieldset() {
        let b = summary_blocks(PLAN).unwrap();
        for id in ["D1", "D2"] {
            assert!(
                b.contains(&format!(
                    "<fieldset class=\"plan-card-review\" data-dn=\"{id}\">"
                )),
                "{id}"
            );
            for v in ["OK", "NG", "保留"] {
                assert!(
                    b.contains(&format!(
                        "<input type=\"radio\" name=\"review-{id}\" value=\"{v}\">"
                    )),
                    "{id} {v}"
                );
            }
        }
        // 初めは、どれも選ばない(未決を OK にしない)。
        assert!(!b.contains("checked"), "{b}");
        assert!(b.contains("aria-label=\"D1 のメモ\""), "{b}");
    }

    const SAMPLE_PLAN: &str = "# 題\n\n## 見本\n\n### S1: 状態の表示位置\n\n#### S1-A: ヘッダに常時表示\n\n```html mock\n<p>a</p>\n```\n\n#### S1-B: 項目の横に <b>出す</b>\n\n### S2: 配色\n\n```html mock plain\n<p>b</p>\n```\n";

    #[test]
    fn each_sample_has_an_undecided_review_fieldset() {
        let b = summary_blocks(SAMPLE_PLAN).unwrap();
        for id in ["S1", "S2"] {
            assert!(
                b.contains(&format!(
                    "<fieldset class=\"plan-sample-review\" data-sample=\"{id}\">"
                )),
                "{id}"
            );
            for v in ["OK", "NG", "保留"] {
                assert!(
                    b.contains(&format!(
                        "<input type=\"radio\" name=\"sample-verdict-{id}\" data-role=\"verdict\" value=\"{v}\">"
                    )),
                    "{id} {v}"
                );
            }
            assert!(b.contains(&format!("aria-label=\"{id} のメモ\"")), "{id}");
        }
        // 候補のある見本は、候補と「どれも採らない」を選べる。候補のない見本は、選ぶ欄を持たない。
        for v in ["S1-A", "S1-B", "none"] {
            assert!(
                b.contains(&format!(
                    "<input type=\"radio\" name=\"sample-pick-S1\" data-role=\"pick\" value=\"{v}\">"
                )),
                "{v}"
            );
        }
        assert!(!b.contains("sample-pick-S2"), "{b}");
        // 初めは、どれも選ばない(未決を OK にしない)。
        assert!(!b.contains("checked"), "{b}");
        // 要約の枠に、見本の件数が出る。見出しの文のタグは、逃がす。
        assert!(b.contains("<dt>見本</dt><dd>2 件</dd>"), "{b}");
        assert!(b.contains("項目の横に &lt;b&gt;出す&lt;/b&gt;"), "{b}");
        assert!(!b.contains("<b>出す"), "{b}");
        // 生成する HTML に見出しを使わない。空行で割れるのは、ブロックの間だけ。
        for tag in ["<h1", "<h2", "<h3", "<h4", "<h5", "<h6"] {
            assert!(!b.contains(tag), "{tag}");
        }
        for block in b.split("\n\n") {
            let first = block.lines().next().unwrap_or("");
            assert!(
                first.starts_with('<') || first.starts_with("**") || first.starts_with("なし"),
                "HTML ブロックが空行で割れた: {block}"
            );
        }
    }

    #[test]
    fn a_plan_without_samples_has_no_sample_cards() {
        let b = summary_blocks(PLAN).unwrap();
        assert!(!b.contains("plan-sample"), "{b}");
        assert!(!b.contains("<dt>見本</dt>"), "{b}");
        // 見本だけのプランでも、要約は出る(読み取れる骨格がある)。
        assert!(summary_blocks("# t\n\n## 見本\n\n### S1: x\n").is_some());
    }

    #[test]
    fn review_panel_is_one_html_block_without_blank_lines_or_headings() {
        let p = review_panel();
        assert!(p.starts_with("<details class=\"plan-review\">"));
        assert!(p.ends_with("</details>"));
        assert!(!p.contains("\n\n"), "{p:?}");
        for tag in ["<h1", "<h2", "<h3", "<h4", "<h5", "<h6"] {
            assert!(!p.contains(tag), "{tag}");
        }
        assert!(p.contains("data-act=\"build-feedback\""));
        assert!(p.contains("data-act=\"clear-review\""));
    }

    #[test]
    fn long_text_is_ellipsized() {
        let long = "あ".repeat(200);
        let p = format!("# t\n\n## 先行例との対比\n\n- D1: {long}\n  軸: 還元\n");
        let b = summary_blocks(&p).unwrap();
        assert!(
            b.contains(&format!("{}…", "あ".repeat(CARD_SUMMARY_CHARS))),
            "{b}"
        );
        assert!(!b.contains(&long), "全文は本文にあるので、カードでは切る");
    }
}
