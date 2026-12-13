use anyhow::{bail, Result};

// 地方時(TZ のデータベース)の変換は rustix に安全な包みがないので、この 2 つの関数だけが unsafe の許可を持つ(#1929)。
#[allow(unsafe_code)]
fn local_tm(timestamp: i64) -> Result<libc::tm> {
    let stamp = timestamp as libc::time_t;
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: both pointers are valid and localtime_r initializes on success.
    if unsafe { libc::localtime_r(&stamp, out.as_mut_ptr()) }.is_null() {
        bail!("timestamp outside local calendar range");
    }
    Ok(unsafe { out.assume_init() })
}

pub fn local_day(timestamp: i64) -> Result<String> {
    let tm = local_tm(timestamp)?;
    Ok(format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    ))
}

#[allow(unsafe_code)]
pub fn calendar_start(timestamp: i64, offset_days: i64) -> Result<i64> {
    let mut tm = local_tm(timestamp)?;
    tm.tm_hour = 0;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_mday += i32::try_from(offset_days)?;
    tm.tm_isdst = -1;
    // SAFETY: tm is initialized. mktime normalizes day offsets using local DST.
    let result = unsafe { libc::mktime(&mut tm) };
    if result == -1 {
        bail!("calendar day outside supported range");
    }
    Ok(result as i64)
}

pub fn parse_timestamp(value: &str) -> Option<i64> {
    let b = value.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    fn number(b: &[u8]) -> Option<i32> {
        b.iter().try_fold(0, |n, c| {
            c.is_ascii_digit().then(|| n * 10 + i32::from(c - b'0'))
        })
    }
    let year = number(&b[0..4])?;
    let month = number(&b[5..7])?;
    let day = number(&b[8..10])?;
    let hour = number(&b[11..13])?;
    let minute = number(&b[14..16])?;
    let second = number(&b[17..19])?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut pos = 19;
    if b.get(pos) == Some(&b'.') {
        pos += 1;
        let first = pos;
        while b.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if first == pos {
            return None;
        }
    }
    let offset = if b.get(pos) == Some(&b'Z') && pos + 1 == b.len() {
        0
    } else if matches!(b.get(pos), Some(b'+' | b'-')) && b.len() == pos + 6 && b[pos + 3] == b':' {
        let h = number(&b[pos + 1..pos + 3])?;
        let m = number(&b[pos + 4..])?;
        if h > 23 || m > 59 {
            return None;
        }
        (h * 3600 + m * 60) * if b[pos] == b'+' { 1 } else { -1 }
    } else {
        return None;
    };
    // 存在しない日(2 月 30 日など)は弾く。旧版は timegm の正規化で月日が動いたことで弾いていた。
    if day > days_in_month(year, month) {
        return None;
    }
    let stamp = days_from_civil(i64::from(year), i64::from(month), i64::from(day)) * 86_400
        + i64::from(hour) * 3_600
        + i64::from(minute) * 60
        + i64::from(second);
    Some(stamp - i64::from(offset))
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 1970-01-01 からの日数(先発グレゴリオ暦)。Howard Hinnant, "chrono-Compatible Low-Level Date Algorithms" の
/// days_from_civil(<https://howardhinnant.github.io/date_algorithms.html#days_from_civil>)。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod utc_tests {
    use super::parse_timestamp;

    // 期待値は Python の calendar.timegm(旧版が使っていた libc の timegm と同じ UTC の暦)で求めた。
    #[test]
    fn utc_seconds_match_timegm() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("2000-02-29T12:00:00Z"), Some(951_825_600));
        assert_eq!(parse_timestamp("2026-12-13T04:25:00Z"), Some(1_797_135_900));
        assert_eq!(parse_timestamp("1969-12-31T23:59:59Z"), Some(-1));
        assert_eq!(
            parse_timestamp("2400-12-31T23:59:59Z"),
            Some(13_601_087_999)
        );
        assert_eq!(
            parse_timestamp("2026-12-13T13:25:00+09:00"),
            Some(1_797_135_900)
        );
    }

    #[test]
    fn nonexistent_days_are_rejected() {
        assert_eq!(parse_timestamp("2026-02-29T00:00:00Z"), None);
        assert_eq!(parse_timestamp("2100-02-29T00:00:00Z"), None);
        assert_eq!(parse_timestamp("2026-04-31T00:00:00Z"), None);
        assert!(parse_timestamp("2024-02-29T00:00:00Z").is_some());
    }
}
