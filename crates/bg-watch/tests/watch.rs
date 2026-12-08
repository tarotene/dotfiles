//! 実行ファイルを、短い間隔で実際に回す(途中の行 → 完了の行 → 終了、履歴への記録)。

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

fn bg_watch(home: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bg-watch"));
    c.env("HOME", home)
        .env_remove("XDG_STATE_HOME")
        .stdout(Stdio::piped());
    c
}

#[test]
fn emits_ticks_then_the_done_line_and_records_the_duration() {
    let home = tempfile::tempdir().unwrap();
    let out = home.path().join("task.output");
    std::fs::write(&out, "[3/10] building\n").unwrap();

    let child = bg_watch(home.path())
        .args([out.to_str().unwrap(), "--label", "demo", "--interval", "1"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    let mut f = std::fs::OpenOptions::new().append(true).open(&out).unwrap();
    writeln!(f, "[10/10] done\n\n[exited with code 0]").unwrap();
    drop(f);

    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(lines.len() >= 2, "{stdout}");
    assert!(
        lines[0].starts_with("[bg-watch] demo: 経過 ") && lines[0].contains("進み 3/10 (30%)"),
        "{stdout}"
    );
    assert!(lines[0].contains("最新: [3/10] building"), "{stdout}");
    assert!(
        lines
            .last()
            .unwrap()
            .starts_with("[bg-watch] demo: 完了(終了コード 0) / 所要 "),
        "{stdout}"
    );

    let history = std::fs::read_to_string(
        home.path()
            .join(".local/state/claude/bg-watch/durations.jsonl"),
    )
    .unwrap();
    assert!(bg_watch::history_median(&history, "demo").is_some());
}

#[test]
fn a_failed_task_is_reported_but_not_recorded() {
    let home = tempfile::tempdir().unwrap();
    let out = home.path().join("task.output");
    std::fs::write(&out, "before\n\n[exited with code 3]\n").unwrap();

    let output = bg_watch(home.path())
        .args([out.to_str().unwrap(), "--label", "demo", "--interval", "1"])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.starts_with("[bg-watch] demo: 完了(終了コード 3) / 所要 "));
    assert!(!home.path().join(".local/state/claude/bg-watch").exists());
}

#[test]
fn a_missing_output_file_ends_at_once_with_a_message() {
    let home = tempfile::tempdir().unwrap();
    let output = bg_watch(home.path())
        .args(["/nonexistent/task.output", "--label", "demo"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("出力ファイルを読めません"));
}
