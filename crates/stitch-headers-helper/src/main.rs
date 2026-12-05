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
//! 素通し(pinentry・gpg 自身の診断を隠さない)。復号の手順は lib の [`stitch_headers_helper::read_key`]
//! が持つ(Antigravity CLI 用の `stitch-mcp-launcher` と共有する)。
//!
//! 引数は取らない(`headersHelper` はコマンド文字列をそのまま実行する)。

use std::process::ExitCode;
use stitch_headers_helper::{key_file, read_key, KeyError};

/// 診断(1 行目 + 任意のヒント行)を stderr に出して exit 1。
fn die(msg: &str, hint: Option<&str>) -> ExitCode {
    eprintln!("stitch-headers-helper: {msg}");
    if let Some(h) = hint {
        eprintln!("  {h}");
    }
    ExitCode::FAILURE
}

/// この bin のヒント。復号の失敗だけ、Claude Code の 10 秒の打ち切りの案内を足す。
fn hint(err: KeyError) -> Option<&'static str> {
    match err {
        KeyError::DecryptFailed => Some(
            "on-disk [E] サブ鍵のパスフレーズ・gpg-agent の状態を確認する。パスフレーズの入力に時間がかかると Claude Code が(10 秒で)打ち切るので、入力したあとに /mcp から再接続する",
        ),
        other => other.hint(),
    }
}

fn main() -> ExitCode {
    let key_file = key_file();
    let shown = key_file.display().to_string();
    let key = match read_key(&key_file) {
        Ok(k) => k,
        Err(e) => return die(&e.message(&shown), hint(e)),
    };
    println!("{}", serde_json::json!({ "X-Goog-Api-Key": key }));
    ExitCode::SUCCESS
}
