//! 通した段落の記録(`records.jsonl`)。書き直しのコマンドが書き、関所(投稿の PreToolUse、
//! 文書ファイルの Stop)が読む。記録の形式の正本はここだけ。
//!
//! 1 行 1 段落: `{"ts_unix":…, "sha":"…", "state":"polished|skipped", "model":"…", "reason":"…"}`。
//! `sha` は段落の最終の本文の [`crate::blocks::hash`]。書き直した段落は書き直した後の本文、
//! 素通しにした段落は元の本文。関所は state を区別せず、`sha` があれば「通した」とみなす
//! (素通しは fail-open で、止めない設計。後から知らせる経路は gate イベント)。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub ts_unix: u64,
    pub sha: String,
    /// `"polished"`(書き直した、または書き直す必要がないと確かめた)か `"skipped"`(素通し)。
    pub state: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 素通しの原因が、混雑・時間切れのような一時的なもの(再依頼や予備モデルでも通せなかった)か。
    /// キーの未設定のような恒久的な原因や、照合の外れでは立てない。古い記録にはないので `false`。
    #[serde(default, skip_serializing_if = "is_false")]
    pub transient: bool,
    /// メール・メッセージの基準(文体規約に例文集を追加したもの。`ja-polish --message`)で通した段落か。
    /// 文書の基準で通した段落(古い記録も)は `false`。メール・Slack の下書きの関所は、この印のある段落だけを通す。
    #[serde(default, skip_serializing_if = "is_false")]
    pub message: bool,
    /// 素通しの原因が、無料枠の **1 日の** 上限([`crate::llm::FailureKind::DailyLimit`])か。そのモデルは次の再開まで使えず、
    /// 何段落を求めても通らないので、関所は、この印のある素通しが直近の最後の 1 件なら、記録の件数が足りなくても
    /// 「動けない」とみなす([`unavailable`])。古い記録にはないので `false`。
    #[serde(default, skip_serializing_if = "is_false")]
    pub daily_limit: bool,
    /// 書き直しで、モデル(と後段の textlint)が段落の本文を変えたか。`Some(false)` は、モデルが「直す必要がない」と
    /// 返した(または、変えずに返した)段落で、記録上は `polished` のまま通る。この印がないと、劣化したモデルが
    /// 何も直さずに返しても、通した段落として数えられて見えない(2026-11-27、予備の軽量モデルが答えた段落が
    /// 直近 7 日の 89%)。古い記録・素通しの記録にはない(`None`)ので、率は印のある記録だけで数える。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    /// 書き直したのでなく、別の段落(改番だけで数字が変わる前の本文)の記録から引き継いだ記録か
    /// ([`crate::carry`])。質の率(予備のモデルが答えた割合・変更なしの割合)には数えない。古い記録にはないので `false`。
    #[serde(default, skip_serializing_if = "is_false")]
    pub carried: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Entry {
    pub fn polished(sha: String, model: &str) -> Self {
        Entry {
            ts_unix: now(),
            sha,
            state: "polished".to_string(),
            model: model.to_string(),
            reason: None,
            transient: false,
            message: false,
            daily_limit: false,
            changed: None,
            carried: false,
        }
    }

    /// 改番だけで数字が変わった段落に、元の段落の記録を引き継ぐ([`Entry::carried`])。書き直しではないので、
    /// モデルの名前は `carried`、`changed` の印も付けない(質の率に数えない)。
    pub fn carried(sha: String) -> Self {
        let mut e = Entry::polished(sha, "carried");
        e.carried = true;
        e
    }

    /// 書き直しで本文が変わったか([`Entry::changed`])を記録する。
    pub fn with_changed(mut self, changed: bool) -> Self {
        self.changed = Some(changed);
        self
    }

    pub fn skipped(sha: String, model: &str, reason: &str) -> Self {
        Entry {
            ts_unix: now(),
            sha,
            state: "skipped".to_string(),
            model: model.to_string(),
            reason: Some(reason.to_string()),
            transient: false,
            message: false,
            daily_limit: false,
            changed: None,
            carried: false,
        }
    }

    /// 素通しの原因が一時的なもの([`Entry::transient`])だと印を付ける。
    pub fn with_transient(mut self, transient: bool) -> Self {
        self.transient = transient;
        self
    }

    /// 素通しの原因が 1 日の上限([`Entry::daily_limit`])だと印を付ける。
    pub fn with_daily_limit(mut self, daily_limit: bool) -> Self {
        self.daily_limit = daily_limit;
        self
    }

    /// メール・メッセージの基準で通した段落([`Entry::message`])だと印を付ける。
    pub fn with_message(mut self, message: bool) -> Self {
        self.message = message;
        self
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 状態のディレクトリ: `${XDG_STATE_HOME:-$HOME/.local/state}/claude/ja-polish`
/// (gate-events.jsonl と同じ親)。
pub fn state_dir() -> Option<PathBuf> {
    Some(
        process_env::Xdg::State
            .resolve()?
            .join("claude")
            .join("ja-polish"),
    )
}

pub fn records_path() -> Option<PathBuf> {
    Some(state_dir()?.join("records.jsonl"))
}

/// 記録済みの `sha` の集合(書き直した段落も、素通しの段落も含む)。ファイルがない・読めない行は
/// 空・読み飛ばし(関所の判定を記録の不調で止めない)。**関所(投稿・Stop)と `--check` が使う**:
/// 素通しの段落で止めると、動けない間に何も出せなくなるので、素通しも「通した」とみなす。
pub fn load(path: &Path) -> HashSet<String> {
    load_where(path, |_| true)
}

/// 書き直した(`state` が `polished`)段落の `sha` の集合。**`ja-polish` コマンドの書き直しが使う**:
/// 素通しの段落は、動けない間(キーがない・混雑・時間切れ)に元の文のまま通しただけなので、次に
/// 実行したときに書き直しの対象へ戻す。素通しも「通した」とみなす [`load`] のままだと、直ったあとも
/// 文面を変えない限り二度と書き直されない(2026-11-12 に、時間切れで素通しにした 10 段落で実測した)。
pub fn load_polished(path: &Path) -> HashSet<String> {
    load_where(path, |e| e.state == "polished")
}

/// メール・メッセージの基準で通した(`message` の印がある)段落の `sha` の集合。書き直した段落も、素通しの
/// 段落も含む。**メール・Slack の下書きの関所が使う**: 文書の基準で通した段落は、例文どおりの言い回しを保つ指示を
/// 受けていないので、下書きとしては通さない。素通しも通したとみなすのは、[`load`] と同じ理由(動けない間に止めない)。
pub fn load_message(path: &Path) -> HashSet<String> {
    load_where(path, |e| e.message)
}

/// メール・メッセージの基準で書き直した(`message` の印があり、`state` が `polished`)段落の `sha` の集合。
/// **`ja-polish --message` の書き直しが使う**: 文書の基準で通した段落も、素通しの段落も、例文集つきの基準でもう一度
/// 対象にする([`load_polished`] と同じ見方を、メッセージの基準で)。
pub fn load_message_polished(path: &Path) -> HashSet<String> {
    load_where(path, |e| e.message && e.state == "polished")
}

fn load_where(path: &Path, keep: impl Fn(&Entry) -> bool) -> HashSet<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };
    text.lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .filter(|e| keep(e))
        .map(|e| e.sha)
        .collect()
}

