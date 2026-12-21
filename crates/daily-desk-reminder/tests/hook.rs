//! daily-desk-reminder の統合テスト: 偽のハブと印のディレクトリを tempdir に作り、実バイナリを走らせる。

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

/// person-state リポジトリ(`desk-hub` が指す)。`with_desk` が偽なら机の正本を置かない。
fn fake_hub(root: &Path, with_desk: bool) {
    std::fs::create_dir_all(root).unwrap();
    if with_desk {
        let daily = root.join("state/reviews/daily");
        std::fs::create_dir_all(&daily).unwrap();
        std::fs::write(daily.join("desk.md"), "x").unwrap();
    }
}

fn run(hub: Option<&Path>, state: &Path) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_daily-desk-reminder"));
    cmd.env_clear()
        .env("DESK_STATE_DIR", state)
        .env("HOME", state)
        .stdin(Stdio::null());
    if let Some(h) = hub {
        cmd.env("DESK_HUB", h);
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success());
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn injects_until_the_mark_exists() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    let state = dir.path().join("state");
    fake_hub(&hub, true);
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("2000-01-01"), "").unwrap();

    let (out, _) = run(Some(&hub), &state);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(ctx.contains("前回の机(2000-01-01)から "), "{ctx}");
    assert!(ctx.contains("`my-desk`"));
    assert!(!ctx.contains('\n'), "注入文は 1 行: {ctx}");

    // 本日の日付を、注入文から取り出して印を作ると、次は無音になる。
    let today = ctx
        .split("JST ")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap()
        .to_string();
    std::fs::write(state.join(&today), "").unwrap();
    let (out, _) = run(Some(&hub), &state);
    assert_eq!(out, "");
}

/// 会社の機体を想定: `desk-hub` だけがある(会社の person-state リポジトリ)。机の正本の場所は
/// 個人と同じ(`state/reviews/daily/desk.md`)。
#[test]
fn injects_on_a_machine_that_only_has_desk_hub() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("company-hub");
    let state = dir.path().join("state");
    std::fs::create_dir_all(hub.join("state/reviews/daily")).unwrap();
    std::fs::write(hub.join("state/reviews/daily/desk.md"), "x").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_daily-desk-reminder"))
        .env_clear()
        .env("DESK_STATE_DIR", &state)
        .env("HOME", &state)
        .env("DESK_HUB", &hub)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(ctx.contains("`my-desk`"), "{ctx}");
}

#[test]
fn silent_without_a_hub() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let (out, err) = run(None, &state);
    assert_eq!(out, "");
    assert_eq!(err, "");
}

#[test]
fn warns_once_when_the_procedure_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    fake_hub(&hub, false);
    let (out, err) = run(Some(&hub), &dir.path().join("state"));
    assert_eq!(out, "");
    assert!(err.contains("desk.md"), "{err}");
}

/// 今日(JST)から `days` 日前の日付名。
fn days_ago(days: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let today = civil_time::parse_day(&daily_desk_reminder::jst_date(now)).unwrap();
    civil_time::format_date(today - days)
}

/// 机のハブと、前回の机の印(`last_days_ago` 日前)を作り、hook を 1 回走らせる。`conf` は間隔の宣言の中身(無ければ置かない)。
fn run_with(conf: Option<&str>, last_days_ago: i64) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    let state = dir.path().join("state");
    fake_hub(&hub, true);
    if let Some(text) = conf {
        std::fs::write(hub.join("state/reviews/daily/desk.toml"), text).unwrap();
    }
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join(days_ago(last_days_ago)), "").unwrap();
    run(Some(&hub), &state)
}

const WEEKLY: &str = "[reminder]\ninterval_days = 7\n";

/// 間隔を宣言したハブ(週 1 回の机): 前回の机から 6 日は黙り、7 日で 1 行出る。
#[test]
fn a_declared_interval_keeps_silent_until_it_has_passed() {
    let (out, err) = run_with(Some(WEEKLY), 6);
    assert_eq!(out, "");
    assert_eq!(err, "");

    let (out, err) = run_with(Some(WEEKLY), 7);
    assert_eq!(err, "");
    let v: Value = serde_json::from_str(&out).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(ctx.contains("から 7 日たちました"), "{ctx}");
    assert!(ctx.contains(&format!("前回の机({})", days_ago(7))), "{ctx}");
}

/// 間隔を宣言していないハブ(会社の机など)は、これまでどおり毎日: 前日の印でも出る。
#[test]
fn a_hub_without_a_declaration_reminds_every_day() {
    let (out, err) = run_with(None, 1);
    assert_eq!(err, "");
    assert!(out.contains("から 1 日たちました"), "{out}");
}

