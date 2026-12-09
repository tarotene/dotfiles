//! daily-desk-reminder の純関数部分(SessionStart hook、docs/agents/my-desk.md)。
//!
//! 前回の机から、ハブが宣言した間隔の日数がたったセッションで、そのことを `additionalContext` で注入する。
//! 実施済みの印は `~/.local/state/claude/desk/<JST の日付>` の空ファイル 1 つだけで、
//! 机の完了を示す台帳ではない(`my-desk` スキルが完了時に作る)。ハブ(手順の正本を持つ
//! private リポジトリ)が未設定の機体では発火しない。I/O は main.rs だけが行う。
//!
//! 間隔は、机のハブの [`INTERVAL_CONF`](`[reminder] interval_days`)が 1 か所で宣言する。ファイルが無い
//! ハブは 1(毎日)。机を毎日開くか、週 1 回にするかは、ハブ(側ごとのリポジトリ)が決め、この道具は側に依らない。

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

/// 間隔の宣言(TOML)から `[reminder] interval_days` を読む。1 以上の整数でなければ `Err`(理由の 1 行)。
pub fn parse_interval(text: &str) -> Result<u32, String> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("TOML として読めない: {}", e.message()))?;
    let value = table
        .get("reminder")
        .and_then(|r| r.get("interval_days"))
        .ok_or("`[reminder] interval_days` が無い")?;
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
pub fn build_context(today: &str, last: Option<&str>) -> String {
    let head = match last.and_then(|l| days_since(today, l).map(|d| (l, d))) {
        Some((last, days)) => {
            format!("前回の机({last})から {days} 日たちました(今日は JST {today})。")
        }
        None => format!("机の実施済みの記録がありません(前回の机: なし。今日は JST {today})。"),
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
        let c = build_context("2026-10-29", Some("2026-10-22"));
        assert!(c.contains("JST 2026-10-29)"), "{c}");
        assert!(c.contains("前回の机(2026-10-22)から 7 日たちました"), "{c}");
        assert!(c.contains("`my-desk`"));
        assert!(!c.contains('\n'), "注入文は 1 行: {c}");
        // 毎日の机を前提にした語は使わない(間隔はハブが決める)。
        for word in ["今日の朝の机", "朝の", "その日に"] {
            assert!(!c.contains(word), "{word}: {c}");
        }
        let none = build_context("2026-10-23", None);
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
        for broken in [
            "",
            "[reminder]\n",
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
}
