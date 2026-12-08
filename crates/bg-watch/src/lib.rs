//! 背景で待つ処理の出力ファイルを読み、経過・進み具合・残り時間の見込みを 1 行にする
//! (docs/agents/bg-watch.md)。
//!
//! ここにあるのは、出力の末尾の文字列と数値から行を作る関数だけで、時計もファイルも読まない。
//! 待ちのループは `main.rs` が持つ。

use serde_json::Value;

/// どの行も、この接頭辞で始まる(通知の中で、どの道具の行かを読み分けるため)。
pub const PREFIX: &str = "[bg-watch]";

/// 出力なしを行に書き始める長さ(秒)。1 回の間隔だけ黙っているのは普通なので、2 分から書く。
pub const SILENT_FROM_SECS: u64 = 120;

/// 履歴から中央値を取るときに見る、同じ名前の直近の件数。
const HISTORY_WINDOW: usize = 10;

/// 最新の行を行に載せるときの上限(文字数)。
const LAST_LINE_MAX_CHARS: usize = 80;

/// Claude Code が、背景タスクの出力ファイルの末尾に、完了時に書く行から終了コードを読む。
///
/// 形は `[exited with code N]`(2026-12-08 に、終了コード 0 と 3 で 1 回ずつ実測)。
/// 末尾の空でない行がこの形のときだけ `Some`。
pub fn exit_code(tail: &str) -> Option<i32> {
    let line = tail.lines().rev().find(|l| !l.trim().is_empty())?;
    line.trim()
        .strip_prefix("[exited with code ")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// 完了の行を除いた、処理そのものの出力。
fn body(tail: &str) -> &str {
    if exit_code(tail).is_none() {
        return tail;
    }
    let trimmed = tail.trim_end();
    match trimmed.rfind('\n') {
        Some(i) => &trimmed[..i],
        None => "",
    }
}

/// 処理の出力の、最新の空でない行(長ければ切る)。
pub fn last_line(tail: &str) -> Option<String> {
    let line = body(tail).lines().rev().find(|l| !l.trim().is_empty())?;
    let line = line.trim();
    let mut out: String = line.chars().take(LAST_LINE_MAX_CHARS).collect();
    if line.chars().count() > LAST_LINE_MAX_CHARS {
        out.push('…');
    }
    Some(out)
}

/// 出力の中の、最後の `n/m`(`412/980`、`[3/7]`、`報告済み 7/12 件`)を読む。
///
/// 進み具合でないもの(パス・URL・日付・小数)を拾わないよう、次のものは読まない:
/// 前後が英数字・`/`・`.`・`-`・`:` に接している、先頭が 0 の 2 桁以上、`n > m`、`m < 2`。
pub fn progress(tail: &str) -> Option<(u64, u64)> {
    let b = body(tail).as_bytes();
    let mut found = None;
    for (i, &c) in b.iter().enumerate() {
        if c != b'/' {
            continue;
        }
        let mut l = i;
        while l > 0 && b[l - 1].is_ascii_digit() {
            l -= 1;
        }
        let mut r = i + 1;
        while r < b.len() && b[r].is_ascii_digit() {
            r += 1;
        }
        if l == i || r == i + 1 {
            continue;
        }
        let glued = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'.' | b'-' | b':');
        if (l > 0 && glued(b[l - 1])) || (r < b.len() && glued(b[r])) {
            continue;
        }
        let (Some(n), Some(m)) = (number(&b[l..i]), number(&b[i + 1..r])) else {
            continue;
        };
        if m >= 2 && n <= m {
            found = Some((n, m));
        }
    }
    found
}

/// 10 進の数字の並び。先頭が 0 の 2 桁以上と、10 桁以上は読まない。
fn number(digits: &[u8]) -> Option<u64> {
    if digits.len() > 9 || (digits.len() > 1 && digits[0] == b'0') {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// 残り時間の見込みを、何から出したか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// 出力の `n/m` と経過時間からの外挿。
    Progress,
    /// 開始時の見積もり(`--expect`)。
    Expect,
    /// 同じ名前の過去の所要時間の中央値。
    History,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Source::Progress => "進み具合からの外挿",
            Source::Expect => "開始時の見積もり",
            Source::History => "過去の所要時間の中央値",
        }
    }
}

/// 残り時間の見込み。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outlook {
    /// あと `secs` 秒。
    Remaining { secs: u64, source: Source },
    /// 見込み(`expected` 秒)を超えた。
    Overdue { expected: u64, source: Source },
    /// 見込みを出す材料がない。推測しない。
    Unknown,
}

