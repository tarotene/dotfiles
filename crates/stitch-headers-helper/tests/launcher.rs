//! `stitch-mcp-launcher` の契約: 欠如・復号失敗・空・gpg 不在・制御文字・npx 不在は診断つきの exit 1(標準出力は空、
//! キーは診断に出ない)。正常系は、復号したキーが環境変数 `STITCH_API_KEY` に載り、固定した引数で npx(スタブ)が起動され、
//! キーが argv に出ない。gpg・npx は PATH 上のスタブで、実際の資格情報・ネットワークには触れない
//! (`esa-mcp-launcher/tests/launch.rs` と同じ型)。スタブは POSIX の sh の組み込みだけで書き、PATH にスタブの
//! ディレクトリだけを置く(ホストの `/usr/bin` に実機の gpg・npx があっても、各ケースが成立する)。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn under_test() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_stitch-mcp-launcher"))
}

fn write_exec(p: &Path, body: &str) {
    fs::write(p, body).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

/// 引数の最後(=暗号文のファイル)の中身を行ごとに出す。`GPG_STUB_FAIL=1` なら復号失敗を装う。
const GPG_STUB: &str = "#!/bin/sh\n[ \"${GPG_STUB_FAIL:-0}\" = 1 ] && exit 2\nf=\"\"\nfor a in \"$@\"; do f=\"$a\"; done\nwhile IFS= read -r l || [ -n \"$l\" ]; do printf '%s\\n' \"$l\"; done < \"$f\"\n";
/// 環境変数のキーと、引数を 1 行ずつ出す(受け渡しと、固定した引数の両方を見る)。
const NPX_STUB: &str = "#!/bin/sh\nprintf 'KEY=%s\\n' \"${STITCH_API_KEY:-}\"\nfor a in \"$@\"; do printf 'ARG=%s\\n' \"$a\"; done\n";

struct T {
    dir: tempfile::TempDir,
}

impl T {
    fn new() -> Self {
        let t = T {
            dir: tempfile::tempdir().unwrap(),
        };
        // gpg も npx もある PATH
        let bin = t.p("bin");
        fs::create_dir_all(&bin).unwrap();
        write_exec(&bin.join("gpg"), GPG_STUB);
        write_exec(&bin.join("npx"), NPX_STUB);
        // gpg だけある PATH(npx 不在)
        let no_npx = t.p("bin-no-npx");
        fs::create_dir_all(&no_npx).unwrap();
        write_exec(&no_npx.join("gpg"), GPG_STUB);
        // 何もない PATH(gpg 不在)
        fs::create_dir_all(t.p("bin-empty")).unwrap();
        t
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn run(
        &self,
        key_file: &Path,
        bin_dir: &str,
        extra_env: &[(&str, &str)],
        args: &[&str],
    ) -> Output {
        let mut cmd = Command::new(under_test());
        cmd.args(args)
            .env("STITCH_API_KEY_FILE", key_file)
            .env("PATH", self.p(bin_dir))
            .env_remove("GPG_STUB_FAIL")
            .env_remove("STITCH_API_KEY");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// 失敗のときの共通の約束: exit 1、標準出力は空(鍵なしで起動しない)。
fn assert_fail_closed(o: &Output) {
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert_eq!(text(&o.stdout), "", "失敗のとき標準出力は空");
}

#[test]
fn missing_key_file() {
    let t = T::new();
    let o = t.run(&t.p("absent.gpg"), "bin", &[], &[]);
    assert_fail_closed(&o);
    let err = text(&o.stderr);
    assert!(err.contains("stitch-mcp-launcher:"), "{err}");
    assert!(err.contains("API キーのファイルがない"), "{err}");
    assert!(err.contains("docs/setup.md"), "ヒント行が出る: {err}");
    assert!(err.contains(t.p("absent.gpg").to_str().unwrap()));
}

#[test]
fn decrypt_failure() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[("GPG_STUB_FAIL", "1")], &[]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("復号に失敗した"));
    assert!(!text(&o.stderr).contains("fake-key-for-test"));
}

#[test]
fn empty_key() {
    let t = T::new();
    fs::write(t.p("empty.gpg"), "\n").unwrap();
    let o = t.run(&t.p("empty.gpg"), "bin", &[], &[]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("復号結果が空だった"));
}

#[test]
fn missing_gpg() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin-empty", &[], &[]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("gpg が見つからない"));
}

#[test]
fn control_characters_are_rejected() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-line-one\nfake-line-two\n").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[], &[]);
    assert_fail_closed(&o);
    let err = text(&o.stderr);
    assert!(err.contains("制御文字"), "{err}");
    assert!(!err.contains("fake-line-one") && !err.contains("fake-line-two"));
}

/// 復号は成功し、npx がない: exit 1 で、キーは診断にも標準出力にも出ない。
#[test]
fn missing_npx_never_prints_the_key() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin-no-npx", &[], &[]);
    assert_fail_closed(&o);
    let err = text(&o.stderr);
    assert!(err.contains("npx が見つからない"), "{err}");
    assert!(!err.contains("fake-key-for-test"));
}

/// 正常系: キーは環境変数に載り、argv には出ない。引数は固定(ブリッジの版・URL・transport・ヘッダ)。
#[test]
fn key_goes_to_the_environment_not_to_argv() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test\n\n").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert_eq!(
        out,
        "KEY=fake-key-for-test\n\
         ARG=-y\n\
         ARG=mcp-remote@0.17.4\n\
         ARG=https://stitch.googleapis.com/mcp\n\
         ARG=--transport\n\
         ARG=http-only\n\
         ARG=--header\n\
         ARG=X-Goog-Api-Key:${STITCH_API_KEY}\n"
    );
    let argv: String = out.lines().filter(|l| l.starts_with("ARG=")).collect();
    assert!(
        !argv.contains("fake-key-for-test"),
        "キーが argv に出ている: {argv}"
    );
    assert_eq!(text(&o.stderr), "");
}

/// 引数は取らない(宣言が固定の形を持つ。渡されても npx には渡らない)。
#[test]
fn extra_arguments_are_not_forwarded() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[], &["--extra", "x y"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(!out.contains("--extra") && !out.contains("x y"), "{out}");
}

/// `STITCH_API_KEY_FILE` 未設定時は `XDG_CONFIG_HOME/stitch/api-key.gpg` を見る。
#[test]
fn default_key_path_uses_xdg() {
    let t = T::new();
    let xdg = t.p("xdg");
    fs::create_dir_all(xdg.join("stitch")).unwrap();
    fs::write(xdg.join("stitch/api-key.gpg"), "from-xdg").unwrap();
    let o = Command::new(under_test())
        .env_remove("STITCH_API_KEY_FILE")
        .env_remove("STITCH_API_KEY")
        .env("XDG_CONFIG_HOME", &xdg)
        .env("PATH", t.p("bin"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert!(text(&o.stdout).starts_with("KEY=from-xdg\n"));
}