/// 混雑・時間切れによる素通しの率を見る期間(秒)。7 日。
pub const TRANSIENT_WINDOW: u64 = 7 * 24 * 60 * 60;

/// 率を判定に使う、期間内の最少の段落数。数件の記録で 1〜2 件が素通しになっただけで率が跳ね上がり、
/// 課金の検討を知らせすぎないための下限。
pub const TRANSIENT_MIN_SAMPLES: usize = 20;

/// 期間内の記録の数と、そのうち一時的な原因(混雑・時間切れ)で通せなかった素通しの数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransientRate {
    pub transient: usize,
    pub total: usize,
}

impl TransientRate {
    /// 一時的な原因の素通しの割合(%)。記録がなければ 0。
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.transient as f64 * 100.0 / self.total as f64
        }
    }
}

/// `now_unix` から `window_secs` 秒さかのぼった期間の記録を数える。キーの未設定や照合の外れによる
/// 素通しは、`transient` の印がないので、分子に入らない(分母には入る)。`transient` の印を持たない古い記録も
/// 同じ。ファイルがない・読めない行は数えない。
pub fn transient_rate(path: &Path, now_unix: u64, window_secs: u64) -> TransientRate {
    let Ok(text) = std::fs::read_to_string(path) else {
        return TransientRate::default();
    };
    let since = now_unix.saturating_sub(window_secs);
    let mut rate = TransientRate::default();
    for e in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .filter(|e| e.ts_unix >= since)
    {
        rate.total += 1;
        if e.transient {
            rate.transient += 1;
        }
    }
    rate
}

