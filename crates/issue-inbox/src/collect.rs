//! `/my-cleanup` の収集・差分の確認と、裁定ページの入力の生成(#1421)。
//!
//! 毎回その場で `jq` を組み直していた次の作業を、決まった入口にする。
//!
//! - **収集**(`--collect <dir>`): open な Issue(`blocked-by-upstream` を除く)と、wrap-up inbox の open な
//!   気づきを、`<dir>/population.json` と `<dir>/findings.json` に保存する。
//! - **差分**(`--collect-diff <dir>`): 同じ取得をやり直し、保存した結果との差分(番号・更新日時・件数・
//!   気づきの題と再発の回数)だけを出す。`ExitPlanMode` の前に、母集団が動いていないことを確かめる。
//! - **裁定ページの入力**(`--adjudication-items <dir>`): 保存した 2 つの JSON から、
//!   `inbox-adjudication` の `reference/verdict-page/` の `items.json` を作る。推奨・根拠は、判断なので、
//!   `--rec <file>`(項目の id から `{rec_option, rec, why, when}` への写し)で渡す。
//!
//! この module は純粋関数だけを持つ(取得と書き込みは `lib.rs` が行う)。

use serde_json::{json, Value};

/// 裁定ページの入力の版(`items.schema.json` の `format_version` の `const`)。テストが、読み戻して一致を見る。
pub const FORMAT_VERSION: u64 = 10;

/// 収集から除外するラベル(外部の事情で止まっている Issue。`/my-cleanup` §1)。
pub const EXCLUDED_LABEL: &str = "blocked-by-upstream";

/// 母集団の Issue 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pop {
    pub number: u64,
    pub title: String,
    pub updated_at: String,
}

