//! daily-desk-reminder の純関数部分(SessionStart hook、docs/agents/my-desk.md)。
//!
//! 前回の机から、ハブが宣言した間隔の日数がたったセッションで、そのことを `additionalContext` で注入する。
//! 実施済みの印は `~/.local/state/claude/desk/<JST の日付>` の空ファイル 1 つだけで、
//! 机の完了を示す台帳ではない(`my-desk` スキルが完了時に作る)。ハブ(手順の正本を持つ
//! private リポジトリ)が未設定の機体では発火しない。I/O は main.rs だけが行う。
//!
//! 間隔は、机のハブの [`INTERVAL_CONF`](`[reminder] interval_days`)が 1 か所で宣言する。ファイルが無い
//! ハブは 1(毎日)。机を毎日開くか、週 1 回にするかは、ハブ(側ごとのリポジトリ)が決め、この道具は側に依らない。
//!
//! 「今日」の区切りの時刻も、同じファイルの `[reminder] day_starts_at`(`"HH:MM"`、JST)が宣言する。
//! 宣言が無ければ 00:00(暦日)。05:00 と宣言したハブでは、01:00 の起動を前の日の続きとして数える。
//! 印の名前も、この区切りで数えた日付にする(`--today` が出す。机の手順が `date` で別に計算しない)。

use std::ffi::OsString;
use std::path::PathBuf;

/// 印を置くディレクトリ。`DESK_STATE_DIR` > `$XDG_STATE_HOME/claude/desk` >
/// `$HOME/.local/state/claude/desk`。
pub fn state_dir(env_override: Option<OsString>, state_base: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = env_override.filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(p));
    }
    state_base.map(|b| b.join("claude/desk"))
}

/// unix 秒を JST(UTC+9)の `YYYY-MM-DD` にする。暦の計算は `civil-time` が持つ。
pub use civil_time::jst_date;

/// `YYYY-MM-DD` の形(数字 4-2-2)か。印のファイル名だけを数える。
pub fn is_date_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// 印のファイル名のうち、最新の日付。
pub fn latest_date<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    names
        .into_iter()
        .filter(|n| is_date_name(n))
        .max()
        .map(str::to_string)
}

/// 催促の間隔の宣言の、机のハブからの相対パス(机の正本 `desk.md` の隣)。
pub const INTERVAL_CONF: &str = "state/reviews/daily/desk.toml";

/// 宣言が無いときの間隔(日)。毎日。
pub const DEFAULT_INTERVAL_DAYS: u32 = 1;

/// 間隔の宣言(TOML)から `[reminder] interval_days` を読む。欄が無ければ既定の間隔(同じファイルが
/// 区切りの時刻だけを宣言することがある)。1 以上の整数でなければ `Err`(理由の 1 行)。
pub fn parse_interval(text: &str) -> Result<u32, String> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("TOML として読めない: {}", e.message()))?;
    if table.contains_key("interval_days") {
        return Err("`interval_days` が `[reminder]` の外にある".into());
    }
    let Some(value) = table.get("reminder").and_then(|r| r.get("interval_days")) else {
        return Ok(DEFAULT_INTERVAL_DAYS);
    };
    let days = value.as_integer().ok_or("`interval_days` が整数でない")?;
    u32::try_from(days)
        .ok()
        .filter(|d| *d >= 1)
        .ok_or_else(|| format!("`interval_days` は 1 以上の整数にする(今は {days})"))
}

/// 間隔(日)と、宣言が壊れていたときの警告。宣言のファイルが無い(`None`)なら既定の間隔で、警告は無い。
/// 壊れた宣言は、既定の間隔として扱う(催促が止まるより、毎日出る方に倒す)。
pub fn interval_days(conf: Option<&str>) -> (u32, Option<String>) {
    match conf.map(parse_interval) {
        None => (DEFAULT_INTERVAL_DAYS, None),
        Some(Ok(days)) => (days, None),
        Some(Err(why)) => (DEFAULT_INTERVAL_DAYS, Some(why)),
    }
}

