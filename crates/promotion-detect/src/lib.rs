//! promotion-detect — Q2(LLM/散文 → 決定論への昇格)の昇格・降格候補を
//! 検出し、wrap-up inbox へ 1 候補 1 行で流す日次バッチ(ADR-543
//! 「既存手段の前倒し接地と、決定論への昇格導線」段4)。
//!
//! 判定ロジックはすべてこのモジュールに閉じる(純粋関数 + `#[test]`)。
//! `main.rs` は `gh`/ファイル探索・`issue-inbox` の起動だけを担う。
//!
//! 兆候は3種類(ADR-543 D4・D6):
//! - 再発: 同じ `Target:` を持つ feedback Issue が [`RECURRENCE_THRESHOLD`]
//!   件以上 → 規範・skill の gate 化を検討。
//! - 逐語反復: 同じ正規化コマンドが [`VERBATIM_MIN_SESSIONS`] セッション
//!   以上で実行され、かつ SKILL.md のコードブロックと一致する → スクリプト化
//!   を検討。
//! - 降格: gate の skip ファイルが [`SKIP_STALE_DAYS`] 日以上有効なまま、
//!   または gate-events.jsonl の skip 回数が [`DEMOTION_SKIP_THRESHOLD`]
//!   件以上 → 見直しを検討。
//!
//! ほかに、Issue の流量(置き場の順から外れた起票と、open の件数)を [`issue_flow`] が数える(ADR-1529)。

pub mod issue_flow;
pub mod ledger_heartbeat;

use std::collections::{HashMap, HashSet};

pub const RECURRENCE_THRESHOLD: usize = 2;
pub const VERBATIM_MIN_SESSIONS: usize = 3;
pub const SKIP_STALE_DAYS: u64 = 30;
pub const DEMOTION_SKIP_THRESHOLD: usize = 3;

// ---------------------------------------------------------------------------
// 再発(feedback Issue の Target: 集計)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackIssue {
    pub number: u64,
    pub target: Option<String>,
}

