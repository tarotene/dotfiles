//! stitch-mcp-launcher — Google Stitch のリモート MCP(`https://stitch.googleapis.com/mcp`)を、Antigravity CLI(agy)へ
//! stdio の MCP サーバーとして出す起動ラッパー(ADR-0022 の Amendment、設計: docs/agents/stitch-mcp.md)。
//!
//! agy の MCP の設定には、Claude Code の `headersHelper` に当たるものがなく、HTTP の `headers` は静的な値(設定ファイルに
//! 平文で残る)になる。`${X}` の差し込みはプラグインの MCP の設定だけで、本人が入力した値は agy の平文の秘密置き場に入る
//! (agy 1.5.24 同梱の `migrate-agent-settings/SKILL.md`)。そこで esa の MCP と同じ型にする: ホストローカルの gpg 暗号化
//! ファイル(`~/.config/stitch/api-key.gpg`)を、起動のときにだけ復号し、環境変数 `STITCH_API_KEY` に載せて、
//! Streamable HTTP → stdio のブリッジ `mcp-remote`(版を固定)を `exec` する。ブリッジは `--header` の値の `${STITCH_API_KEY}` を
//! 自分で環境変数から展開する(README と `src/lib/utils.ts`)ので、キーは argv(`ps` に見える)に出ない。
//!
//! 縮退しない(esa-mcp-launcher と同じ契約): gpg 不在・ファイル欠如・復号失敗・空・制御文字・npx 不在は、診断(ファイルの
//! パスだけ。キーは出さない)を stderr に出して exit 1 する。黙って鍵なしで起動すると、Unauthorized(または、ブリッジが
//! 401 のときに進む OAuth のサインイン)になるだけで、原因が見えなくなる。`${STITCH_API_KEY}` が未設定のまま
//! ブリッジを起動すると、ブリッジは警告だけで `${STITCH_API_KEY}` の文字列をそのまま送るので、必ずここで環境変数を載せる。
//!
//! 復号の手順は lib の [`stitch_headers_helper::read_key`] が持つ(Claude Code 用の `stitch-headers-helper` と共有する)。
//! 引数は取らない(宣言が固定の形を持つ)。

use process_control::command_exists;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};
use stitch_headers_helper::{key_file, read_key};

/// 起動するブリッジの版。`@latest` のままだと npx のキャッシュが更新されるたびに別のものが動くので pin する。
/// 0.1.16 より前には CVE-2025-6514(信頼できないサーバーへ繋ぐと OS コマンドを注入される。CVSS 9.6)がある。
/// 0.17.4 は npm の `latest`(2026-12-03 公開、取得 2026-12-05)。上げるときはここを意図して変える
/// (`crates/playwright-mcp-launcher` の `PLAYWRIGHT_MCP` と同じ扱い)。
const MCP_REMOTE: &str = "mcp-remote@0.17.4";

/// 接続先の Stitch の MCP(Streamable HTTP)。
const STITCH_MCP_URL: &str = "https://stitch.googleapis.com/mcp";

/// ブリッジへ渡すキーの環境変数名(Stitch の公式 CLI・SDK も同じ名前を読む)。
const KEY_ENV: &str = "STITCH_API_KEY";

/// 診断(1 行目 + 任意のヒント行)を stderr に出して exit 1。
fn die(msg: &str, hint: Option<&str>) -> ExitCode {
    eprintln!("stitch-mcp-launcher: {msg}");
    if let Some(h) = hint {
        eprintln!("  {h}");
    }
    ExitCode::FAILURE
}

/// `npx` の引数。`--header` の値は、`${STITCH_API_KEY}` を文字のまま渡す(展開するのはブリッジ)。
/// `--transport http-only` は、404 のときに SSE へ落ちる既定(`http-first`)を避ける。
fn npx_args() -> Vec<String> {
    vec![
        "-y".to_owned(),
        MCP_REMOTE.to_owned(),
        STITCH_MCP_URL.to_owned(),
        "--transport".to_owned(),
        "http-only".to_owned(),
        "--header".to_owned(),
        format!("X-Goog-Api-Key:${{{KEY_ENV}}}"),
    ]
}

fn main() -> ExitCode {
    let key_file = key_file();
    let shown = key_file.display().to_string();
    let key = match read_key(&key_file) {
        Ok(k) => k,
        Err(e) => return die(&e.message(&shown), e.hint()),
    };
    if !command_exists("npx") {
        return die("npx が見つからない(mise の node runtime を確認)", None);
    }

    let err = Command::new("npx")
        .args(npx_args())
        .env(KEY_ENV, key)
        .exec();
    // exec が返るのは起動失敗のときだけ(シェルの `exec: not found` と同じ 127)。
    eprintln!("stitch-mcp-launcher: npx の起動に失敗した: {err}");
    ExitCode::from(127)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_keep_the_key_out_of_argv() {
        let args = npx_args();
        assert_eq!(
            args,
            [
                "-y",
                "mcp-remote@0.17.4",
                "https://stitch.googleapis.com/mcp",
                "--transport",
                "http-only",
                "--header",
                "X-Goog-Api-Key:${STITCH_API_KEY}",
            ]
        );
    }

    #[test]
    fn the_bridge_is_pinned_to_an_exact_version() {
        let (name, version) = MCP_REMOTE.rsplit_once('@').unwrap();
        assert_eq!(name, "mcp-remote");
        assert!(
            version.split('.').count() == 3
                && version.chars().all(|c| c.is_ascii_digit() || c == '.'),
            "{MCP_REMOTE}"
        );
    }
}
