//! git の外にある文書(vault のノートなど)の基点と、セッションで触れた文書の一覧。
//!
//! 書き込み前(PreToolUse の `Write` / `Edit` / `MultiEdit`)に、次の 2 つを状態ディレクトリへ残す。
//! 作業ツリーには何も書かない(ルータの規則は並列に走るため)。
//!
//! - **基点**: そのファイルの書き込み前の内容。git の外のファイルには merge-base がないので、
//!   `ja-polish <ファイル>` と Stop の関所は、これを「追加・変更した段落」の比較元に使う。
//!   既にスナップショットがあり、新しければ(12 時間以内)上書きしない。古ければ取り直す。
//!   まだない(これから作る)ファイルの基点は空にする。全段落が「追加した段落」になり、`Write` で作った後に
//!   `Edit` で 1 段落だけ直しても、書き込み後の内容が基点にならない。
//!   セッションの ID を使わないのは、`ja-polish` の CLI が ID を知らないため。基点が古い側に
//!   寄ると対象が増えるだけで、通した段落は記録で飛ばすので、書き換えは増えない。
//! - **触れたファイルの一覧**: セッションごとに追記する。Stop の関所が、git の差分に出ない
//!   (git の外の)文書も拾うため。
//!
//! 対象は文書の拡張子(`.md` `.markdown` `.txt`)のファイルだけ。

use crate::records;
use agent_session::hook::ToolCall;
use agent_session::{Agent, Outcome};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 基点を取り直すまでの時間。
const SNAPSHOT_TTL: Duration = Duration::from_secs(12 * 60 * 60);

/// 文書とみなす拡張子。
pub fn is_doc(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("md" | "markdown" | "txt")
    )
}

// 状態の置き場(`records::state_dir`)は、公開の関数の入口で 1 回だけ読み、内側の関数には引数で渡す。テストが
// プロセスの環境変数(`XDG_STATE_HOME`)を書き換えずに済むようにするため(#1929)。
fn base_dir(state: &Path) -> PathBuf {
    state.join("base")
}

fn touched_dir(state: &Path) -> PathBuf {
    state.join("touched")
}