/// `gh issue list --json number,title,labels,updatedAt` の応答を、除外ラベルを除いて、番号順の母集団にする。
pub fn parse_population(json_text: &str) -> Result<Vec<Pop>, String> {
    let v: Value =
        serde_json::from_str(json_text).map_err(|e| format!("Issue の一覧を読めない: {e}"))?;
    let arr = v.as_array().ok_or("Issue の一覧が配列でない")?;
    let mut out: Vec<Pop> = arr
        .iter()
        .filter(|i| {
            !i["labels"]
                .as_array()
                .is_some_and(|ls| ls.iter().any(|l| l["name"] == EXCLUDED_LABEL))
        })
        .filter_map(|i| {
            Some(Pop {
                number: i["number"].as_u64()?,
                title: i["title"].as_str()?.to_string(),
                updated_at: i["updatedAt"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect();
    out.sort_by_key(|p| p.number);
    Ok(out)
}

/// 保存した母集団を JSON にする。
pub fn population_json(pop: &[Pop]) -> Value {
    Value::Array(
        pop.iter()
            .map(|p| json!({"number": p.number, "title": p.title, "updatedAt": p.updated_at}))
            .collect(),
    )
}

/// 保存した母集団を読み戻す。
pub fn read_population(v: &Value) -> Result<Vec<Pop>, String> {
    let arr = v.as_array().ok_or("population.json が配列でない")?;
    arr.iter()
        .map(|i| {
            Ok(Pop {
                number: i["number"].as_u64().ok_or("number がない")?,
                title: i["title"].as_str().ok_or("title がない")?.to_string(),
                updated_at: i["updatedAt"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// 2 つの母集団の差分(出力の行)。増えた `+`、消えた `-`、更新日時が変わった `~`。同じなら空。
pub fn diff_population(old: &[Pop], new: &[Pop]) -> Vec<String> {
    let mut out = Vec::new();
    for n in new {
        match old.iter().find(|o| o.number == n.number) {
            None => out.push(format!("+ #{} {}", n.number, n.title)),
            Some(o) if o.updated_at != n.updated_at => out.push(format!(
                "~ #{} {} ({} -> {})",
                n.number, n.title, o.updated_at, n.updated_at
            )),
            Some(_) => {}
        }
    }
    for o in old {
        if !new.iter().any(|n| n.number == o.number) {
            out.push(format!("- #{} {}", o.number, o.title));
        }
    }
    out
}

/// open な PR 1 件(番号・題・head ブランチ・更新日時・変えるファイル)。計画の根拠にした文書を、別のセッションが
/// 書き換える PR が、Issue の更新日時にも default branch の先頭にも現れない(まだ入っていない)ことへの備え(#1561)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub head: String,
    pub updated_at: String,
    pub files: Vec<String>,
}

/// `gh pr list --json number,title,headRefName,updatedAt,files` の応答を、番号順の一覧にする。
pub fn parse_prs(json_text: &str) -> Result<Vec<Pr>, String> {
    let v: Value =
        serde_json::from_str(json_text).map_err(|e| format!("PR の一覧を読めない: {e}"))?;
    let arr = v.as_array().ok_or("PR の一覧が配列でない")?;
    let mut out: Vec<Pr> = arr
        .iter()
        .filter_map(|p| {
            Some(Pr {
                number: p["number"].as_u64()?,
                title: p["title"].as_str()?.to_string(),
                head: p["headRefName"].as_str().unwrap_or("").to_string(),
                updated_at: p["updatedAt"].as_str().unwrap_or("").to_string(),
                files: p["files"]
                    .as_array()
                    .map(|fs| {
                        fs.iter()
                            .filter_map(|f| f["path"].as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by_key(|p| p.number);
    Ok(out)
}

/// 保存する形(`prs.json`)。
pub fn prs_json(prs: &[Pr]) -> Value {
    Value::Array(
        prs.iter()
            .map(|p| {
                json!({
                    "number": p.number, "title": p.title, "headRefName": p.head,
                    "updatedAt": p.updated_at,
                    "files": p.files.iter().map(|f| json!({"path": f})).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

/// 保存した `prs.json` を読み戻す(形は `gh pr list` の応答と同じ)。
pub fn read_prs(v: &Value) -> Result<Vec<Pr>, String> {
    parse_prs(&v.to_string())
}

/// open な PR の差分(出力の行)。増えた `+`、消えた `-`(マージか close)、更新日時か変えるファイルが変わった `~`。
pub fn diff_prs(old: &[Pr], new: &[Pr]) -> Vec<String> {
    let mut out = Vec::new();
    for n in new {
        match old.iter().find(|o| o.number == n.number) {
            None => out.push(format!("+ PR #{} {}(head: {})", n.number, n.title, n.head)),
            Some(o) if o.updated_at != n.updated_at || o.files != n.files => out.push(format!(
                "~ PR #{} {}({} -> {})",
                n.number, n.title, o.updated_at, n.updated_at
            )),
            Some(_) => {}
        }
    }
    for o in old {
        if !new.iter().any(|n| n.number == o.number) {
            out.push(format!("- PR #{} {}", o.number, o.title));
        }
    }
    out
}

/// `touches`(計画が触るパス。ファイルか、`/` で終わるディレクトリ)と重なるファイルを変える PR を、
/// 重なったファイルつきの行にする。ディレクトリは、その下のすべてに当たる。
pub fn overlapping(prs: &[Pr], touches: &[String]) -> Vec<String> {
    let hit = |file: &str, t: &str| -> bool {
        let t = t.trim();
        if t.is_empty() {
            return false;
        }
        file == t
            || (t.ends_with('/') && file.starts_with(t))
            || file.starts_with(&format!("{}/", t.trim_end_matches('/')))
    };
    prs.iter()
        .filter_map(|p| {
            let files: Vec<&str> = p
                .files
                .iter()
                .filter(|f| touches.iter().any(|t| hit(f, t)))
                .map(String::as_str)
                .collect();
            (!files.is_empty()).then(|| {
                let shown: Vec<&str> = files.iter().take(5).copied().collect();
                let more = if files.len() > shown.len() {
                    format!(" ほか {} 件", files.len() - shown.len())
                } else {
                    String::new()
                };
                format!(
                    "! PR #{} {}(head: {})が、計画の触るファイルを変える: {}{more}",
                    p.number,
                    p.title,
                    p.head,
                    shown.join(", ")
                )
            })
        })
        .collect()
}

/// 気づき 1 件(題・リポジトリ・再発の回数)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub title: String,
    pub repo: String,
    pub count: u64,
    pub note: String,
    pub rows: Vec<String>,
}

/// `--list-open --json` の配列を気づきにする。
pub fn read_findings(v: &Value) -> Result<Vec<Finding>, String> {
    let arr = v.as_array().ok_or("findings.json が配列でない")?;
    arr.iter()
        .map(|f| {
            Ok(Finding {
                title: f["title"].as_str().ok_or("title がない")?.to_string(),
                repo: f["repo"].as_str().unwrap_or("").to_string(),
                count: f["count"].as_u64().unwrap_or(0),
                note: f["note"].as_str().unwrap_or("").to_string(),
                rows: f["rows"]
                    .as_array()
                    .map(|r| {
                        r.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// 気づきの差分(題で対応づける。再発の回数の変化も出す)。
pub fn diff_findings(old: &[Finding], new: &[Finding]) -> Vec<String> {
    let mut out = Vec::new();
    for n in new {
        match old.iter().find(|o| o.title == n.title && o.repo == n.repo) {
            None => out.push(format!("+ 気づき {} (再発 {} 回)", n.title, n.count)),
            Some(o) if o.count != n.count => out.push(format!(
                "~ 気づき {} (再発 {} -> {} 回)",
                n.title, o.count, n.count
            )),
            Some(_) => {}
        }
    }
    for o in old {
        if !new.iter().any(|n| n.title == o.title && n.repo == o.repo) {
            out.push(format!("- 気づき {}", o.title));
        }
    }
    out
}

/// 裁定ページの項目の鍵に使う、気づきの短い名前(題とリポジトリから決まる)。
fn finding_slug(f: &Finding) -> String {
    vault_note::short_hash(&format!("{}\0{}", f.repo, f.title))
}

/// 在庫の分類(`--classify`)の処分の語彙(閉じている)と、裁定ページの `task` の選択肢(`options.json`)への写し。
///
/// | 処分 | `automatable` | `rec_option` | 意味 |
/// |---|---|---|---|
/// | `implement` | `true` | `do-agent` | おまかせ(エージェントが進め、本人の操作が必要な段で止める) |
/// | `implement` | `false` | `do-me` | 自分でやる(本人の作業) |
/// | `drop` | (不要) | `drop` | やらない |
/// | `later` | (不要) | `later` | あとで(何も記録しない) |
/// | `other` | (不要) | `other` | 記入欄で指示する(どれにも当てはまらない) |
///
/// `implement` は、自動化の可否(`automatable`)が写しの分かれ目なので必須にする。語彙の外の処分は、黙って
/// `other` に落とさず、誤りとして返す(手で書いた分類の書き違いが、推奨の誤りとして黙って残らない)。
const DISPOSITIONS: [&str; 4] = ["implement", "drop", "later", "other"];

/// 在庫の分類を、`--rec` と同じ形(項目の id → `{rec_option, rec, why, when}`)にする。
///
/// 入力は、項目の id(Issue は `i<番号>`、気づきは `f<短い名前>`)から
/// `{disposition, automatable?, bundle?, why?, when?}` への写し。`bundle` は、まとめて 1 段に積む束の名前で、
/// `rec` の文に添える(裁定ページで、同じ束の項目が同じ推奨で並ぶのが読める)。
pub fn recs_from_classification(cls: &Value) -> Result<Value, String> {
    let map = cls
        .as_object()
        .ok_or("分類が、項目の id から分類への写し(オブジェクト)でない")?;
    let mut out = serde_json::Map::new();
    for (id, c) in map {
        let obj = c
            .as_object()
            .ok_or(format!("{id}: 分類がオブジェクトでない"))?;
        let disposition = obj
            .get("disposition")
            .and_then(Value::as_str)
            .ok_or(format!("{id}: disposition がない"))?;
        if !DISPOSITIONS.contains(&disposition) {
            return Err(format!(
                "{id}: disposition `{disposition}` は語彙の外({})",
                DISPOSITIONS.join("・")
            ));
        }
        let (rec_option, mut rec) = match disposition {
            "implement" => match obj.get("automatable").and_then(Value::as_bool) {
                Some(true) => ("do-agent", "おまかせで進める".to_string()),
                Some(false) => ("do-me", "自分でやる".to_string()),
                None => {
                    return Err(format!(
                        "{id}: implement には automatable(true か false)が必要"
                    ))
                }
            },
            "drop" => ("drop", "やらない".to_string()),
            "later" => ("later", "あとで".to_string()),
            _ => ("other", "その他(記入欄で指示する)".to_string()),
        };
        if let Some(bundle) = obj
            .get("bundle")
            .and_then(Value::as_str)
            .filter(|b| !b.is_empty())
        {
            rec.push_str(&format!("(束: {bundle})"));
        }
        let mut r = json!({"rec_option": rec_option, "rec": rec});
        // 空の欄は書かない(`items_json` が、根拠は項目の既定の文に、時期は「未定」にする)。
        for k in ["why", "when"] {
            if let Some(v) = obj.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                r[k] = json!(v);
            }
        }
        out.insert(id.clone(), r);
    }
    Ok(Value::Object(out))
}

/// 2 つの推奨の写しを重ねる。同じ id は `over`(手で直した `--rec`)が `base`(分類から作った推奨)に勝つ。
pub fn overlay_recs(base: Value, over: &Value) -> Value {
    let mut merged = base.as_object().cloned().unwrap_or_default();
    if let Some(o) = over.as_object() {
        for (id, r) in o {
            merged.insert(id.clone(), r.clone());
        }
    }
    Value::Object(merged)
}

/// `items.json`(裁定ページの入力)。母集団の Issue と気づきを、種類 `task` の項目にする。
/// `recs` は、項目の id(Issue は `i<番号>`、気づきは `f<短い名前>`)から
/// `{rec_option, rec, why, when}` への写し(推奨と根拠は判断なので、呼び出し側が渡す)。
/// 渡さない項目は、推奨の印が付かず、`rec` は「未起草」になる。
pub fn items_json(
    run_label: &str,
    pop: &[Pop],
    findings: &[Finding],
    recs: Option<&Value>,
) -> Value {
    let rec_of = |id: &str| recs.and_then(|r| r.get(id));
    let mut items: Vec<Value> = Vec::new();
    for f in findings {
        let slug = finding_slug(f);
        let id = format!("f{slug}");
        let r = rec_of(&id);
        items.push(item(
            &id,
            &format!("none:finding-{slug}/inbox"),
            &f.title,
            &format!("気づき(再発 {} 回)", f.count),
            r,
            &f.rows.join("\n"),
        ));
    }
    for p in pop {
        let id = format!("i{}", p.number);
        let r = rec_of(&id);
        items.push(item(
            &id,
            &format!("none:issue-{}/gh", p.number),
            &format!("#{} {}", p.number, p.title),
            "Issue",
            r,
            &format!("更新: {}", p.updated_at),
        ));
    }
    json!({"format_version": FORMAT_VERSION, "run_label": run_label, "items": items})
}

fn item(
    id: &str,
    key: &str,
    title: &str,
    from: &str,
    r: Option<&Value>,
    default_why: &str,
) -> Value {
    let text = |k: &str| r.and_then(|r| r[k].as_str());
    let mut v = json!({
        "id": id,
        "key": key,
        "kind": "task",
        "when": text("when").unwrap_or("未定"),
        "title": title,
        "from": from,
        "rec": text("rec").unwrap_or("未起草"),
        "why": text("why").filter(|w| !w.is_empty()).unwrap_or(default_why),
    });
    if let Some(opt) = text("rec_option") {
        v["rec_option"] = json!(opt);
    }
    v
}

/// 要求インベントリの行(`## 要求インベントリ` の `- Rn: …`)を、処分の対応表から作る。
///
/// `map` は、項目 → 処分の文(`段3 で実装`・`Obsolete: 済み(根拠)` など)。項目は、気づきを `F<番号>`
/// (`findings.json` の並びの 1 始まり)、Issue を `#<番号>` で指す。同じ処分の文の項目は 1 行にまとめ、行は母集団の
/// 並び(気づき、Issue の順)での初出の順。`title_chars` は、行に載せる題の先頭の文字数(逐語の先頭で切る)。
///
/// 母集団の全件が、対応表にちょうど 1 回ずつあることを検査する(手で組むと、抜けと二重が出る)。母集団にない項目、
/// 空の処分、母集団にあるのに対応表にない項目は、すべて理由を並べて返す。
pub fn inventory(
    findings: &[Finding],
    pop: &[Pop],
    map: &serde_json::Map<String, Value>,
    title_chars: usize,
) -> Result<Vec<String>, Vec<String>> {
    let clip = |t: &str| -> String {
        let n = t.chars().count();
        if n <= title_chars {
            t.to_string()
        } else {
            format!("{}…", t.chars().take(title_chars).collect::<String>())
        }
    };
    // (項目の鍵, 行に載せる文字列)を母集団の並びで。
    let mut items: Vec<(String, String)> = findings
        .iter()
        .enumerate()
        .map(|(i, f)| (format!("F{}", i + 1), clip(&f.title)))
        .collect();
    items.extend(
        pop.iter()
            .map(|p| (format!("#{}", p.number), clip(&p.title))),
    );

    let mut problems = Vec::new();
    for k in map.keys() {
        if !items.iter().any(|(key, _)| key == k) {
            problems.push(format!("母集団にない項目: {k}"));
        }
    }
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (key, title) in &items {
        match map.get(key).and_then(Value::as_str).map(str::trim) {
            Some(d) if !d.is_empty() => {
                let entry = format!("{key} {title}");
                match groups.iter_mut().find(|(g, _)| g == d) {
                    Some((_, v)) => v.push(entry),
                    None => groups.push((d.to_string(), vec![entry])),
                }
            }
            Some(_) => problems.push(format!("処分が空: {key}")),
            None => problems.push(format!("処分がない項目: {key}")),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(groups
        .iter()
        .enumerate()
        .map(|(i, (d, entries))| format!("- R{}: {} — {d}", i + 1, entries.join(" / ")))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
      {"number": 12, "title": "b", "labels": [], "updatedAt": "2026-11-01T00:00:00Z"},
      {"number": 5, "title": "a", "labels": [{"name": "ball:me"}], "updatedAt": "2026-11-02T00:00:00Z"},
      {"number": 9, "title": "held", "labels": [{"name": "blocked-by-upstream"}], "updatedAt": "x"}
    ]"#;

    #[test]
    fn population_excludes_the_upstream_label_and_sorts_by_number() {
        let p = parse_population(LIST).unwrap();
        let n: Vec<u64> = p.iter().map(|x| x.number).collect();
        assert_eq!(n, [5, 12]);
    }

    #[test]
    fn population_diff_reports_added_removed_and_changed() {
        let old = parse_population(LIST).unwrap();
        let mut new = old.clone();
        new[0].updated_at = "2026-11-09T00:00:00Z".into();
        new.remove(1);
        new.push(Pop {
            number: 20,
            title: "c".into(),
            updated_at: "u".into(),
        });
        let d = diff_population(&old, &new);
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(d.iter().any(|l| l.starts_with("~ #5 ")));
        assert!(d.iter().any(|l| l.starts_with("- #12 ")));
        assert!(d.iter().any(|l| l.starts_with("+ #20 ")));
        assert!(diff_population(&old, &old).is_empty());
    }

    #[test]
    fn population_survives_a_save_and_reload() {
        let p = parse_population(LIST).unwrap();
        assert_eq!(read_population(&population_json(&p)).unwrap(), p);
    }

    fn findings() -> Vec<Finding> {
        read_findings(&json!([
            {"title": "t1", "repo": "o/r", "count": 2, "note": "inbox/t1.md", "rows": ["- 2026-11-09 a", "- 2026-11-10 b"]},
            {"title": "t2", "repo": "o/r", "count": 1, "note": "inbox/t2.md", "rows": ["- 2026-11-09 c"]}
        ]))
        .unwrap()
    }

    #[test]
    fn findings_diff_reports_new_gone_and_recurrence() {
        let old = findings();
        let mut new = old.clone();
        new[0].count = 3;
        new.remove(1);
        new.push(Finding {
            title: "t3".into(),
            repo: "o/r".into(),
            count: 1,
            note: String::new(),
            rows: vec![],
        });
        let d = diff_findings(&old, &new);
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(d.iter().any(|l| l.contains("t1") && l.contains("2 -> 3")));
        assert!(d.iter().any(|l| l.starts_with("- 気づき t2")));
        assert!(d.iter().any(|l| l.starts_with("+ 気づき t3")));
    }

    #[test]
    fn items_json_makes_one_valid_looking_item_per_finding_and_issue() {
        let pop = parse_population(LIST).unwrap();
        let f = findings();
        let v = items_json("my-cleanup 2026-11-10", &pop, &f, None);
        assert_eq!(v["format_version"], FORMAT_VERSION);
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        let mut ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4, "id が重複している");
        for i in items {
            let key = i["key"].as_str().unwrap();
            // items.schema.json の鍵の形: <媒体>:<スレッド>/<受信>
            assert!(
                key.starts_with("none:") && key.matches('/').count() == 1,
                "{key}"
            );
            assert!(
                key[5..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_=-/".contains(&b)),
                "{key}"
            );
            assert_eq!(i["kind"], "task");
            assert_eq!(i["rec"], "未起草");
            assert!(i.get("rec_option").is_none());
        }
    }

    #[test]
    fn recs_fill_the_judgement_and_the_recommendation_mark() {
        let pop = parse_population(LIST).unwrap();
        let recs = json!({"i5": {"rec_option": "do-agent", "rec": "着手する", "why": "理由", "when": "今回"}});
        let v = items_json("x", &pop, &[], Some(&recs));
        let i5 = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == "i5")
            .unwrap();
        assert_eq!(i5["rec_option"], "do-agent");
        assert_eq!(i5["rec"], "着手する");
        assert_eq!(i5["why"], "理由");
        assert_eq!(i5["when"], "今回");
    }

    #[test]
    fn classification_maps_each_disposition_to_a_task_option() {
        let cls = json!({
            "i5": {"disposition": "implement", "automatable": true, "bundle": "束A", "why": "局所", "when": "今回"},
            "i6": {"disposition": "implement", "automatable": false},
            "i7": {"disposition": "drop", "why": "もう起きない"},
            "i8": {"disposition": "later"},
            "f1": {"disposition": "other", "when": ""},
        });
        let r = recs_from_classification(&cls).unwrap();
        assert_eq!(r["i5"]["rec_option"], "do-agent");
        assert_eq!(r["i5"]["rec"], "おまかせで進める(束: 束A)");
        assert_eq!(r["i5"]["why"], "局所");
        assert_eq!(r["i5"]["when"], "今回");
        assert_eq!(r["i6"]["rec_option"], "do-me");
        assert_eq!(r["i6"]["rec"], "自分でやる");
        assert_eq!(r["i7"]["rec_option"], "drop");
        assert_eq!(r["i8"]["rec_option"], "later");
        assert_eq!(r["f1"]["rec_option"], "other");
        // 空の欄は書かない(`items_json` の既定に任せる)。
        assert!(r["i6"].get("why").is_none() && r["f1"].get("when").is_none());
    }

    /// 写し先の `rec_option` が、すべて `options.json` の `task` の選択肢に実在する(選択肢の id を変えたのに、
    /// ここを直し忘れて、ページが未知の id を推奨に指さない)。
    #[test]
    fn every_mapped_rec_option_exists_in_the_task_options() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../config/agents/skills/inbox-adjudication/reference/verdict-page/options.json",
        );
        let options: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let ids: Vec<&str> = options["kinds"]["task"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|o| o["id"].as_str())
            .collect();
        let cls = json!({
            "a": {"disposition": "implement", "automatable": true},
            "b": {"disposition": "implement", "automatable": false},
            "c": {"disposition": "drop"},
            "d": {"disposition": "later"},
            "e": {"disposition": "other"},
        });
        let r = recs_from_classification(&cls).unwrap();
        for (id, rec) in r.as_object().unwrap() {
            let opt = rec["rec_option"].as_str().unwrap();
            assert!(
                ids.contains(&opt),
                "{id}: {opt} が task の選択肢にない: {ids:?}"
            );
        }
    }

    #[test]
    fn classification_rejects_a_word_outside_the_vocabulary_instead_of_guessing() {
        let e = |v: Value| recs_from_classification(&v).unwrap_err();
        assert!(e(json!({"i5": {"disposition": "do-it"}})).contains("語彙の外"));
        assert!(e(json!({"i5": {"disposition": "implement"}})).contains("automatable"));
        assert!(e(json!({"i5": {"automatable": true}})).contains("disposition がない"));
        assert!(e(json!({"i5": "implement"})).contains("オブジェクトでない"));
        assert!(e(json!(["i5"])).contains("オブジェクト"));
    }

    #[test]
    fn a_hand_written_rec_wins_over_the_classification_for_the_same_id() {
        let base = json!({"i5": {"rec_option": "do-agent", "rec": "a"}, "i6": {"rec_option": "drop", "rec": "d"}});
        let over = json!({"i5": {"rec_option": "do-me", "rec": "手で直した"}});
        let m = overlay_recs(base, &over);
        assert_eq!(m["i5"]["rec_option"], "do-me");
        assert_eq!(m["i6"]["rec_option"], "drop");
    }

    /// 入力の版が、`items.schema.json` の `const` と一致する(ページ形式を上げたのに、ここを直し忘れない)。
    #[test]
    fn format_version_matches_the_items_schema() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../config/agents/skills/inbox-adjudication/reference/verdict-page/items.schema.json",
        );
        let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            schema["properties"]["format_version"]["const"],
            FORMAT_VERSION
        );
    }

    fn pr(n: u64, updated: &str, files: &[&str]) -> Pr {
        Pr {
            number: n,
            title: format!("pr{n}"),
            head: format!("b{n}"),
            updated_at: updated.into(),
            files: files.iter().map(|f| f.to_string()).collect(),
        }
    }

    #[test]
    fn parse_prs_reads_files_and_sorts_by_number_and_round_trips() {
        let text = r#"[
          {"number": 9, "title": "nine", "headRefName": "b9", "updatedAt": "t", "files": [{"path": "a.md"}, {"path": "d/b.rs"}]},
          {"number": 2, "title": "two", "headRefName": "b2", "updatedAt": "t", "files": []},
          {"title": "no number"}
        ]"#;
        let prs = parse_prs(text).unwrap();
        assert_eq!(prs.iter().map(|p| p.number).collect::<Vec<_>>(), vec![2, 9]);
        assert_eq!(prs[1].files, vec!["a.md", "d/b.rs"]);
        assert_eq!(read_prs(&prs_json(&prs)).unwrap(), prs);
        assert!(parse_prs("not json").is_err());
    }

    #[test]
    fn diff_prs_reports_new_gone_and_moved() {
        let old = vec![
            pr(1, "t1", &["a"]),
            pr(2, "t1", &["a"]),
            pr(3, "t1", &["a"]),
        ];
        let new = vec![
            pr(1, "t1", &["a"]),
            pr(2, "t2", &["a"]),
            pr(4, "t1", &["b"]),
        ];
        let d = diff_prs(&old, &new);
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(d.iter().any(|l| l.starts_with("~ PR #2 ")));
        assert!(d.iter().any(|l| l.starts_with("+ PR #4 ")));
        assert!(d.iter().any(|l| l.starts_with("- PR #3 ")));
        // 更新日時が同じでも、変えるファイルが変われば `~`。
        let moved = diff_prs(&[pr(1, "t", &["a"])], &[pr(1, "t", &["a", "b"])]);
        assert_eq!(moved.len(), 1);
        assert!(diff_prs(&old, &old).is_empty());
    }

    #[test]
    fn overlapping_matches_files_and_directories_but_not_prefix_lookalikes() {
        let prs = vec![
            pr(
                1,
                "t",
                &["docs/agents/ja-polish.md", "crates/ja-polish/src/gate.rs"],
            ),
            pr(
                2,
                "t",
                &["docs/agents/ja-polish.mdx", "crates/ja-polish-x/a.rs"],
            ),
            pr(3, "t", &["README.md"]),
        ];
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // ファイル 1 つ・ディレクトリ(末尾の `/` の有無を問わない)。
        assert_eq!(
            overlapping(&prs, &t(&["docs/agents/ja-polish.md"])).len(),
            1
        );
        assert_eq!(overlapping(&prs, &t(&["crates/ja-polish/"])).len(), 1);
        assert_eq!(overlapping(&prs, &t(&["crates/ja-polish"])).len(), 1);
        // 前方一致だけの別物(`.mdx`・`ja-polish-x`)には当たらない。空の語も当たらない。
        let hits = overlapping(&prs, &t(&["docs/agents/ja-polish.md", "crates/ja-polish"]));
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0].contains("PR #1 ") && hits[0].contains("gate.rs"),
            "{hits:?}"
        );
        assert!(overlapping(&prs, &t(&[""])).is_empty());
        assert!(overlapping(&prs, &[]).is_empty());
    }

    #[test]
    fn inventory_groups_by_disposition_and_checks_every_item_exactly_once() {
        let f = |t: &str| Finding {
            title: t.to_string(),
            repo: "o/r".to_string(),
            count: 1,
            note: String::new(),
            rows: Vec::new(),
        };
        let findings = vec![f("一つ目の気づきの題です"), f("二つ目")];
        let pop = vec![Pop {
            number: 12,
            title: "Issue の題".to_string(),
            updated_at: String::new(),
        }];
        let map = |pairs: &[(&str, &str)]| -> serde_json::Map<String, Value> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect()
        };
        let ok = map(&[
            ("F1", "段1 で実装"),
            ("F2", "Obsolete: 済み"),
            ("#12", "段1 で実装"),
        ]);
        let lines = inventory(&findings, &pop, &ok, 5).unwrap();
        assert_eq!(
            lines,
            vec![
                "- R1: F1 一つ目の気… / #12 Issue… — 段1 で実装",
                "- R2: F2 二つ目 — Obsolete: 済み",
            ]
        );
        // 抜け・母集団にない項目・空の処分は、すべて並べて返す。
        let bad = map(&[("F1", "段1 で実装"), ("F9", "段1 で実装"), ("#12", " ")]);
        let err = inventory(&findings, &pop, &bad, 5).unwrap_err();
        assert!(err.contains(&"母集団にない項目: F9".to_string()), "{err:?}");
        assert!(err.contains(&"処分がない項目: F2".to_string()), "{err:?}");
        assert!(err.contains(&"処分が空: #12".to_string()), "{err:?}");
    }
}