/// 期間内に書き直した(`polished`)段落の数と、そのうち主のモデル以外(予備のモデル)が答えた数、変更の有無を
/// 記録した段落の数と、そのうち本文を変えなかった数。
///
/// [`TransientRate`] は素通しの率しか数えず、素通しにならずに予備の軽量モデルへ流れた段落(無料枠の 1 日の上限のあと、
/// 直近 7 日で 89%)は、通した段落として数えられて見えなかった。この率は、その劣化を見えるようにする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QualityRate {
    pub polished: usize,
    pub fallback: usize,
    /// `changed` の印を持つ書き直しの数(古い記録は印がなく、分母に入らない)。
    pub marked: usize,
    pub unchanged: usize,
}

impl QualityRate {
    /// 予備のモデルが答えた段落の割合(%)。書き直しがなければ 0。
    pub fn fallback_percent(&self) -> f64 {
        percent(self.fallback, self.polished)
    }

    /// 本文を変えずに返した段落の割合(%)。印のある記録がなければ 0。
    pub fn unchanged_percent(&self) -> f64 {
        percent(self.unchanged, self.marked)
    }
}

fn percent(n: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        n as f64 * 100.0 / total as f64
    }
}

/// `now_unix` から `window_secs` 秒さかのぼった期間の、書き直した段落を数える。`primary` は設定の主のモデル:
/// 記録の `model` は実際に答えたモデルなので、これと違えば予備が答えたことになる。素通しは数えない。
pub fn quality_rate(path: &Path, now_unix: u64, window_secs: u64, primary: &str) -> QualityRate {
    let Ok(text) = std::fs::read_to_string(path) else {
        return QualityRate::default();
    };
    let since = now_unix.saturating_sub(window_secs);
    let mut rate = QualityRate::default();
    for e in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .filter(|e| e.ts_unix >= since && e.state == "polished" && !e.carried)
    {
        rate.polished += 1;
        if e.model != primary {
            rate.fallback += 1;
        }
        if let Some(changed) = e.changed {
            rate.marked += 1;
            if !changed {
                rate.unchanged += 1;
            }
        }
    }
    rate
}

/// `ja-polish` が動けない、と見る直近の件数と、最後の 1 件からの猶予(秒)。
pub const UNAVAILABLE_RUN: usize = 5;
pub const UNAVAILABLE_WINDOW: u64 = 60 * 60;

/// `ja-polish` が動けない状態か。直近の `UNAVAILABLE_RUN` 件の記録がすべて素通し(`skipped`)で、最後の 1 件が
/// `UNAVAILABLE_WINDOW` 秒以内なら、動けないとみなす(API キーがない、LLM に届かない、など)。
///
/// 関所は、この間、通していない段落を拒否しない。本文を書いて `ja-polish` を通して出し直す往復を求めても、結果は
/// 全部素通しで、書き直しは 1 件も起きない。猶予が過ぎると関所は元に戻り、次の 1 回の往復が、直ったかの確かめになる
/// (直っていれば書き直しの記録が入り、素通しの並びが切れる)。
///
/// 無料枠の 1 日の上限([`Entry::daily_limit`])は、件数を待たない。最後の 1 件がその印のある素通しで、猶予の中なら、
/// 動けないとみなす。上限に当たった直後の最初の往復は、書き直しの記録がまだ並びに混ざっていて 5 件に届かず、関所が
/// 何も変わらない往復を求めてしまうため(2026-11-20)。
pub fn unavailable(path: &Path, now_unix: u64) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let entries: Vec<Entry> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .collect();
    let fresh = |e: &Entry| now_unix.saturating_sub(e.ts_unix) <= UNAVAILABLE_WINDOW;
    if entries
        .last()
        .is_some_and(|e| e.state == "skipped" && e.daily_limit && fresh(e))
    {
        return true;
    }
    let recent: Vec<&Entry> = entries.iter().rev().take(UNAVAILABLE_RUN).collect();
    recent.len() == UNAVAILABLE_RUN
        && recent.iter().all(|e| e.state == "skipped")
        && recent.first().is_some_and(|e| fresh(e))
}