/// 区切りの宣言が無いときの、日の始まり(JST の 0 時からの分)。暦日。
pub const DEFAULT_DAY_START_MIN: u32 = 0;

/// 区切りの宣言(TOML)から `[reminder] day_starts_at` を読み、JST の 0 時からの分にする。
/// 欄が無ければ `Ok(None)`。`"HH:MM"`(00:00〜23:59)でなければ `Err`(理由の 1 行)。
pub fn parse_day_start(text: &str) -> Result<Option<u32>, String> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("TOML として読めない: {}", e.message()))?;
    if table.contains_key("day_starts_at") {
        return Err("`day_starts_at` が `[reminder]` の外にある".into());
    }
    let Some(value) = table.get("reminder").and_then(|r| r.get("day_starts_at")) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .ok_or("`day_starts_at` が文字列でない(\"HH:MM\" で書く)")?;
    let bad = || format!("`day_starts_at` は \"HH:MM\"(00:00〜23:59)で書く(今は {text:?})");
    let (h, m) = text.split_once(':').ok_or_else(bad)?;
    if h.len() != 2 || m.len() != 2 {
        return Err(bad());
    }
    let h: u32 = h.parse().map_err(|_| bad())?;
    let m: u32 = m.parse().map_err(|_| bad())?;
    if h > 23 || m > 59 {
        return Err(bad());
    }
    Ok(Some(h * 60 + m))
}

/// 日の始まり(分)と、宣言が壊れていたときの警告。ファイルか欄が無ければ暦日で、警告は無い。
/// 壊れた宣言は暦日として扱う(`interval_days` と同じ縮退)。
pub fn day_start_min(conf: Option<&str>) -> (u32, Option<String>) {
    match conf.map(parse_day_start) {
        None | Some(Ok(None)) => (DEFAULT_DAY_START_MIN, None),
        Some(Ok(Some(min))) => (min, None),
        Some(Err(why)) => (DEFAULT_DAY_START_MIN, Some(why)),
    }
}

/// 机の日付: unix 秒から日の始まり(`start_min` 分)を引いた時刻の、JST の日付。
/// 05:00 区切り(300)なら、JST の 01:00 は前の日で、05:00 ちょうどから当日。
pub fn desk_date(unix_secs: u64, start_min: u32) -> String {
    jst_date(unix_secs.saturating_sub(u64::from(start_min) * 60))
}

/// 前回の机(`last`)から今日(`today`)までの日数。どちらかが日付として読めなければ `None`。
pub fn days_since(today: &str, last: &str) -> Option<i64> {
    Some(civil_time::parse_day(today)? - civil_time::parse_day(last)?)
}

/// 注入するか。印が 1 つも無い(`last` が `None`)か、前回の机から `interval` 日以上たっていれば注入する。
/// 日数を数えられないとき(印の名前が暦に無い日付など)も、注入する側に倒す。
pub fn is_due(today: &str, last: Option<&str>, interval: u32) -> bool {
    match last.map(|l| days_since(today, l)) {
        None | Some(None) => true,
        Some(Some(days)) => days >= i64::from(interval),
    }
}

