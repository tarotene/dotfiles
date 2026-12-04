//! Old and canonical executables share code, stdio, exit status and state contracts.
use std::{
    io::Write,
    process::{Command, Stdio},
};
fn run(bin: &str, home: &std::path::Path) -> std::process::Output {
    let mut child = Command::new(bin)
        .args(["/nonexistent/agent-naming-fixture"])
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("CLAUDE_PROJECT_DIR", home)
        .env_remove("HERDR_SOCKET_PATH")
        .env_remove("HERDR_PANE_ID")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // 子が標準入力を読まずに終わると、書き込みは Broken pipe になる。入力は任意なので、失敗を無視する(F61。まれに赤になった)。
    let _ = child.stdin.take().unwrap().write_all(b"{}\n");
    child.wait_with_output().unwrap()
}
#[test]
fn compatibility_entry_preserves_exit_and_output() {
    let home = tempfile::tempdir().unwrap();
    let canonical = run(env!("CARGO_BIN_EXE_git-checkout-sync"), home.path());
    let old = run(env!("CARGO_BIN_EXE_git-checkout-freshness"), home.path());
    assert_eq!(old.status.code(), canonical.status.code());
    assert_eq!(old.stdout, canonical.stdout);
    assert_eq!(old.stderr, canonical.stderr);
}