fn key(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    let mut hex = String::with_capacity(32);
    for b in digest.iter().take(16) {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

/// 基点の鍵に使う絶対パス。ファイルがあれば正規のパス、まだない(これから作る)ファイルは、親ディレクトリの
/// 正規のパスにファイル名を追加したもの(作った後の正規のパスと同じになる)。親もなければ `None`。
fn abs_path(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().or_else(|| {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        let parent = parent.map_or_else(|| Path::new(".").canonicalize(), Path::canonicalize);
        Some(parent.ok()?.join(path.file_name()?))
    })
}

/// `path` の基点(スナップショット)。なければ `None`。新規に作ったファイルの基点は、空の文字列(`Some("")`)。
pub fn load(path: &Path) -> Option<String> {
    load_in(&records::state_dir()?, path)
}

fn load_in(state: &Path, path: &Path) -> Option<String> {
    let abs = abs_path(path)?;
    std::fs::read_to_string(base_dir(state).join(format!("{}.snap", key(&abs)))).ok()
}

/// 書き込み前の内容を残す。既に新しいスナップショットがあれば何もしない。ファイルがなければ(新規)、
/// 空の基点を残す — 全段落が「追加した段落」になる。残さないと、続く `Edit` の書き込み前(= `Write` した後の内容)が
/// 基点になり、`Edit` した段落だけが対象になって、残りの段落が通っていないまま関所に当たる。
fn take(state: &Path, path: &Path, now: SystemTime) -> std::io::Result<()> {
    let Some(abs) = abs_path(path) else {
        return Ok(());
    };
    let dir = base_dir(state);
    let snap = dir.join(format!("{}.snap", key(&abs)));
    if let Ok(meta) = std::fs::metadata(&snap) {
        let fresh = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age < SNAPSHOT_TTL);
        if fresh {
            return Ok(());
        }
    }
    // 新規(まだない)ファイルは、空の基点。
    let content = std::fs::read(&abs).unwrap_or_default();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(snap, content)
}

/// セッションで触れた文書の一覧に追加する。
fn touch(state: &Path, session_id: &str, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let dir = touched_dir(state);
    // セッション ID はファイル名になるので、英数字・`-`・`_` 以外は除去する。
    let safe: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if safe.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{safe}.txt")))?;
    writeln!(f, "{}", path.display())
}

/// セッションで触れた文書(いまも存在するもの)。重複は除く。
pub fn touched(session_id: &str) -> Vec<PathBuf> {
    records::state_dir().map_or_else(Vec::new, |state| touched_in(&state, session_id))
}

fn touched_in(state: &Path, session_id: &str) -> Vec<PathBuf> {
    let safe: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let dir = touched_dir(state);
    let Ok(text) = std::fs::read_to_string(dir.join(format!("{safe}.txt"))) else {
        return Vec::new();
    };
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .map(PathBuf::from)
        .filter(|p| p.is_file() && seen.insert(p.clone()))
        .collect()
}

/// PreToolUse の規則(`ja-polish-snapshot`)。`Write` / `Edit` / `MultiEdit` の対象が文書なら、
/// 基点を残し、触れた一覧に追加する。判定はしない(常に `None`)。設定ファイルがない機体では何もしない。
pub fn hook(agent: Agent, raw: &str) -> Option<Outcome> {
    crate::config::load()?;
    hook_in(&records::state_dir()?, agent, raw)
}

fn hook_in(state: &Path, agent: Agent, raw: &str) -> Option<Outcome> {
    let call = ToolCall::parse(agent, raw)?;
    if !matches!(call.tool.as_str(), "Write" | "Edit" | "MultiEdit") {
        return None;
    }
    let file = call.raw.pointer("/tool_input/file_path")?.as_str()?;
    let path = Path::new(file);
    if !is_doc(path) {
        return None;
    }
    let session_id = call.raw.get("session_id").and_then(|v| v.as_str())?;
    // 記録は best-effort。書けなくても書き込みを止めない。
    let _ = take(state, path, SystemTime::now());
    let _ = touch(state, session_id, path);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 一時ディレクトリを根にして、状態の置き場(根の下の `state`)を渡す。プロセスの環境変数は書き換えない。
    fn with_state<T>(f: impl FnOnce(&Path, &Path) -> T) -> T {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        f(dir.path(), &state)
    }

    #[test]
    fn snapshot_and_touch_lifecycle() {
        with_state(|root, state| {
            let doc = root.join("note.md");
            std::fs::write(&doc, "書き込み前の内容です。\n").unwrap();
            let raw = |tool: &str, file: &Path| {
                json!({
                    "tool_name": tool,
                    "session_id": "sess-1",
                    "tool_input": {"file_path": file.to_string_lossy()}
                })
                .to_string()
            };

            // 初回の書き込み前: 基点を残し、一覧に追加する。
            assert!(hook_in(state, Agent::Claude, &raw("Edit", &doc)).is_none());
            assert_eq!(
                load_in(state, &doc).as_deref(),
                Some("書き込み前の内容です。\n")
            );
            assert_eq!(touched_in(state, "sess-1"), vec![doc.clone()]);

            // 書き込んだあとの再実行: 新しい基点があるので上書きしない。一覧は重複しない。
            std::fs::write(&doc, "書き込み後の内容です。\n").unwrap();
            hook_in(state, Agent::Claude, &raw("Write", &doc));
            assert_eq!(
                load_in(state, &doc).as_deref(),
                Some("書き込み前の内容です。\n")
            );
            assert_eq!(touched_in(state, "sess-1").len(), 1);

            // 古い基点は取り直す。
            let snap = base_dir(state).join(format!("{}.snap", key(&doc.canonicalize().unwrap())));
            let old = SystemTime::now() - Duration::from_secs(13 * 60 * 60);
            let f = std::fs::File::options().write(true).open(&snap).unwrap();
            f.set_modified(old).unwrap();
            drop(f);
            take(state, &doc, SystemTime::now()).unwrap();
            assert_eq!(
                load_in(state, &doc).as_deref(),
                Some("書き込み後の内容です。\n")
            );

            // 文書でない拡張子、対象でないツール、新規ファイル(基点なし)。
            let code = root.join("a.rs");
            std::fs::write(&code, "x").unwrap();
            hook_in(state, Agent::Claude, &raw("Write", &code));
            assert!(load_in(state, &code).is_none());
            hook_in(state, Agent::Claude, &raw("Read", &doc));
            let fresh = root.join("new.md");
            hook_in(state, Agent::Claude, &raw("Write", &fresh));
            assert_eq!(
                load_in(state, &fresh).as_deref(),
                Some(""),
                "新規ファイルの基点は空(全段落が追加した段落)"
            );
            assert_eq!(
                touched_in(state, "sess-1").len(),
                1,
                "新規ファイルはまだ存在しないので出ない"
            );
            std::fs::write(&fresh, "x").unwrap();
            assert_eq!(touched_in(state, "sess-1").len(), 2, "存在すれば出る");

            // `Write` で作った本文を `Edit` で直す。書き込み後の内容が基点になると、`Edit` した段落しか対象にならず、
            // 残りの段落が通っていないまま関所に当たった。新規ファイルの基点は、`Edit` のあとも空のまま残る。
            let body = root.join("body.md");
            let raw2 = |tool: &str, file: &Path| {
                json!({
                    "tool_name": tool,
                    "session_id": "sess-2",
                    "tool_input": {"file_path": file.to_string_lossy()}
                })
                .to_string()
            };
            hook_in(state, Agent::Claude, &raw2("Write", &body));
            assert_eq!(
                load_in(state, &body).as_deref(),
                Some(""),
                "Write の前: 空の基点"
            );
            std::fs::write(&body, "最初に書いた段落です。\n\n二つ目の段落です。\n").unwrap();
            hook_in(state, Agent::Claude, &raw2("Edit", &body));
            assert_eq!(
                load_in(state, &body).as_deref(),
                Some(""),
                "Edit の前: 書き込み後の内容を基点にしない"
            );
            let base = load_in(state, &body).unwrap();
            let pending = crate::polish::pending(
                "最初に書いた段落です。\n\n直した二つ目の段落です。\n",
                Some(&base),
                &std::collections::HashSet::new(),
            );
            assert_eq!(pending.len(), 2, "基点が空なので、全段落が対象");

            // 親ディレクトリがないパス(Write が失敗する)には、基点を残さない。
            let orphan = root.join("no-such-dir/new.md");
            hook_in(state, Agent::Claude, &raw2("Write", &orphan));
            assert!(load_in(state, &orphan).is_none());
        });
    }

    #[test]
    fn doc_extensions() {
        assert!(
            is_doc(Path::new("a/b.md"))
                && is_doc(Path::new("c.markdown"))
                && is_doc(Path::new("d.txt"))
        );
        assert!(!is_doc(Path::new("e.rs")) && !is_doc(Path::new("README")));
    }
}