/// 見込みを、進み具合の外挿 → 開始時の見積もり → 過去の中央値、の順で取る。
///
/// `n == 0` の進み具合は、外挿できないので次へ送る。
pub fn outlook(
    elapsed: u64,
    progress: Option<(u64, u64)>,
    expect: Option<u64>,
    history: Option<u64>,
) -> Outlook {
    if let Some((n, m)) = progress {
        if n > 0 {
            let secs = (u128::from(elapsed) * u128::from(m - n) / u128::from(n)) as u64;
            return Outlook::Remaining {
                secs,
                source: Source::Progress,
            };
        }
    }
    let fixed = expect
        .map(|e| (e, Source::Expect))
        .or(history.map(|h| (h, Source::History)));
    match fixed {
        Some((expected, source)) if elapsed <= expected => Outlook::Remaining {
            secs: expected - elapsed,
            source,
        },
        Some((expected, source)) => Outlook::Overdue { expected, source },
        None => Outlook::Unknown,
    }
}

/// 秒を、行に載せる粗さで書く(1 分未満は秒、1 時間未満は分、それ以上は時間と分)。
pub fn rough(secs: u64) -> String {
    if secs < 60 {
        format!("{secs} 秒")
    } else if secs < 3600 {
        format!("{} 分", (secs + 30) / 60)
    } else {
        format!("{} 時間 {} 分", secs / 3600, secs % 3600 / 60)
    }
}

/// 秒を、端数まで書く(完了の行の所要時間)。
pub fn exact(secs: u64) -> String {
    if secs < 60 {
        format!("{secs} 秒")
    } else if secs < 3600 {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    } else {
        format!(
            "{} 時間 {} 分 {} 秒",
            secs / 3600,
            secs % 3600 / 60,
            secs % 60
        )
    }
}

/// 途中の 1 行に載せる値。
#[derive(Debug, Clone)]
pub struct Tick<'a> {
    pub label: &'a str,
    pub elapsed: u64,
    pub progress: Option<(u64, u64)>,
    pub outlook: Outlook,
    /// 今の時刻(unix 秒)。予測完了時刻を書くのに使う。
    pub now_unix: u64,
    /// 出力が増えていない長さ(秒)。
    pub silent_secs: u64,
    pub last_line: Option<String>,
}

/// 途中の 1 行。
pub fn tick_line(t: &Tick) -> String {
    let mut parts = vec![format!("経過 {}", rough(t.elapsed))];
    if let Some((n, m)) = t.progress {
        parts.push(format!("進み {n}/{m} ({}%)", n * 100 / m));
    }
    parts.push(match t.outlook {
        Outlook::Remaining { secs, source } => format!(
            "残り 約 {}({} ごろ完了の見込み。{})",
            rough(secs),
            clock(t.now_unix + secs),
            source.label()
        ),
        Outlook::Overdue { expected, source } => format!(
            "見込み({}、{})を {} 超過",
            rough(expected),
            source.label(),
            rough(t.elapsed - expected)
        ),
        Outlook::Unknown => "残り: 見込み不明".to_string(),
    });
    if t.silent_secs >= SILENT_FROM_SECS {
        parts.push(format!("出力なし {}", rough(t.silent_secs)));
    }
    if let Some(l) = &t.last_line {
        parts.push(format!("最新: {l}"));
    }
    format!("{PREFIX} {}: {}", t.label, parts.join(" / "))
}

/// 完了の 1 行。
pub fn done_line(label: &str, code: i32, elapsed: u64) -> String {
    format!(
        "{PREFIX} {label}: 完了(終了コード {code}) / 所要 {}",
        exact(elapsed)
    )
}

/// unix 秒の、JST の `HH:MM`。
fn clock(unix: u64) -> String {
    civil_time::jst_datetime(unix)[11..16].to_string()
}

/// 履歴に足す 1 行(JSON Lines)。
pub fn history_line(now_unix: u64, label: &str, secs: u64) -> String {
    serde_json::json!({ "ts": now_unix, "label": label, "secs": secs }).to_string()
}

/// 履歴(JSON Lines)から、同じ名前の直近の所要時間の中央値を取る。壊れた行は読み飛ばす。
pub fn history_median(history: &str, label: &str) -> Option<u64> {
    let mut secs: Vec<u64> = history
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("label").and_then(Value::as_str) == Some(label))
        .filter_map(|v| v.get("secs").and_then(Value::as_u64))
        .collect();
    let from = secs.len().saturating_sub(HISTORY_WINDOW);
    let recent = &mut secs[from..];
    if recent.is_empty() {
        return None;
    }
    recent.sort_unstable();
    Some(recent[recent.len() / 2])
}

