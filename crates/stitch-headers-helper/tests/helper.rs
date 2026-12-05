//! `stitch-headers-helper` の契約: 欠如・復号失敗・空・gpg 不在・制御文字は診断つきの exit 1(標準出力は空、
//! キーは診断に出ない)。正常系は、標準出力がヘッダの JSON 1 行だけ。gpg は PATH 上のスタブで、実際の
//! 資格情報・ネットワークには触れない(`esa-mcp-launcher/tests/launch.rs` と同じ型)。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn under_test() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_stitch-headers-helper"))
}

fn write_exec(p: &Path, body: &str) {
    fs::write(p, body).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

/// 引数の最後(=暗号文のファイル)をそのまま出す。`GPG_STUB_FAIL=1` なら復号失敗を装う。
const GPG_STUB: &str = "#!/usr/bin/env bash\n[ \"${GPG_STUB_FAIL:-0}\" = 1 ] && exit 2\nf=\"\"\nfor a in \"$@\"; do f=\"$a\"; done\ncat \"$f\"\n";

struct T {
    dir: tempfile::TempDir,
}

impl T {
    fn new() -> Self {
        let t = T {
            dir: tempfile::tempdir().unwrap(),
        };
        let bin = t.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        write_exec(&bin.join("gpg"), GPG_STUB);
        // gpg のない PATH(`/usr/bin` に実機の gpg があるホストでも、成立させるために空のディレクトリだけにする)。
        fs::create_dir_all(t.dir.path().join("bin-empty")).unwrap();
        t
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn run(&self, key_file: &Path, bin_dir: &str, extra_env: &[(&str, &str)]) -> Output {
        let path = if bin_dir == "bin-empty" {
            self.p(bin_dir).display().to_string()
        } else {
            format!("{}:/usr/bin:/bin", self.p(bin_dir).display())
        };
        let mut cmd = Command::new(under_test());
        cmd.env("STITCH_API_KEY_FILE", key_file)
            .env("PATH", path)
            .env_remove("GPG_STUB_FAIL");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// 失敗のときの共通の約束: exit 1、標準出力は空(空のヘッダも返さない)。
fn assert_fail_closed(o: &Output) {
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert_eq!(text(&o.stdout), "", "失敗のとき標準出力は空");
}

#[test]
fn missing_key_file() {
    let t = T::new();
    let o = t.run(&t.p("absent.gpg"), "bin", &[]);
    assert_fail_closed(&o);
    let err = text(&o.stderr);
    assert!(err.contains("API キーのファイルがない"), "{err}");
    assert!(err.contains("docs/setup.md"), "ヒント行が出る: {err}");
    assert!(err.contains(t.p("absent.gpg").to_str().unwrap()));
}

#[test]
fn decrypt_failure() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[("GPG_STUB_FAIL", "1")]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("復号に失敗した"));
    assert!(!text(&o.stderr).contains("fake-key-for-test"));
}

#[test]
fn empty_key() {
    let t = T::new();
    fs::write(t.p("empty.gpg"), "\n").unwrap();
    let o = t.run(&t.p("empty.gpg"), "bin", &[]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("復号結果が空だった"));
}

#[test]
fn missing_gpg() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin-empty", &[]);
    assert_fail_closed(&o);
    assert!(text(&o.stderr).contains("gpg が見つからない"));
}

/// キーの中身に改行が入っていれば(キー以外の内容が暗号化されている)、ヘッダにせず拒否する。
/// 診断にも、中身を出さない。
#[test]
fn control_characters_are_rejected() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-line-one\nfake-line-two\n").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[]);
    assert_fail_closed(&o);
    let err = text(&o.stderr);
    assert!(err.contains("制御文字"), "{err}");
    assert!(!err.contains("fake-line-one") && !err.contains("fake-line-two"));
}

/// 正常系: 標準出力はヘッダの JSON 1 行だけ。末尾の改行(と CR)は除かれる。診断は出ない。
#[test]
fn prints_only_the_header_json() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake-key-for-test\r\n\n").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert_eq!(
        text(&o.stdout),
        "{\"X-Goog-Api-Key\":\"fake-key-for-test\"}\n"
    );
    assert_eq!(text(&o.stderr), "");
}

/// 引用符・バックスラッシュは JSON としてエスケープされる(不正な JSON を返さない)。
#[test]
fn json_escapes_the_key() {
    let t = T::new();
    fs::write(t.p("key.gpg"), "fake\"key\\for-test").unwrap();
    let o = t.run(&t.p("key.gpg"), "bin", &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert_eq!(
        text(&o.stdout),
        "{\"X-Goog-Api-Key\":\"fake\\\"key\\\\for-test\"}\n"
    );
}

/// `STITCH_API_KEY_FILE` 未設定時は `XDG_CONFIG_HOME/stitch/api-key.gpg` を見る。
#[test]
fn default_key_path_uses_xdg() {
    let t = T::new();
    let xdg = t.p("xdg");
    fs::create_dir_all(xdg.join("stitch")).unwrap();
    fs::write(xdg.join("stitch/api-key.gpg"), "from-xdg").unwrap();
    let path = format!("{}:/usr/bin:/bin", t.p("bin").display());
    let o = Command::new(under_test())
        .env_remove("STITCH_API_KEY_FILE")
        .env("XDG_CONFIG_HOME", &xdg)
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert_eq!(text(&o.stdout), "{\"X-Goog-Api-Key\":\"from-xdg\"}\n");
}