/// `feedback-target-guard.sh` の `find_target_value` と同じ切り出し規則
/// (最初の `Target: <値>` 行の値だけを取る)。
pub fn parse_target(body: &str) -> Option<String> {
    for line in body.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("Target:") {
            if let Some(value) = rest.split_whitespace().next() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecurrenceCandidate {
    pub target: String,
    pub numbers: Vec<u64>,
}

/// 同じ `Target:` を持つ feedback Issue が `threshold` 件以上のものを返す
/// (`target` の昇順)。
pub fn detect_recurrence(issues: &[FeedbackIssue], threshold: usize) -> Vec<RecurrenceCandidate> {
    let mut by_target: HashMap<&str, Vec<u64>> = HashMap::new();
    for issue in issues {
        if let Some(t) = &issue.target {
            by_target.entry(t.as_str()).or_default().push(issue.number);
        }
    }
    let mut out: Vec<RecurrenceCandidate> = by_target
        .into_iter()
        .filter(|(_, nums)| nums.len() >= threshold)
        .map(|(target, mut numbers)| {
            numbers.sort_unstable();
            RecurrenceCandidate {
                target: target.to_string(),
                numbers,
            }
        })
        .collect();
    out.sort_by(|a, b| a.target.cmp(&b.target));
    out
}

// ---------------------------------------------------------------------------
// 逐語反復(cmd-hashes.jsonl × SKILL.md コードブロック)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct CmdHashRecord {
    pub session_id: String,
    pub hash: String,
}

/// hash → 出現した distinct session_id の集合。`min_sessions` 件以上の
/// hash だけを返す(hash → session 数)。
pub fn detect_verbatim_hashes(
    records: &[CmdHashRecord],
    min_sessions: usize,
) -> HashMap<String, usize> {
    let mut sessions_by_hash: HashMap<&str, HashSet<&str>> = HashMap::new();
    for r in records {
        sessions_by_hash
            .entry(r.hash.as_str())
            .or_default()
            .insert(r.session_id.as_str());
    }
    sessions_by_hash
        .into_iter()
        .filter(|(_, s)| s.len() >= min_sessions)
        .map(|(h, s)| (h.to_string(), s.len()))
        .collect()
}

/// ```` ```bash ```` / ```` ```sh ```` フェンスの中身をそのまま抜き出す
/// (言語タグ無しの ```` ``` ```` は対象外 — 例示以外の一般散文を誤検出
/// しないため)。
pub fn extract_shell_code_blocks(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let is_open = trimmed == "```bash" || trimmed == "```sh";
        if !is_open {
            continue;
        }
        let mut body = String::new();
        for inner in lines.by_ref() {
            if inner.trim_start().starts_with("```") {
                break;
            }
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(inner);
        }
        out.push(body);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerbatimCandidate {
    pub skill: String,
    pub session_count: usize,
}

/// skill 名 → コードブロック本文一覧、を受け取り、逐語反復と判定された
/// ブロックを持つ skill を返す(`skill` の昇順、1 skill につき最大1件)。
/// プレースホルダ(`<...>`)を含むブロックは照合対象外。
pub fn match_skill_blocks(
    skill_blocks: &HashMap<String, Vec<String>>,
    repeated_hashes: &HashMap<String, usize>,
) -> Vec<VerbatimCandidate> {
    let mut out = Vec::new();
    for (skill, blocks) in skill_blocks {
        for block in blocks {
            let normalized = command_inspection::cmd_hash::normalize(block);
            if normalized.is_empty() || command_inspection::cmd_hash::has_placeholder(&normalized) {
                continue;
            }
            let h = command_inspection::cmd_hash::fnv1a_hex(&normalized);
            if let Some(&count) = repeated_hashes.get(&h) {
                out.push(VerbatimCandidate {
                    skill: skill.clone(),
                    session_count: count,
                });
                break;
            }
        }
    }
    out.sort_by(|a, b| a.skill.cmp(&b.skill));
    out
}

// ---------------------------------------------------------------------------
// 降格(skip ファイルの滞留 / gate-events.jsonl の skip 多発)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct StaleSkip {
    pub gate: String,
    pub age_days: u64,
}

/// `entries`: (gate名, skip ファイルの経過秒数)。`threshold_days` 日以上
/// 経過しているものだけを返す(`gate` の昇順)。
pub fn detect_stale_skips(entries: &[(String, u64)], threshold_days: u64) -> Vec<StaleSkip> {
    let mut out: Vec<StaleSkip> = entries
        .iter()
        .filter(|(_, age_secs)| age_secs / 86400 >= threshold_days)
        .map(|(gate, age_secs)| StaleSkip {
            gate: gate.clone(),
            age_days: age_secs / 86400,
        })
        .collect();
    out.sort_by(|a, b| a.gate.cmp(&b.gate));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateEventRecord {
    pub gate: String,
    pub decision: String, // "deny" | "skip"
}

#[derive(Debug, Clone, PartialEq)]
pub struct DemotionCandidate {
    pub gate: String,
    pub deny_count: usize,
    pub skip_count: usize,
}

/// skip 回数が `threshold` 件以上の gate を返す(`gate` の昇順)。
pub fn detect_demotion_candidates(
    events: &[GateEventRecord],
    threshold: usize,
) -> Vec<DemotionCandidate> {
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for e in events {
        let c = counts.entry(e.gate.as_str()).or_default();
        match e.decision.as_str() {
            "deny" => c.0 += 1,
            "skip" => c.1 += 1,
            _ => {}
        }
    }
    let mut out: Vec<DemotionCandidate> = counts
        .into_iter()
        .filter(|(_, (_, skip))| *skip >= threshold)
        .map(|(gate, (deny_count, skip_count))| DemotionCandidate {
            gate: gate.to_string(),
            deny_count,
            skip_count,
        })
        .collect();
    out.sort_by(|a, b| a.gate.cmp(&b.gate));
    out
}

// ---------------------------------------------------------------------------
// wrap-up inbox のパス(issue-inbox `normalize_remote_url` と同じ
// 正規化規則。owner/repo は github.com 固定でよい — このバイナリは
// tarotene/dotfiles 自身の inbox にしか書かないため)。
// ---------------------------------------------------------------------------

/// `owner/repo` → `github-com-owner-repo`(`issue-inbox` の
/// `normalize_remote_url` と同じ規則: 小文字化 → `/`・`.` を `-` に置換)。
pub fn repo_slug(nwo: &str) -> String {
    format!("github.com/{nwo}")
        .to_lowercase()
        .replace(['/', '.'], "-")
}

// ---------------------------------------------------------------------------
// wrap-up inbox 向けの文面組み立て
// ---------------------------------------------------------------------------

/// `issue-inbox --add` に渡す1行JSON。`repo` を必ず付ける: timer から動くときは作業ディレクトリが
/// `$HOME` で、`--add` がリポジトリを取り違える(jsonl のファイル名由来の値になる)。
pub fn inbox_line(title: &str, detail: &str, repo: &str) -> String {
    serde_json::json!({ "title": title, "detail": detail, "repo": repo }).to_string()
}

pub fn recurrence_title(c: &RecurrenceCandidate) -> String {
    format!(
        "同じ Target: {} を持つ feedback Issue が{}件あります(昇格候補、ADR-543)",
        c.target,
        c.numbers.len()
    )
}

pub fn recurrence_detail(c: &RecurrenceCandidate) -> String {
    let nums: Vec<String> = c.numbers.iter().map(|n| format!("#{n}")).collect();
    format!(
        "対象: {}。同じ規範・skill・hook への feedback が繰り返し起票されています。決定論的な gate への昇格を検討してください(ADR-543 段4)。",
        nums.join(", ")
    )
}

pub fn verbatim_title(c: &VerbatimCandidate) -> String {
    format!(
        "skill {} のコードブロックが{}セッションで逐語反復実行されています(昇格候補、ADR-543)",
        c.skill, c.session_count
    )
}

pub fn verbatim_detail(c: &VerbatimCandidate) -> String {
    format!(
        "config/agents/skills/{}/SKILL.md のコードブロックが改変なしに繰り返し実行されています。決定論的なスクリプトへの昇格を検討してください(散文はフォールバック手順として残す、ADR-543 段4)。",
        c.skill
    )
}

pub fn stale_skip_title(c: &StaleSkip) -> String {
    format!(
        "gate {} の skip が {}日前から有効なままです(降格候補、ADR-543)",
        c.gate, c.age_days
    )
}

pub fn stale_skip_detail(c: &StaleSkip) -> String {
    format!(
        "{} の skip ファイルが長期間存在しています。gate が実情に合わなくなっていないか見直してください(ADR-543 段4)。",
        c.gate
    )
}

pub fn demotion_title(c: &DemotionCandidate) -> String {
    format!(
        "gate {} の skip が{}件記録されています(降格候補、ADR-543)",
        c.gate, c.skip_count
    )
}

pub fn demotion_detail(c: &DemotionCandidate) -> String {
    format!(
        "gate-events.jsonl によると gate {} は deny {}件・skip {}件です。skip が多用されていないか見直してください(ADR-543 段4)。",
        c.gate, c.deny_count, c.skip_count
    )
}

// ---------------------------------------------------------------------------
// 語彙の較正(兆候ごとの採用・却下。ADR-1276)
// ---------------------------------------------------------------------------

use issue_inbox::codify::Vocabulary;

/// Inbox のノートのうち、as-code 化の候補(`signal` を持つもの)の、較正に必要な欄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalNote {
    pub signal: String,
    pub status: String,
    pub drop_reason: String,
    pub first_seen: String,
}

/// 別のリポジトリの inbox へ移した気づきの却下の理由(`config/agents/codify-signals/vocabulary.json` の `drop_reasons`)。
/// 較正の数えに入れない。
const MOVED_REASON: &str = "moved";

fn adjudicated(status: &str) -> bool {
    matches!(status, "fixed" | "issued" | "dropped")
}

fn reasons_text(notes: &[&SignalNote]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for n in notes.iter().filter(|n| !n.drop_reason.is_empty()) {
        match counts.iter_mut().find(|(r, _)| *r == n.drop_reason) {
            Some((_, c)) => *c += 1,
            None => counts.push((&n.drop_reason, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if counts.is_empty() {
        return "理由なし".to_string();
    }
    counts
        .iter()
        .map(|(r, c)| format!("{r}×{c}"))
        .collect::<Vec<_>>()
        .join("、")
}

/// 兆候ごとの採用・却下を数え、語彙を直す候補を `(題, 本文)` で返す。しきい値は語彙の `calibration`。
///
/// - 却下が続く兆候: 却下 `min_dropped` 件以上かつ却下率 `drop_ratio` 以上、または `misread-signal` が
///   `misread_min` 件以上 → 兆候の定義(`look_for`・既定の段)を直す候補。
/// - `unclassified` が `unclassified_min` 件以上 → 語彙に追加する候補。
/// - `existing-suffices` の却下が全兆候で `existing_suffices_min` 件以上 → 既存手段の探索が浅い。
///
/// 兆候の `since` より前に初出のノートは数えない(定義を直したら数え直す)。語彙にない兆候は無視する。
/// 本文には件数と理由の id だけを書く(ノートの中身は書かない)。
pub fn calibrate(notes: &[SignalNote], vocab: &Vocabulary) -> Vec<(String, String)> {
    let cal = &vocab.calibration;
    let (num, den) = (cal.drop_ratio.0 as usize, cal.drop_ratio.1 as usize);
    let mut out = Vec::new();
    let mut suffices = 0usize;
    for sig in &vocab.signals {
        // 別のリポジトリの inbox へ移した(`moved`)ものは、この兆候の採用でも却下でもないので、数えない。
        // 数えると、直す場所が別のリポジトリだっただけの気づきが、兆候の却下率を上げる。
        let mine: Vec<&SignalNote> = notes
            .iter()
            .filter(|n| n.signal == sig.id && n.first_seen.as_str() >= sig.since.as_str())
            .filter(|n| !(n.status == "dropped" && n.drop_reason == MOVED_REASON))
            .collect();
        if sig.id == "unclassified" {
            // 採用・却下の較正の対象ではないので、裁定の済んだ(fixed・issued・dropped)ものと、
            // 失効した(lapsed)ものを数えない。数えると、裁定しても同じ通知が毎日出続ける。
            let mine: Vec<&SignalNote> = mine.into_iter().filter(|n| n.status == "open").collect();
            if mine.len() >= cal.unclassified_min as usize {
                out.push((
                    "語彙に追加する兆候の候補: どれにも入らない気づきが溜まっています(ADR-1276)".to_string(),
                    format!(
                        "兆候 `unclassified`(どれにも入らない)の候補が {} 件あります。同じ種類のものがあれば、\
                         `config/agents/codify-signals/vocabulary.json` に兆候として追加する。",
                        mine.len()
                    ),
                ));
            }
            continue;
        }
        let done: Vec<&SignalNote> = mine
            .iter()
            .copied()
            .filter(|n| adjudicated(&n.status))
            .collect();
        let dropped: Vec<&SignalNote> = done
            .iter()
            .copied()
            .filter(|n| n.status == "dropped")
            .collect();
        suffices += dropped
            .iter()
            .filter(|n| n.drop_reason == "existing-suffices")
            .count();
        let misread = dropped
            .iter()
            .filter(|n| n.drop_reason == "misread-signal")
            .count();
        let ratio_ok = !done.is_empty() && dropped.len() * den >= num * done.len();
        if (dropped.len() >= cal.min_dropped as usize && ratio_ok)
            || misread >= cal.misread_min as usize
        {
            out.push((
                format!("兆候 {} の定義を直す候補: 却下が続いています(ADR-1276)", sig.id),
                format!(
                    "兆候 `{}`(既定の段 `{}`)の候補 {} 件のうち、{} 件が却下、{} 件が採用されました(理由: {})。\
                     `config/agents/codify-signals/vocabulary.json` の `look_for` と既定の段を見直す。\
                     直したら `since` を更新すると、数え直します。",
                    sig.id,
                    sig.default_level,
                    done.len(),
                    dropped.len(),
                    done.len() - dropped.len(),
                    reasons_text(&dropped)
                ),
            ));
        }
    }
    if suffices >= cal.existing_suffices_min as usize {
        out.push((
            "既存手段の探索が浅い候補: 「既存で足りた」による却下が続いています(ADR-1276)".to_string(),
            format!(
                "`existing-suffices` による却下が {suffices} 件あります。retro の `searched`(リポジトリ内の探索)が浅い。\
                 手順書の探索の案内を見直す。"
            ),
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Git の外の状態の整合(`worklog mail check`)
// ---------------------------------------------------------------------------

/// `worklog mail check` が標準出力に出す食い違いの 1 行(`食い違い\t<key>\t<message>`)。
/// key は媒体・スレッド・受信の識別子で、メールの本文・相手の名前・アドレスは含まない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailDiscrepancy {
    pub key: String,
    pub message: String,
}

/// 詳細に並べる食い違いの最大件数。超えた分は「ほか N 件」と数だけを書く。
pub const MAIL_CHECK_LISTED: usize = 10;

/// 詳細に書く失敗の理由の最大文字数(標準エラーの先頭の行を切る)。
pub const MAIL_CHECK_REASON_CHARS: usize = 200;

/// `worklog mail check` の標準出力から食い違いの行を取り出す。形に合わない行は読み飛ばす。
pub fn parse_mail_check(stdout: &str) -> Vec<MailDiscrepancy> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            if fields.next()? != "食い違い" {
                return None;
            }
            Some(MailDiscrepancy {
                key: fields.next()?.to_string(),
                message: fields.next()?.to_string(),
            })
        })
        .collect()
}

pub fn mail_check_title(count: usize) -> String {
    format!("vault の mail の状態に食い違いが{count}件あります(Git の外の状態の整合)")
}

pub fn mail_check_detail(items: &[MailDiscrepancy]) -> String {
    let listed: Vec<String> = items
        .iter()
        .take(MAIL_CHECK_LISTED)
        .map(|d| format!("{}: {}", d.key, d.message))
        .collect();
    let rest = items.len().saturating_sub(MAIL_CHECK_LISTED);
    let more = if rest > 0 {
        format!(" ほか{rest}件。")
    } else {
        String::new()
    };
    format!(
        "`worklog mail check` が食い違いを報告しています。{}。{more} 状態を Git の外(vault)に置くと、PR の差分の遷移検査が効かないので、\
         書き込み口の検査を通らない手の編集(Obsidian の画面)を、毎日ここで拾います。\
         `worklog mail check` で全件を読み、`worklog mail restore` か `forget` で直してください。",
        listed.join(" / ")
    )
}

/// 検査そのものを実行できなかった(道具がない・vault を読めない・食い違いの行を読めない)。
/// 黙って飛ばすと、検査が回っていないことに誰も気づかないので、候補として出す。
pub fn mail_check_failed_title() -> String {
    "vault の mail の状態の整合を読めませんでした(`worklog mail check` の失敗)".to_string()
}

pub fn mail_check_failed_detail(reason: &str) -> String {
    let reason: String = reason.chars().take(MAIL_CHECK_REASON_CHARS).collect();
    format!(
        "vault を宣言している機体で `worklog mail check` を実行できませんでした: {reason}。\
         この間、Git の外の mail の状態の整合は検査されていません。`worklog mail check` を手で実行して原因を確かめてください。"
    )
}

// ---------------------------------------------------------------------------
// 記録の層(#1310、ADR-1358 record-layers)。宣言のあるチェックアウトの、宣言の欠陥と、
// 宣言した層と実測の変化の速さのずれ。判定は `record-layer` が持ち、ここは文面だけを組み立てる。
// ---------------------------------------------------------------------------

/// 詳細に並べる項目の最大件数。超えた分は「ほか N 件」と数だけを書く。
pub const RECORD_LAYER_LISTED: usize = 10;

/// 宣言の欠陥(漏れ・重なり)の 1 行。
pub fn layer_defect_line(d: &record_layer::Defect) -> String {
    match d {
        record_layer::Defect::Uncovered(path) => format!("{path}: どの glob にも当たらない"),
        record_layer::Defect::Overlapping(path, globs) => {
            format!("{path}: 複数の glob に当たる({})", globs.join(" と "))
        }
    }
}

/// `repo` は `owner/repo`(チェックアウトのパスから取る)。題は日をまたいで変えない(件数を入れない)。
pub fn layer_declaration_title(repo: &str) -> String {
    format!("記録の層の宣言に欠陥があります({repo}、`.config/record-layers.toml`)")
}

pub fn layer_declaration_detail(repo: &str, problems: &[String]) -> String {
    let listed: Vec<&str> = problems
        .iter()
        .take(RECORD_LAYER_LISTED)
        .map(String::as_str)
        .collect();
    let rest = problems.len().saturating_sub(RECORD_LAYER_LISTED);
    let more = if rest > 0 {
        format!(" ほか{rest}件。")
    } else {
        String::new()
    };
    format!(
        "{repo} の記録の層の宣言が、追跡されているファイルを 1 つの glob で覆えていません: {}。{more} \
         宣言が壊れていると、Write の拒否(`hook-router` の `record-layer-guard`)は素通りになります。\
         `.config/record-layers.toml` を直して、すべての追跡ファイルに当たる glob がちょうど 1 つになるようにしてください。",
        listed.join(" / ")
    )
}

pub fn layer_drift_title(repo: &str) -> String {
    format!("記録の層の宣言と、実測の変化の速さがずれています({repo})")
}

/// 日数は入れない(毎日変わる数が本文に入ると、同じ候補を毎日入れ直してしまう)。
pub fn layer_drift_detail(repo: &str, drifts: &[record_layer::drift::Drift]) -> String {
    let listed: Vec<String> = drifts
        .iter()
        .take(RECORD_LAYER_LISTED)
        .map(|d| format!("{}({})", d.path, d.layer))
        .collect();
    let rest = drifts.len().saturating_sub(RECORD_LAYER_LISTED);
    let more = if rest > 0 {
        format!(" ほか{rest}件。")
    } else {
        String::new()
    };
    format!(
        "{repo} で、宣言した層に比べて書き換わる速さが速すぎるファイルがあります(直近{}日で、L0 は{}日以上・L1 は{}日以上・L2 は毎日、書き換わったもの): {}。{more} \
         層は記録の種類に当てるもので、コミット数そのものではありません。記録が日〜都度(L3)の速さで入れ替わるなら、\
         Git の外(Obsidian Vault)へ移し、層の宣言を直してください。速さが一時的なものなら、宣言はそのままで構いません。",
        record_layer::drift::WINDOW_DAYS,
        record_layer::drift::drift_threshold(record_layer::Layer::L0).unwrap_or(0),
        record_layer::drift::drift_threshold(record_layer::Layer::L1).unwrap_or(0),
        listed.join(" / ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mail_check_reads_only_the_discrepancy_lines() {
        let out = "食い違い\tgmail:t1/r1\t遷移が語彙にない\nread\tgmail:t2/r2\t別の行\n食い違い\tgmail:t3/r3\t終端の行が消えた(控え: closed / 今: -)\n食い違い\t欠けた行\n";
        let items = parse_mail_check(out);
        assert_eq!(
            items,
            vec![
                MailDiscrepancy {
                    key: "gmail:t1/r1".to_string(),
                    message: "遷移が語彙にない".to_string()
                },
                MailDiscrepancy {
                    key: "gmail:t3/r3".to_string(),
                    message: "終端の行が消えた(控え: closed / 今: -)".to_string()
                },
            ]
        );
    }

    #[test]
    fn mail_check_detail_lists_at_most_ten_and_counts_the_rest() {
        let items: Vec<MailDiscrepancy> = (0..13)
            .map(|i| MailDiscrepancy {
                key: format!("k{i}"),
                message: "m".to_string(),
            })
            .collect();
        let detail = mail_check_detail(&items);
        assert!(detail.contains("k9: m"), "{detail}");
        assert!(!detail.contains("k10: m"), "{detail}");
        assert!(detail.contains("ほか3件"), "{detail}");
        assert!(mail_check_title(13).contains("13件"));
    }

    #[test]
    fn mail_check_failed_detail_cuts_a_long_reason() {
        let reason = "あ".repeat(500);
        let detail = mail_check_failed_detail(&reason);
        assert!(
            detail.contains(&"あ".repeat(MAIL_CHECK_REASON_CHARS)),
            "{detail}"
        );
        assert!(
            !detail.contains(&"あ".repeat(MAIL_CHECK_REASON_CHARS + 1)),
            "{detail}"
        );
    }

    #[test]
    fn parse_target_takes_first_value() {
        assert_eq!(
            parse_target("本文\nTarget: skill/precedent-grounding\n続き"),
            Some("skill/precedent-grounding".to_string())
        );
        assert_eq!(parse_target("本文だけ"), None);
        assert_eq!(
            parse_target("  Target: hook/foo  \n他"),
            Some("hook/foo".to_string())
        );
    }

    #[test]
    fn detect_recurrence_groups_by_target() {
        let issues = vec![
            FeedbackIssue {
                number: 10,
                target: Some("skill/x".to_string()),
            },
            FeedbackIssue {
                number: 20,
                target: Some("skill/x".to_string()),
            },
            FeedbackIssue {
                number: 30,
                target: Some("skill/y".to_string()),
            },
            FeedbackIssue {
                number: 40,
                target: None,
            },
        ];
        let out = detect_recurrence(&issues, 2);
        assert_eq!(
            out,
            vec![RecurrenceCandidate {
                target: "skill/x".to_string(),
                numbers: vec![10, 20],
            }]
        );
    }

    #[test]
    fn detect_verbatim_hashes_counts_distinct_sessions() {
        let records = vec![
            CmdHashRecord {
                session_id: "s1".into(),
                hash: "h1".into(),
            },
            CmdHashRecord {
                session_id: "s2".into(),
                hash: "h1".into(),
            },
            CmdHashRecord {
                session_id: "s1".into(),
                hash: "h1".into(),
            }, // 同一セッションの重複は1回に数える
            CmdHashRecord {
                session_id: "s3".into(),
                hash: "h1".into(),
            },
            CmdHashRecord {
                session_id: "s1".into(),
                hash: "h2".into(),
            },
        ];
        let out = detect_verbatim_hashes(&records, 3);
        assert_eq!(out.len(), 1);
        assert_eq!(out.get("h1"), Some(&3));
    }

    #[test]
    fn extract_shell_code_blocks_only_bash_and_sh() {
        let md = "文\n```bash\necho a\n```\n```text\necho b\n```\n```sh\necho c\n```\n";
        let out = extract_shell_code_blocks(md);
        assert_eq!(out, vec!["echo a".to_string(), "echo c".to_string()]);
    }

    #[test]
    fn match_skill_blocks_skips_placeholders() {
        let mut blocks = HashMap::new();
        blocks.insert("s1".to_string(), vec!["real command --flag".to_string()]);
        blocks.insert("s2".to_string(), vec!["cmd <path>".to_string()]);
        let h = command_inspection::cmd_hash::hash("real command --flag");
        let mut repeated = HashMap::new();
        repeated.insert(h, 3);
        let out = match_skill_blocks(&blocks, &repeated);
        assert_eq!(
            out,
            vec![VerbatimCandidate {
                skill: "s1".to_string(),
                session_count: 3,
            }]
        );
    }

    #[test]
    fn detect_stale_skips_filters_by_threshold() {
        let entries = vec![
            ("gate-a".to_string(), 40 * 86400),
            ("gate-b".to_string(), 5 * 86400),
        ];
        let out = detect_stale_skips(&entries, 30);
        assert_eq!(
            out,
            vec![StaleSkip {
                gate: "gate-a".to_string(),
                age_days: 40,
            }]
        );
    }

    #[test]
    fn detect_demotion_candidates_filters_by_skip_count() {
        let events = vec![
            GateEventRecord {
                gate: "g1".into(),
                decision: "deny".into(),
            },
            GateEventRecord {
                gate: "g1".into(),
                decision: "skip".into(),
            },
            GateEventRecord {
                gate: "g1".into(),
                decision: "skip".into(),
            },
            GateEventRecord {
                gate: "g1".into(),
                decision: "skip".into(),
            },
            GateEventRecord {
                gate: "g2".into(),
                decision: "skip".into(),
            },
        ];
        let out = detect_demotion_candidates(&events, 3);
        assert_eq!(
            out,
            vec![DemotionCandidate {
                gate: "g1".to_string(),
                deny_count: 1,
                skip_count: 3,
            }]
        );
    }

    #[test]
    fn repo_slug_matches_wrapup_stop_gate_convention() {
        assert_eq!(
            repo_slug("tarotene/dotfiles"),
            "github-com-tarotene-dotfiles"
        );
        assert_eq!(repo_slug("Owner/Repo.Name"), "github-com-owner-repo-name");
    }

    #[test]
    fn inbox_line_is_valid_json() {
        let line = inbox_line("t", "d", "o/r");
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["title"], "t");
        assert_eq!(v["detail"], "d");
        // timer から動くとき、`--add` がリポジトリを取り違えないように、行にリポジトリを持たせる。
        assert_eq!(v["repo"], "o/r");
    }

    fn note(signal: &str, status: &str, reason: &str, first_seen: &str) -> SignalNote {
        SignalNote {
            signal: signal.into(),
            status: status.into(),
            drop_reason: reason.into(),
            first_seen: first_seen.into(),
        }
    }

    fn many(n: usize, signal: &str, status: &str, reason: &str) -> Vec<SignalNote> {
        (0..n)
            .map(|_| note(signal, status, reason, "2026-11-01"))
            .collect()
    }

    fn titles(v: &[(String, String)]) -> Vec<&str> {
        v.iter().map(|(t, _)| t.as_str()).collect()
    }

    #[test]
    fn moved_notes_are_neither_a_rejection_nor_an_adoption() {
        let vocab = Vocabulary::get();
        // 却下 3 件(one-off)に、移した 5 件が加わっても、却下率は変わらない(分母にも分子にも入れない)。
        let mut notes = many(3, "form-check", "dropped", "one-off");
        notes.extend(many(5, "form-check", "dropped", "moved"));
        let found = calibrate(&notes, vocab);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.contains("3 件が却下"), "{}", found[0].1);
        assert!(!found[0].1.contains("moved"), "{}", found[0].1);
        // 移しただけでは、却下の下限(3 件)に届かない。
        assert!(calibrate(&many(9, "form-check", "dropped", "moved"), vocab).is_empty());
        // 既存手段の探索の浅さの数にも入れない。
        let moved_suffices = many(9, "form-check", "dropped", "moved");
        assert!(calibrate(&moved_suffices, vocab).is_empty());
    }

    #[test]
    fn a_signal_dropped_often_is_flagged_but_the_floor_and_ratio_hold() {
        let vocab = Vocabulary::get();
        // 却下 2 件(下限 3 に届かない)。
        let mut notes = many(2, "form-check", "dropped", "one-off");
        assert!(calibrate(&notes, vocab).is_empty());
        // 却下 3 件、採用 0 件 → 却下率 100%。
        notes.extend(many(1, "form-check", "dropped", "preference"));
        let found = calibrate(&notes, vocab);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].0.contains("form-check"), "{found:?}");
        assert!(found[0].1.contains("one-off×2"), "{found:?}");
        // 採用が増えて却下率が 2/3 を割ると、旗は下りる(却下 3、採用 2 → 60%)。
        notes.extend(many(2, "form-check", "fixed", ""));
        assert!(calibrate(&notes, vocab).is_empty());
        // 却下 4、採用 2 → ちょうど 2/3 → 旗が立つ(境界は含む)。
        notes.extend(many(1, "form-check", "dropped", "one-off"));
        assert_eq!(calibrate(&notes, vocab).len(), 1);
    }

    #[test]
    fn open_notes_are_not_counted_as_adjudicated() {
        let vocab = Vocabulary::get();
        let mut notes = many(3, "form-check", "dropped", "one-off");
        notes.extend(many(10, "form-check", "open", ""));
        assert_eq!(calibrate(&notes, vocab).len(), 1);
    }

    #[test]
    fn two_misreads_flag_a_signal_even_below_the_floor() {
        let vocab = Vocabulary::get();
        let notes = many(2, "copy-drift", "dropped", "misread-signal");
        let found = calibrate(&notes, vocab);
        assert_eq!(found.len(), 1);
        assert!(found[0].1.contains("misread-signal×2"), "{found:?}");
        // 1 件では足りない。
        assert!(calibrate(&many(1, "copy-drift", "dropped", "misread-signal"), vocab).is_empty());
    }

    #[test]
    fn notes_before_the_signals_since_date_are_not_counted() {
        let vocab = Vocabulary::get();
        // since は 2026-10-30。定義を直す前のノートは数えない。
        let old: Vec<SignalNote> = (0..5)
            .map(|_| note("form-check", "dropped", "one-off", "2026-10-29"))
            .collect();
        assert!(calibrate(&old, vocab).is_empty());
    }

    #[test]
    fn unclassified_piling_up_suggests_a_new_signal() {
        let vocab = Vocabulary::get();
        assert!(calibrate(&many(4, "unclassified", "open", ""), vocab).is_empty());
        let found = calibrate(&many(5, "unclassified", "open", ""), vocab);
        assert_eq!(found.len(), 1);
        assert!(found[0].0.contains("語彙に追加する"), "{found:?}");
    }

    #[test]
    fn unclassified_counts_only_notes_still_waiting_for_a_ruling() {
        let vocab = Vocabulary::get();
        // 5 件でも、裁定が済んだ・失効したものは数えない(open は 2 件)。
        let mut notes = many(2, "unclassified", "open", "");
        notes.extend(many(1, "unclassified", "fixed", ""));
        notes.extend(many(1, "unclassified", "issued", ""));
        notes.extend(many(1, "unclassified", "dropped", ""));
        notes.extend(many(1, "unclassified", "lapsed", ""));
        assert!(calibrate(&notes, vocab).is_empty());
        // open が下限(5)に届けば出て、件数は open の数。
        notes.extend(many(3, "unclassified", "open", ""));
        let found = calibrate(&notes, vocab);
        assert_eq!(found.len(), 1);
        assert!(found[0].1.contains("5 件"), "{found:?}");
    }

    #[test]
    fn existing_suffices_across_signals_points_at_the_search() {
        let vocab = Vocabulary::get();
        let mut notes = many(1, "form-check", "dropped", "existing-suffices");
        notes.extend(many(1, "copy-drift", "dropped", "existing-suffices"));
        assert!(calibrate(&notes, vocab).is_empty());
        notes.extend(many(1, "guard-misfire", "dropped", "existing-suffices"));
        let found = calibrate(&notes, vocab);
        assert_eq!(titles(&found).len(), 1, "{found:?}");
        assert!(found[0].0.contains("探索が浅い"), "{found:?}");
    }

    #[test]
    fn unknown_signals_are_ignored_and_details_carry_no_note_text() {
        let vocab = Vocabulary::get();
        assert!(calibrate(&many(9, "vibes", "dropped", "one-off"), vocab).is_empty());
        let found = calibrate(&many(3, "form-check", "dropped", "one-off"), vocab);
        // 件数と理由の id と語彙のパスだけ。
        assert!(found[0].1.chars().count() < 400, "{found:?}");
    }

    #[test]
    fn record_layer_texts_are_stable_and_bounded() {
        assert_eq!(
            layer_declaration_title("o/r"),
            layer_declaration_title("o/r"),
            "題に件数や日を入れない"
        );
        let problems: Vec<String> = (0..13).map(|i| format!("p{i}: x")).collect();
        let detail = layer_declaration_detail("o/r", &problems);
        assert!(
            detail.contains("p9: x") && !detail.contains("p10: x"),
            "{detail}"
        );
        assert!(detail.contains("ほか3件"), "{detail}");

        let drifts: Vec<record_layer::drift::Drift> = (0..2)
            .map(|i| record_layer::drift::Drift {
                path: format!("src/{i}.rs"),
                layer: record_layer::Layer::L1,
                days: 5 + i,
            })
            .collect();
        let detail = layer_drift_detail("o/r", &drifts);
        assert!(detail.contains("src/0.rs(L1) / src/1.rs(L1)"), "{detail}");
        assert!(
            !detail.contains("(5)") && !detail.contains("6日"),
            "{detail}"
        );
    }

    #[test]
    fn layer_defect_lines_name_the_path_and_the_cause() {
        assert!(
            layer_defect_line(&record_layer::Defect::Uncovered("a/b".into()))
                .contains("a/b: どの glob にも当たらない")
        );
        let l = layer_defect_line(&record_layer::Defect::Overlapping(
            "a/b".into(),
            vec!["a/**".into(), "a/b".into()],
        ));
        assert!(l.contains("a/** と a/b"), "{l}");
    }
}