/// 印が 1 つも無いときは、間隔を宣言していても出る。
#[test]
fn no_mark_at_all_reminds_whatever_the_interval() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    let state = dir.path().join("state");
    fake_hub(&hub, true);
    std::fs::write(hub.join("state/reviews/daily/desk.toml"), WEEKLY).unwrap();
    let (out, err) = run(Some(&hub), &state);
    assert_eq!(err, "");
    assert!(out.contains("前回の机: なし"), "{out}");
}

/// 壊れた宣言は、間隔 1 日として扱い、標準エラーに 1 行だけ出す(催促が止まる方に倒さない)。
#[test]
fn a_broken_declaration_is_treated_as_daily_and_warns_in_one_line() {
    for broken in [
        "[reminder]\ninterval_days = 0\n",
        "[reminder]\ninterval_days = \"7\"\n",
        "not toml [",
    ] {
        let (out, err) = run_with(Some(broken), 1);
        assert!(out.contains("から 1 日たちました"), "{broken:?}: {out}");
        assert_eq!(err.lines().count(), 1, "{broken:?}: {err}");
        assert!(err.contains("desk.toml"), "{broken:?}: {err}");
        assert!(err.contains("間隔を 1 日として扱う"), "{broken:?}: {err}");
    }
}

/// `--today` を付けて呼ぶ(標準入力は読まない)。
fn run_today(hub: Option<&Path>, state: &Path) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_daily-desk-reminder"));
    cmd.arg("--today")
        .env_clear()
        .env("DESK_STATE_DIR", state)
        .env("HOME", state)
        .stdin(Stdio::null());
    if let Some(h) = hub {
        cmd.env("DESK_HUB", h);
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success());
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// `--today` は、ハブが宣言した区切りで数えた机の日付を 1 行だけ出す(印の名前に使う)。
#[test]
fn today_prints_the_desk_date_by_the_declared_start() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    let state = dir.path().join("state");
    fake_hub(&hub, true);
    std::fs::write(
        hub.join("state/reviews/daily/desk.toml"),
        "[reminder]\ninterval_days = 1\nday_starts_at = \"05:00\"\n",
    )
    .unwrap();
    let before = daily_desk_reminder::desk_date(now(), 300);
    let (out, err) = run_today(Some(&hub), &state);
    let after = daily_desk_reminder::desk_date(now(), 300);
    assert_eq!(err, "");
    assert_eq!(out.lines().count(), 1, "{out}");
    let day = out.trim_end();
    assert!(day == before || day == after, "{day} / {before}");
}

/// ハブが無い機体の `--today` は暦日(区切りの宣言を読めない)。何も注入しない。
#[test]
fn today_without_a_hub_is_the_civil_day() {
    let dir = tempfile::tempdir().unwrap();
    let before = daily_desk_reminder::jst_date(now());
    let (out, err) = run_today(None, &dir.path().join("state"));
    let after = daily_desk_reminder::jst_date(now());
    assert_eq!(err, "");
    let day = out.trim_end();
    assert!(day == before || day == after, "{day} / {before}");
}

/// 区切りを宣言したハブでは、今日の印は区切りで数えた日付で、その印があれば無音になる。
#[test]
fn a_declared_start_names_the_mark_by_the_desk_date() {
    let dir = tempfile::tempdir().unwrap();
    let hub = dir.path().join("hub");
    let state = dir.path().join("state");
    fake_hub(&hub, true);
    std::fs::write(
        hub.join("state/reviews/daily/desk.toml"),
        "[reminder]\nday_starts_at = \"05:00\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("2000-01-01"), "").unwrap();
    let (out, err) = run(Some(&hub), &state);
    assert_eq!(err, "");
    assert!(out.contains("05:00 区切りで JST "), "{out}");

    let (today, _) = run_today(Some(&hub), &state);
    std::fs::write(state.join(today.trim_end()), "").unwrap();
    let (out, _) = run(Some(&hub), &state);
    assert_eq!(out, "");
}

/// 壊れた区切りは暦日として扱い、1 行だけ知らせる。TOML として読めないときは、間隔の側の 1 行だけ。
#[test]
fn a_broken_day_start_warns_in_one_line() {
    let (out, err) = run_with(Some("[reminder]\nday_starts_at = \"25:00\"\n"), 1);
    assert!(out.contains("から 1 日たちました"), "{out}");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("区切りを 00:00 として扱う"), "{err}");
}