/// 今、`ja-polish` が動けない状態か([`unavailable`])。記録の場所が決まらなければ `false`。
pub fn unavailable_now() -> bool {
    records_path().is_some_and(|p| unavailable(&p, now()))
}

/// 追記する。書けなかったら `Err`(呼び出し側が警告にする)。
pub fn append(path: &Path, entries: &[Entry]) -> std::io::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    for e in entries {
        let line = serde_json::to_string(e)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        writeln!(f, "{line}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/records.jsonl");
        append(
            &path,
            &[
                Entry::polished("aaa".into(), "m"),
                Entry::skipped("bbb".into(), "m", "タイムアウト"),
            ],
        )
        .unwrap();
        append(&path, &[Entry::polished("ccc".into(), "m")]).unwrap();
        let set = load(&path);
        assert_eq!(set.len(), 3);
        assert!(set.contains("aaa") && set.contains("bbb") && set.contains("ccc"));
    }

    fn entry_at(ts: u64, state: &str) -> Entry {
        Entry {
            ts_unix: ts,
            sha: format!("sha{ts}"),
            state: state.to_string(),
            model: "m".to_string(),
            reason: None,
            transient: false,
            message: false,
            daily_limit: false,
            changed: None,
            carried: false,
        }
    }

    #[test]
    fn carried_entries_count_as_polished_for_the_gate_but_not_in_the_quality_rates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let t = now();
        append(
            &path,
            &[
                Entry::polished("a".into(), "main").with_changed(true),
                Entry::carried("b".into()),
            ],
        )
        .unwrap();
        // 関所は、引き継いだ段落も通したとみなす。
        assert!(load(&path).contains("b") && load_polished(&path).contains("b"));
        // 率には数えない(モデル名が主と違っても、予備のモデルが答えた割合に入らない)。
        let r = quality_rate(&path, t + 10, 3600, "main");
        assert_eq!((r.polished, r.fallback, r.marked), (1, 0, 1), "{r:?}");
        // 印は、引き継ぎの記録にだけ付き、ふつうの記録の形は変わらない。
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("\"carried\":true").count(), 1, "{text}");
    }

    #[test]
    fn message_flag_is_written_only_when_set_and_load_message_keeps_only_marked_paragraphs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        append(
            &path,
            &[
                Entry::polished("doc".into(), "m"),
                Entry::polished("msg".into(), "m").with_message(true),
                Entry::skipped("msg-skip".into(), "m", "時間切れ").with_message(true),
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(!lines[0].contains("message"), "{}", lines[0]);
        assert!(lines[1].contains("\"message\":true"), "{}", lines[1]);
        // 下書きの関所の見方: メッセージの基準で通した段落(素通しも)だけ。文書の基準で通した段落は通さない。
        let passed = load_message(&path);
        assert!(passed.contains("msg") && passed.contains("msg-skip") && !passed.contains("doc"));
        // 書き直しの見方: メッセージの基準で書き直した段落だけを数え、素通しはもう一度対象にする。
        let polished = load_message_polished(&path);
        assert!(
            polished.contains("msg") && !polished.contains("msg-skip") && !polished.contains("doc")
        );
        // 印を持たない古い行は、文書の基準で通した段落として読める。
        let old: Entry = serde_json::from_str(
            "{\"ts_unix\":1,\"sha\":\"x\",\"state\":\"polished\",\"model\":\"m\"}",
        )
        .unwrap();
        assert!(!old.message);
    }

    #[test]
    fn transient_flag_is_written_only_when_set_and_old_lines_read_as_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        append(
            &path,
            &[
                Entry::skipped("a".into(), "m", "混雑").with_transient(true),
                Entry::skipped("b".into(), "m", "キー未設定"),
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("\"transient\":true"), "{}", lines[0]);
        assert!(!lines[1].contains("transient"), "{}", lines[1]);
        let old: Entry = serde_json::from_str(
            "{\"ts_unix\":1,\"sha\":\"x\",\"state\":\"skipped\",\"model\":\"m\"}",
        )
        .unwrap();
        assert!(!old.transient);
    }

    #[test]
    fn quality_rate_counts_fallback_answers_and_unchanged_among_marked_polishes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let now = 1_000_000u64;
        let at = |ts: u64, e: Entry| Entry { ts_unix: ts, ..e };
        append(
            &path,
            &[
                // 期間の外: 数えない。
                at(
                    now - 8 * 86_400,
                    Entry::polished("old".into(), "lite").with_changed(false),
                ),
                // 主のモデルが直した。
                at(
                    now - 600,
                    Entry::polished("a".into(), "main").with_changed(true),
                ),
                // 予備が、変えずに返した。
                at(
                    now - 500,
                    Entry::polished("b".into(), "lite").with_changed(false),
                ),
                // 予備が直した。
                at(
                    now - 400,
                    Entry::polished("c".into(), "lite").with_changed(true),
                ),
                // 古い形式の記録: 書き直しには数えるが、変更の有無の分母には入れない。
                at(now - 300, Entry::polished("d".into(), "lite")),
                // 素通しは数えない。
                at(now - 200, Entry::skipped("e".into(), "main", "混雑")),
            ],
        )
        .unwrap();
        let r = quality_rate(&path, now, TRANSIENT_WINDOW, "main");
        assert_eq!(
            r,
            QualityRate {
                polished: 4,
                fallback: 3,
                marked: 3,
                unchanged: 1
            }
        );
        assert!((r.fallback_percent() - 75.0).abs() < 1e-9);
        assert!((r.unchanged_percent() - 100.0 / 3.0).abs() < 1e-9);
        assert_eq!(
            quality_rate(
                &dir.path().join("none.jsonl"),
                now,
                TRANSIENT_WINDOW,
                "main"
            ),
            QualityRate::default()
        );
    }

    #[test]
    fn changed_mark_is_omitted_when_unknown_and_survives_a_round_trip() {
        let none = serde_json::to_string(&Entry::polished("a".into(), "m")).unwrap();
        assert!(!none.contains("changed"), "{none}");
        let some =
            serde_json::to_string(&Entry::polished("a".into(), "m").with_changed(false)).unwrap();
        assert!(some.contains("\"changed\":false"), "{some}");
        let back: Entry = serde_json::from_str(&some).unwrap();
        assert_eq!(back.changed, Some(false));
    }

    #[test]
    fn transient_rate_counts_only_the_window_and_only_marked_skips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let now = 1_000_000u64;
        let at = |ts: u64, e: Entry| Entry { ts_unix: ts, ..e };
        append(
            &path,
            &[
                // 期間の外(8 日前): 数えない。
                at(
                    now - 8 * 86_400,
                    Entry::skipped("old".into(), "m", "混雑").with_transient(true),
                ),
                // 期間の中: 書き直し 2、混雑の素通し 1、キー未設定の素通し 1(分母だけに入る)。
                at(now - 86_400, Entry::polished("a".into(), "m")),
                at(now - 3_600, Entry::polished("b".into(), "m")),
                at(
                    now - 600,
                    Entry::skipped("c".into(), "m", "混雑").with_transient(true),
                ),
                at(now - 60, Entry::skipped("d".into(), "m", "No key found")),
            ],
        )
        .unwrap();
        let r = transient_rate(&path, now, TRANSIENT_WINDOW);
        assert_eq!(
            r,
            TransientRate {
                transient: 1,
                total: 4
            }
        );
        assert!((r.percent() - 25.0).abs() < 1e-9);
        assert_eq!(
            transient_rate(&dir.path().join("none.jsonl"), now, TRANSIENT_WINDOW),
            TransientRate::default()
        );
        assert_eq!(TransientRate::default().percent(), 0.0);
    }

    #[test]
    fn unavailable_needs_a_recent_run_of_skips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let now = 100_000u64;
        // 記録がない・足りない: 動ける(拒否する側に倒す)。
        assert!(!unavailable(&path, now));
        let skips: Vec<Entry> = (0..UNAVAILABLE_RUN as u64 - 1)
            .map(|i| entry_at(now - 60 + i, "skipped"))
            .collect();
        append(&path, &skips).unwrap();
        assert!(!unavailable(&path, now), "件数が足りない");
        // 直近 5 件がすべて素通しで、最後が新しい: 動けない。
        append(&path, &[entry_at(now - 10, "skipped")]).unwrap();
        assert!(unavailable(&path, now));
        // 最後の 1 件が猶予より古い: 元に戻る(次の往復が確かめになる)。
        assert!(!unavailable(&path, now + UNAVAILABLE_WINDOW + 1));
        // 書き直しの記録が 1 件入れば、並びが切れる(直った)。
        append(&path, &[entry_at(now - 5, "polished")]).unwrap();
        assert!(!unavailable(&path, now));
        // 古い素通しの並びは数えない: 最後の 5 件に書き直しが混ざらなくなれば、また動けない。
        let more: Vec<Entry> = (0..UNAVAILABLE_RUN as u64)
            .map(|i| entry_at(now - 4 + i, "skipped"))
            .collect();
        append(&path, &more).unwrap();
        assert!(unavailable(&path, now + 5));
    }

    #[test]
    fn a_fresh_daily_limit_skip_alone_makes_it_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let now = 100_000u64;
        let at = |ts: u64, e: Entry| Entry { ts_unix: ts, ..e };
        // 書き直しが数件通ったあと、1 日の上限に当たって 1 件だけ素通しになった: 5 件の並びには届かないが、動けない。
        append(
            &path,
            &[
                entry_at(now - 300, "polished"),
                entry_at(now - 200, "polished"),
                at(
                    now - 10,
                    Entry::skipped("q".into(), "m", "quota")
                        .with_transient(true)
                        .with_daily_limit(true),
                ),
            ],
        )
        .unwrap();
        assert!(unavailable(&path, now));
        // 猶予が過ぎれば、元に戻る(次の往復が、上限が明けたかの確かめになる)。
        assert!(!unavailable(&path, now + UNAVAILABLE_WINDOW + 1));
        // 混雑の素通し(上限の印なし)は、件数が足りなければ動けないとはみなさない。
        let busy = dir.path().join("busy.jsonl");
        append(
            &busy,
            &[
                entry_at(now - 200, "polished"),
                at(
                    now - 10,
                    Entry::skipped("b".into(), "m", "busy").with_transient(true),
                ),
            ],
        )
        .unwrap();
        assert!(!unavailable(&busy, now));
        // 上限の素通しのあとに、書き直しの記録が入れば(上限が明けた)、動ける。
        append(&path, &[entry_at(now - 5, "polished")]).unwrap();
        assert!(!unavailable(&path, now));
    }

    #[test]
    fn daily_limit_flag_is_written_only_when_set_and_old_lines_read_as_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        append(
            &path,
            &[
                Entry::skipped("a".into(), "m", "上限").with_daily_limit(true),
                Entry::skipped("b".into(), "m", "混雑"),
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("\"daily_limit\":true"), "{}", lines[0]);
        assert!(!lines[1].contains("daily_limit"), "{}", lines[1]);
        let old: Entry = serde_json::from_str(
            "{\"ts_unix\":1,\"sha\":\"x\",\"state\":\"skipped\",\"model\":\"m\"}",
        )
        .unwrap();
        assert!(!old.daily_limit);
    }

    #[test]
    fn load_polished_leaves_out_skipped_paragraphs_but_load_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        append(
            &path,
            &[
                Entry::polished("done".into(), "m"),
                Entry::skipped("passed-through".into(), "m", "時間切れ").with_transient(true),
            ],
        )
        .unwrap();
        // 関所の見方: 素通しも通した。
        let all = load(&path);
        assert!(all.contains("done") && all.contains("passed-through"));
        // 書き直しの見方: 素通しはもう一度対象にする。
        let polished = load_polished(&path);
        assert!(polished.contains("done") && !polished.contains("passed-through"));
        assert!(load_polished(&dir.path().join("none.jsonl")).is_empty());
    }

    #[test]
    fn load_survives_missing_file_and_broken_lines() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&dir.path().join("none.jsonl")).is_empty());
        let path = dir.path().join("r.jsonl");
        std::fs::write(
            &path,
            "not json\n{\"ts_unix\":1,\"sha\":\"ok\",\"state\":\"polished\",\"model\":\"m\"}\n{}\n",
        )
        .unwrap();
        let set = load(&path);
        assert_eq!(set.len(), 1);
        assert!(set.contains("ok"));
    }

    #[test]
    fn empty_append_does_not_create_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        append(&path, &[]).unwrap();
        assert!(!path.exists());
    }
}
