//! Stitch の API キーの供給の下回り: ホストローカルの gpg 暗号化ファイルから、キーを取り出す。
//!
//! 2 つの bin が使う(設計: docs/agents/stitch-mcp.md、ADR-0022 の Amendment)。
//!
//! - `stitch-headers-helper`: Claude Code の `headersHelper`。標準出力に `{"X-Goog-Api-Key":"<キー>"}` を 1 行だけ出す。
//! - `stitch-mcp-launcher`: Antigravity CLI(agy)用の stdio の起動ラッパー。環境変数 `STITCH_API_KEY` に載せて、
//!   ブリッジ(`mcp-remote`)を `exec` する。
//!
//! 復号して取り出す手順(gpg の存在・ファイルの有無・復号・末尾の改行の除去・空・UTF-8・制御文字)は、ここの
//! [`read_key`] が 1 か所で持つ。失敗は閉じた型の [`KeyError`] で返し、診断の文面([`KeyError::message`]・
//! [`KeyError::hint`])もここにある。診断に出るのはファイルのパスだけで、キーは出ない。

use process_control::command_exists;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `${STITCH_API_KEY_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/stitch/api-key.gpg}`(空文字は未設定扱い)。
pub fn key_file() -> PathBuf {
    process_env::var_nonempty_path("STITCH_API_KEY_FILE").unwrap_or_else(|| {
        process_env::Xdg::Config
            .resolve_lossy()
            .join("stitch/api-key.gpg")
    })
}

/// キーを取り出せなかった理由。縮退しない(どれも、呼び出し側が診断を出して終了する)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// `gpg` が PATH にない。
    GpgMissing,
    /// キーのファイルがない。
    FileMissing,
    /// `gpg --decrypt` が失敗した。
    DecryptFailed,
    /// 復号結果が UTF-8 でない。
    NotUtf8,
    /// 復号結果が空(末尾の改行を除いたあと)。
    Empty,
    /// 復号結果に制御文字(改行など)が含まれる。HTTP のヘッダーにも環境変数にも入れられない。
    ControlCharacters,
}

impl KeyError {
    /// 診断の 1 行目(ファイルのパスだけを含む。キーは出さない)。
    pub fn message(self, shown: &str) -> String {
        match self {
            KeyError::GpgMissing => "gpg が見つからない(home-manager 未適用?)".to_owned(),
            KeyError::FileMissing => format!("API キーのファイルがない: {shown}"),
            KeyError::DecryptFailed => format!("復号に失敗した: {shown}"),
            KeyError::NotUtf8 => format!("復号結果が UTF-8 でない: {shown}"),
            KeyError::Empty => format!("復号結果が空だった: {shown}"),
            KeyError::ControlCharacters => {
                format!("復号結果に制御文字が含まれる(キー 1 つだけを暗号化し直す): {shown}")
            }
        }
    }

    /// 診断のヒント行(あれば)。
    pub fn hint(self) -> Option<&'static str> {
        match self {
            KeyError::FileMissing => Some(
                "Stitch の Settings で API キーを発行し、docs/setup.md の「Stitch API key」節の手順で配置する",
            ),
            KeyError::DecryptFailed => Some(
                "on-disk [E] サブ鍵のパスフレーズ・gpg-agent の状態を確認する",
            ),
            _ => None,
        }
    }
}

/// `file` を `gpg --quiet --batch --decrypt` で復号し、キーを返す。
///
/// stdout は捕捉する(gpg の出力が、呼び出し側の出力に混ざらないように)。stderr は素通し(pinentry・gpg 自身の
/// 診断を隠さない)。末尾の改行(と CR)は除く。キーの中身の改行などの制御文字は、除かずに拒否する。
pub fn read_key(file: &Path) -> Result<String, KeyError> {
    if !command_exists("gpg") {
        return Err(KeyError::GpgMissing);
    }
    if !file.is_file() {
        return Err(KeyError::FileMissing);
    }

    let decrypted = Command::new("gpg")
        .args(["--quiet", "--batch", "--decrypt"])
        .arg(file)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output();
    let mut key = match decrypted {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Err(KeyError::DecryptFailed),
    };
    while matches!(key.last(), Some(b'\n' | b'\r')) {
        key.pop();
    }
    let key = String::from_utf8(key).map_err(|_| KeyError::NotUtf8)?;
    if key.is_empty() {
        return Err(KeyError::Empty);
    }
    if key.chars().any(char::is_control) {
        return Err(KeyError::ControlCharacters);
    }
    Ok(key)
}