/// 注入文(1 行)。本人が望むときにだけ `my-desk` を実行させる(自動では走らせない)。
/// 区切り(`start_min`)を宣言したハブでは、日付が暦日とずれうるので、区切りの時刻を添える。
pub fn build_context(today: &str, last: Option<&str>, start_min: u32) -> String {
    let day = if start_min == DEFAULT_DAY_START_MIN {
        format!("JST {today}")
    } else {
        format!(
            "{:02}:{:02} 区切りで JST {today}",
            start_min / 60,
            start_min % 60
        )
    };
    let head = match last.and_then(|l| days_since(today, l).map(|d| (l, d))) {
        Some((last, days)) => {
            format!("前回の机({last})から {days} 日たちました(今日は {day})。")
        }
        None => format!("机の実施済みの記録がありません(前回の机: なし。今日は {day})。"),
    };
    format!(
        "{head}`my-desk` スキルで机を開くかを、本人に一言で提案し、本人が望むときにだけ実行してください。\
         このセッションの依頼を先に進めてかまいません。最後の段まで終えると、実施済みの印が作られ、この注入は止まります。"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_dir_precedence() {
        let s = |x: &str| Some(OsString::from(x));
        let b = || Some(PathBuf::from("/x"));
        assert_eq!(state_dir(s("/o"), b()), Some("/o".into()));
        assert_eq!(state_dir(None, b()), Some("/x/claude/desk".into()));
        assert_eq!(state_dir(s(""), b()), Some("/x/claude/desk".into()));
        assert_eq!(state_dir(None, None), None);
    }

    #[test]
    fn jst_date_crosses_the_utc_boundary() {
        assert_eq!(jst_date(0), "1970-01-01");
        // 2026-10-22T15:00:00Z は JST では 2026-10-23 の 0 時。
        assert_eq!(jst_date(1_792_681_200), "2026-10-23");
        // その 1 秒前は、まだ JST でも 2026-10-22。
        assert_eq!(jst_date(1_792_681_199), "2026-10-22");
        // うるう日。2028-02-29T00:00:00Z。
        assert_eq!(jst_date(1_835_395_200), "2028-02-29");
    }

    #[test]
    fn date_names_only() {
        assert!(is_date_name("2026-10-23"));
        assert!(!is_date_name("2026-10-23.tmp"));
        assert!(!is_date_name("2026-1-23"));
        assert!(!is_date_name("abcd-ef-gh"));
        assert_eq!(
            latest_date(["2026-10-21", "x", "2026-10-22", "2026-10-22.bak"]),
            Some("2026-10-22".into())
        );
        assert_eq!(latest_date(["x"]), None);
    }

    #[test]
    fn context_is_one_line_naming_the_skill_the_dates_and_the_days() {
        let c = build_context("2026-10-29", Some("2026-10-22"), 0);
        assert!(c.contains("JST 2026-10-29)"), "{c}");
        assert!(c.contains("前回の机(2026-10-22)から 7 日たちました"), "{c}");
        assert!(c.contains("`my-desk`"));
        assert!(!c.contains('\n'), "注入文は 1 行: {c}");
        // 毎日の机を前提にした語は使わない(間隔はハブが決める)。
        for word in ["今日の朝の机", "朝の", "その日に"] {
            assert!(!c.contains(word), "{word}: {c}");
        }
        let none = build_context("2026-10-23", None, 0);
        assert!(none.contains("前回の机: なし"), "{none}");
        assert!(none.contains("JST 2026-10-23)"), "{none}");
    }

    #[test]
    fn interval_is_read_from_the_hub_declaration() {
        assert_eq!(parse_interval("[reminder]\ninterval_days = 7\n"), Ok(7));
        assert_eq!(
            parse_interval("# 注釈\n[reminder]\ninterval_days = 1\n"),
            Ok(1)
        );
        // 宣言が無い机(ファイルが無い)は毎日で、警告も無い。
        assert_eq!(interval_days(None), (1, None));
        assert_eq!(
            interval_days(Some("[reminder]\ninterval_days = 7\n")),
            (7, None)
        );
    }

    #[test]
    fn a_broken_declaration_falls_back_to_daily_with_a_warning() {
        // 欄が無いだけ(区切りの時刻だけの宣言など)は、壊れていない: 毎日で、警告も無い。
        for no_key in [
            "",
            "[reminder]\n",
            "[reminder]\nday_starts_at = \"05:00\"\n",
        ] {
            assert_eq!(interval_days(Some(no_key)), (1, None), "{no_key:?}");
        }
        for broken in [
            "[reminder]\ninterval_days = 0\n",
            "[reminder]\ninterval_days = -3\n",
            "[reminder]\ninterval_days = \"7\"\n",
            "[reminder]\ninterval_days = 7.5\n",
            "interval_days = 7\n",
            "[reminder\ninterval_days = 7\n",
        ] {
            assert!(parse_interval(broken).is_err(), "{broken:?}");
            let (days, warning) = interval_days(Some(broken));
            assert_eq!(days, DEFAULT_INTERVAL_DAYS, "{broken:?}");
            assert!(warning.is_some(), "{broken:?}");
        }
    }

    #[test]
    fn due_at_the_interval_and_not_a_day_before() {
        // 7 日の間隔: 6 日目は黙り、7 日目に出る。
        assert!(!is_due("2026-10-28", Some("2026-10-22"), 7));
        assert!(is_due("2026-10-29", Some("2026-10-22"), 7));
        assert!(is_due("2026-11-30", Some("2026-10-22"), 7));
        // 月をまたぐ。
        assert_eq!(days_since("2026-11-01", "2026-10-29"), Some(3));
        // 毎日の間隔: 前日の印なら出る。今日の印なら出ない。
        assert!(is_due("2026-10-23", Some("2026-10-22"), 1));
        assert!(!is_due("2026-10-23", Some("2026-10-23"), 1));
        // 印が 1 つも無い、または日数を数えられないときは出る。
        assert!(is_due("2026-10-23", None, 7));
        assert!(is_due("2026-10-23", Some("2026-02-30"), 7));
    }

    #[test]
    fn the_day_start_is_read_from_the_hub_declaration() {
        assert_eq!(
            parse_day_start("[reminder]\nday_starts_at = \"05:00\"\n"),
            Ok(Some(300))
        );
        assert_eq!(
            parse_day_start("[reminder]\nday_starts_at = \"23:59\"\n"),
            Ok(Some(1439))
        );
        // 欄が無い(間隔だけの宣言)は暦日で、警告も無い。
        assert_eq!(parse_day_start("[reminder]\ninterval_days = 1\n"), Ok(None));
        assert_eq!(day_start_min(None), (0, None));
        assert_eq!(
            day_start_min(Some("[reminder]\ninterval_days = 7\n")),
            (0, None)
        );
        assert_eq!(
            day_start_min(Some(
                "[reminder]\ninterval_days = 1\nday_starts_at = \"05:00\"\n"
            )),
            (300, None)
        );
    }

    #[test]
    fn a_broken_day_start_falls_back_to_the_civil_day_with_a_warning() {
        for broken in [
            "[reminder]\nday_starts_at = 5\n",
            "[reminder]\nday_starts_at = \"5:00\"\n",
            "[reminder]\nday_starts_at = \"24:00\"\n",
            "[reminder]\nday_starts_at = \"05:60\"\n",
            "[reminder]\nday_starts_at = \"0500\"\n",
            "[reminder]\nday_starts_at = \"aa:bb\"\n",
            "day_starts_at = \"05:00\"\n",
            "[reminder\nday_starts_at = \"05:00\"\n",
        ] {
            let (min, warning) = day_start_min(Some(broken));
            assert_eq!(min, DEFAULT_DAY_START_MIN, "{broken:?}");
            assert!(warning.is_some(), "{broken:?}");
        }
    }

    #[test]
    fn the_desk_date_moves_at_the_declared_start() {
        // 2026-12-17T16:00:00Z は JST 2026-12-18 の 01:00。05:00 区切りでは、まだ 12-17 の続き。
        let jst_0100 = 1_797_523_200;
        assert_eq!(jst_date(jst_0100), "2026-12-18");
        assert_eq!(desk_date(jst_0100, 300), "2026-12-17");
        assert_eq!(desk_date(jst_0100, 0), "2026-12-18");
        // JST 04:59:59 はまだ前の日で、05:00:00 から当日。
        let jst_0500 = jst_0100 + 4 * 3600;
        assert_eq!(desk_date(jst_0500 - 1, 300), "2026-12-17");
        assert_eq!(desk_date(jst_0500, 300), "2026-12-18");
    }

    #[test]
    fn the_context_names_a_declared_day_start() {
        let c = build_context("2026-12-17", Some("2026-12-16"), 300);
        assert!(c.contains("05:00 区切りで JST 2026-12-17)"), "{c}");
        assert!(!c.contains('\n'), "{c}");
    }
}
