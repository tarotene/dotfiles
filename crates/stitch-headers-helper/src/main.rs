//! stitch-headers-helper — Google Stitch の MCP サーバー(`https://stitch.googleapis.com/mcp`)用の
//! Claude Code の `headersHelper`(ADR-0022 の Amendment、設計: docs/agents/stitch-mcp.md)。
//!
//! ホストローカル(git 管理外)の gpg 暗号化ファイル `~/.config/stitch/api-key.gpg` を復号し、標準出力に
//! `{"X-Goog-Api-Key":"<キー>"}` を **1 行だけ** 出す。Claude Code は `headersHelper` を、接続のたび
//! (セッション開始時と再接続時)にシェルで実行し、標準出力の JSON(文字列の組のオブジェクト)を HTTP の
//! ヘッダに足す。10 秒で打ち切られ、結果はキャッシュされない(Anthropic, Claude Code Docs
//! 「Connect Claude Code to tools via MCP」、<https://code.claude.com/docs/en/mcp>、取得 2026-12-05)。
//! キーは設定ファイル・Nix store・環境変数のどこにも載らない。
//!
//! 縮退はしない(esa-mcp-launcher と同じ契約): gpg 不在・ファイル欠如・復号失敗・空・キーとして不正な
//! 内容(制御文字)は、診断を stderr に出して exit 1 する。黙って空のヘッダを返すと、Stitch に Unauthorized
//! で当たり続けるだけで、原因が見えなくなる。
//!
//! キーは標準出力の JSON 以外のどこにも出さない(診断はファイルのパスだけ)。gpg の stderr は呼び出し元へ
//! 素通し(pinentry・gpg 自身の診断を隠さない)。
//!
//! 引数は取らない(`headersHelper` はコマンド文字列をそのまま実行する)。

use process_control::command_exists;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

/// 診断(1 行目 + 任意のヒント行)を stderr に出して exit 1。
fn die(msg: &str, hint: Option<&str>) -> ExitCode {
    eprintln!("stitch-headers-helper: {msg}");
    if let Some(h) = hint {
        eprintln!("  {h}");
    }
    ExitCode::FAILURE
}

/// `${STITCH_API_KEY_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/stitch/api-key.gpg}`(空文字は未設定扱い)。
fn key_file() -> PathBuf {
    process_env::var_nonempty_path("STITCH_API_KEY_FILE").unwrap_or_else(|| {
        process_env::Xdg::Config
            .resolve_lossy()
            .join("stitch/api-key.gpg")
    })
}

fn main() -> ExitCode {
    let key_file = key_file();
    let shown = key_file.display();

    if !command_exists("gpg") {
        return die("gpg が見つからない(home-manager 未適用?)", None);
    }
    if !key_file.is_file() {
        return die(
            &format!("API キーのファイルがない: {shown}"),
            Some("Stitch の Settings で API キーを発行し、docs/setup.md の「Stitch API key」節の手順で配置する"),
        );
    }

    // stdout は捕捉する(gpg の出力が、ヘッダの JSON に混ざらないように)。stderr は素通し。
    let decrypted = Command::new("gpg")
        .args(["--quiet", "--batch", "--decrypt"])
        .arg(&key_file)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output();
    let mut key = match decrypted {
        Ok(o) if o.status.success() => o.stdout,
        _ => {
            return die(
                &format!("復号に失敗した: {shown}"),
                Some("on-disk [E] サブ鍵のパスフレーズ・gpg-agent の状態を確認する。パスフレーズの入力に時間がかかると Claude Code が(10 秒で)打ち切るので、入力したあとに /mcp から再接続する"),
            )
        }
    };
    // 末尾の改行(と CR)を除く。キーの中身の改行は除かない(下で拒否する)。
    while matches!(key.last(), Some(b'\n' | b'\r')) {
        key.pop();
    }
    let key = match String::from_utf8(key) {
        Ok(k) => k,
        Err(_) => return die(&format!("復号結果が UTF-8 でない: {shown}"), None),
    };
    if key.is_empty() {
        return die(&format!("復号結果が空だった: {shown}"), None);
    }
    // HTTP のヘッダの値に制御文字(改行など)は入れられない。キー以外の内容(複数行など)が暗号化されている。
    if key.chars().any(char::is_control) {
        return die(
            &format!("復号結果に制御文字が含まれる(キー 1 つだけを暗号化し直す): {shown}"),
            None,
        );
    }

    println!("{}", serde_json::json!({ "X-Goog-Api-Key": key }));
    ExitCode::SUCCESS
}