/// 背景に出した直後に注入する文(PostToolUse の `additionalContext`)。
pub const REMINDER: &str = "処理を背景に出しました。完了までの見込みが 1 分を超えるなら、続けて `Monitor` に \
`bg-watch <この結果に出た出力ファイルのパス> --label '<処理の名前>' --expect <見込みの秒数>` を渡し、\
届いた 1 分ごとの行を本人に 1 行で伝えてください(docs/agents/bg-watch.md)。1 分未満なら不要です。";

/// PostToolUse の規則(`hook-router` が呼ぶ)。Claude Code の Bash が `run_in_background` で
/// 呼ばれたときに、`bg-watch` の監視を付けるよう 1 回知らせる。拒否はしない(処理の長さは、
/// 実行前に分からない)。`Monitor` は Claude Code の道具なので、ほかのエージェントには出さない。
pub fn hook(agent: agent_session::Agent, raw: &str) -> Option<agent_session::Outcome> {
    if agent != agent_session::Agent::Claude {
        return None;
    }
    let v: Value = serde_json::from_str(raw).ok()?;
    let background = v.get("tool_name").and_then(Value::as_str) == Some("Bash")
        && v.pointer("/tool_input/run_in_background")
            .and_then(Value::as_bool)
            == Some(true);
    background.then(|| agent_session::Outcome::Context(REMINDER.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash_call(background: Option<bool>) -> String {
        let mut input = serde_json::json!({ "command": "cargo test --workspace" });
        if let Some(b) = background {
            input["run_in_background"] = Value::Bool(b);
        }
        serde_json::json!({ "tool_name": "Bash", "tool_input": input }).to_string()
    }

    #[test]
    fn hook_reminds_only_after_a_background_bash_call_of_claude() {
        use agent_session::{Agent, Outcome};
        assert_eq!(
            hook(Agent::Claude, &bash_call(Some(true))),
            Some(Outcome::Context(REMINDER.to_string()))
        );
        assert_eq!(hook(Agent::Claude, &bash_call(Some(false))), None);
        assert_eq!(hook(Agent::Claude, &bash_call(None)), None);
        assert_eq!(hook(Agent::Codex, &bash_call(Some(true))), None);
        let monitor =
            r#"{"tool_name":"Monitor","tool_input":{"command":"x","run_in_background":true}}"#;
        assert_eq!(hook(Agent::Claude, monitor), None);
        assert_eq!(hook(Agent::Claude, "not json"), None);
    }

    #[test]
    fn exit_code_reads_the_trailer_only_at_the_end() {
        assert_eq!(exit_code("start\ndone\n\n[exited with code 0]\n"), Some(0));
        assert_eq!(exit_code("before\n\n[exited with code 3]\n"), Some(3));
        assert_eq!(exit_code("[exited with code 0]\nmore output\n"), None);
        assert_eq!(exit_code("still running\n"), None);
        assert_eq!(exit_code(""), None);
    }

    #[test]
    fn last_line_skips_the_trailer_and_blank_lines() {
        assert_eq!(
            last_line("a\nb\n\n[exited with code 0]\n").as_deref(),
            Some("b")
        );
        assert_eq!(last_line("a\n  b  \n\n").as_deref(), Some("b"));
        assert_eq!(last_line("[exited with code 0]\n"), None);
        let long = "x".repeat(200);
        let cut = last_line(&long).unwrap();
        assert_eq!(cut.chars().count(), LAST_LINE_MAX_CHARS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn progress_reads_the_last_n_of_m() {
        assert_eq!(progress("[1/7] a\n[3/7] b\n"), Some((3, 7)));
        assert_eq!(progress("Building 412/980 crates"), Some((412, 980)));
        assert_eq!(
            progress("progress: 報告済み 7/12 件、経過 180 秒"),
            Some((7, 12))
        );
        assert_eq!(progress("0/20\n"), Some((0, 20)));
    }

    #[test]
    fn progress_ignores_paths_dates_and_fractions() {
        assert_eq!(progress("/tmp/claude-1000/tasks/1/2/x"), None);
        assert_eq!(progress("https://example.invalid/pull/3/4"), None);
        assert_eq!(progress("2026/12/08"), None);
        assert_eq!(progress("12/08 に実測"), None);
        assert_eq!(progress("ratio 1/2.5"), None);
        assert_eq!(progress("9/3"), None);
        assert_eq!(progress("1/1"), None);
        assert_eq!(progress("v1/2"), None);
        assert_eq!(progress("no numbers here"), None);
    }

    #[test]
    fn progress_ignores_the_trailer() {
        assert_eq!(progress("5/10\n\n[exited with code 0]\n"), Some((5, 10)));
    }

    #[test]
    fn outlook_prefers_progress_then_expect_then_history() {
        assert_eq!(
            outlook(180, Some((3, 9)), Some(1000), Some(2000)),
            Outlook::Remaining {
                secs: 360,
                source: Source::Progress
            }
        );
        assert_eq!(
            outlook(180, Some((0, 9)), Some(300), Some(2000)),
            Outlook::Remaining {
                secs: 120,
                source: Source::Expect
            }
        );
        assert_eq!(
            outlook(180, None, None, Some(600)),
            Outlook::Remaining {
                secs: 420,
                source: Source::History
            }
        );
        assert_eq!(outlook(180, None, None, None), Outlook::Unknown);
    }

    #[test]
    fn outlook_reports_overdue_instead_of_a_negative_remainder() {
        assert_eq!(
            outlook(400, None, Some(300), None),
            Outlook::Overdue {
                expected: 300,
                source: Source::Expect
            }
        );
        assert_eq!(
            outlook(90, Some((9, 9)), None, None),
            Outlook::Remaining {
                secs: 0,
                source: Source::Progress
            }
        );
    }

    #[test]
    fn durations_are_written_at_two_precisions() {
        assert_eq!(rough(45), "45 秒");
        assert_eq!(rough(60), "1 分");
        assert_eq!(rough(209), "3 分");
        assert_eq!(rough(3725), "1 時間 2 分");
        assert_eq!(exact(45), "45 秒");
        assert_eq!(exact(432), "7 分 12 秒");
        assert_eq!(exact(3725), "1 時間 2 分 5 秒");
    }

    fn tick(outlook: Outlook) -> Tick<'static> {
        Tick {
            label: "cargo test",
            elapsed: 180,
            progress: None,
            outlook,
            // 2026-12-08T05:28:00Z = 14:28 JST
            now_unix: 1_796_707_680,
            silent_secs: 0,
            last_line: None,
        }
    }

    #[test]
    fn tick_line_with_progress_and_completion_time() {
        let t = Tick {
            progress: Some((412, 980)),
            last_line: Some("test foo::bar ... ok".to_string()),
            ..tick(Outlook::Remaining {
                secs: 240,
                source: Source::Progress,
            })
        };
        assert_eq!(
            tick_line(&t),
            "[bg-watch] cargo test: 経過 3 分 / 進み 412/980 (42%) / \
             残り 約 4 分(14:32 ごろ完了の見込み。進み具合からの外挿) / 最新: test foo::bar ... ok"
        );
    }

    #[test]
    fn tick_line_says_unknown_rather_than_guessing() {
        assert_eq!(
            tick_line(&tick(Outlook::Unknown)),
            "[bg-watch] cargo test: 経過 3 分 / 残り: 見込み不明"
        );
    }

    #[test]
    fn tick_line_reports_overdue_and_silence() {
        let t = Tick {
            elapsed: 420,
            silent_secs: 180,
            ..tick(Outlook::Overdue {
                expected: 300,
                source: Source::Expect,
            })
        };
        assert_eq!(
            tick_line(&t),
            "[bg-watch] cargo test: 経過 7 分 / 見込み(5 分、開始時の見積もり)を 2 分 超過 / 出力なし 3 分"
        );
        let quiet = Tick {
            silent_secs: 60,
            ..tick(Outlook::Unknown)
        };
        assert!(!tick_line(&quiet).contains("出力なし"));
    }

    #[test]
    fn done_line_has_the_exit_code_and_the_exact_duration() {
        assert_eq!(
            done_line("nix build", 1, 432),
            "[bg-watch] nix build: 完了(終了コード 1) / 所要 7 分 12 秒"
        );
    }

    #[test]
    fn history_median_uses_the_recent_runs_of_the_same_label() {
        let mut h = String::new();
        for (label, secs) in [("a", 100), ("b", 9), ("a", 300), ("a", 200)] {
            h.push_str(&history_line(1, label, secs));
            h.push('\n');
        }
        h.push_str("broken line\n");
        assert_eq!(history_median(&h, "a"), Some(200));
        assert_eq!(history_median(&h, "b"), Some(9));
        assert_eq!(history_median(&h, "c"), None);
        // 直近 10 件だけを見る。古い 1 件(10000 秒)は中央値に効かない。
        let mut old = history_line(1, "a", 10_000) + "\n";
        for _ in 0..10 {
            old.push_str(&history_line(1, "a", 50));
            old.push('\n');
        }
        assert_eq!(history_median(&old, "a"), Some(50));
    }
}
