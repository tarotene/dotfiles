//! スコープ外の気づき(wrap-up inbox)を Issue 化させる Stop hook と、その
//! 収集指示を注入する SessionStart hook(#413、ADR-0024 Stage 4d)。
//!
//! 移植元: `config/claude/hooks/wrapup-stop-gate.sh` /
//! `config/claude/hooks/wrapup-session-start.sh`。設計と根拠は
//! docs/agents/wrapup-inbox.md。
//!
//! bash 版との差は 1 点だけ: 指示文(`--procedure`・Stop の `procedure_cmd`・
//! SessionStart の `--add` 例)が示すコマンドの `bash ` 前置を除外した。配備物が
//! ELF バイナリになり、`bash <path>` では起動できないため。パスはどちらも
//! 自分の `argv[0]` 由来(symlink を辿らない — 配備先 `~/.claude/hooks/` は nix
//! store への symlink で、指示文には世代を跨いで安定な symlink 側を出したい)。
//!
//! 実行時依存だった jq / flock / awk / grep / find は使わない(flock は
//! `std::fs::File::lock` = flock(2) で、bash 版と同じ `<inbox>.lock` を取るので
//! 両実装が混在しても排他が成立する)。git と gh は外部コマンドのまま。

pub use jq_json_compat::query as json;
pub mod codify;
pub mod collect;
pub mod shquote;
pub mod vault;
mod vault_init;

use agent_session::{Fault, Reentry, StopOutcome, StopResult};
use jq_json_compat::jqfmt::J;
use jq_json_compat::jqparse::parse_stream;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// usage エラー(bash の `${2:?usage: ...}`)。bash は
/// `<script>: line N: 2: usage: ...` を出して exit 1 する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub param: usize,
    pub text: &'static str,
}

/// 実行結果: 終了コード。
pub type Code = i32;

// ---------------------------------------------------------------------------
// 自身のパス

/// bash の `dirname`。
pub fn dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return if p.starts_with('/') {
            "/".into()
        } else {
            ".".into()
        };
    }
    match t.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = t[..i].trim_end_matches('/');
            if d.is_empty() {
                "/".into()
            } else {
                d.into()
            }
        }
    }
}

/// bash の `basename`。
fn basename(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return if p.starts_with('/') {
            "/".into()
        } else {
            String::new()
        };
    }
    t.rsplit('/').next().unwrap_or(t).into()
}

/// `cd <dir> && pwd`(論理パス: `..` は字句的に畳み、symlink は辿らない)。
fn logical_dir(dir: &str) -> String {
    let base: String = if dir.starts_with('/') {
        String::new()
    } else {
        let pwd = std::env::var("PWD")
            .ok()
            .filter(|p| p.starts_with('/'))
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "/".into());
        pwd
    };
    let mut parts: Vec<&str> = Vec::new();
    for c in base.split('/').chain(dir.split('/')) {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

fn on_path(name: &str) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':').find_map(|d| {
        let d = if d.is_empty() { "." } else { d };
        let p = format!("{d}/{name}");
        is_executable(Path::new(&p)).then_some(p)
    })
}

fn is_executable(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// bash 版 `self_path` の再現: `argv[0]` を symlink を辿らずに絶対化する
/// (`$(cd "$(dirname "$0")" && pwd)/$(basename "$0")`)。PATH 経由で起動された
/// (`argv[0]` に `/` がない)ときは PATH 上の実体を探す。
pub fn self_path_from_argv0(argv0: &OsStr) -> String {
    let a = argv0.to_string_lossy().into_owned();
    let a = if a.contains('/') {
        a
    } else {
        on_path(&a).unwrap_or(a)
    };
    format!("{}/{}", logical_dir(&dirname(&a)), basename(&a))
}

pub fn self_path() -> String {
    self_path_from_argv0(&std::env::args_os().next().unwrap_or_default())
}

// ---------------------------------------------------------------------------
// inbox のパス

/// `${WRAPUP_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}}/claude/wrapup`
pub fn state_root() -> String {
    let base = process_env::var_nonempty("WRAPUP_STATE_DIR").unwrap_or_else(|| {
        process_env::Xdg::State
            .resolve_lossy()
            .display()
            .to_string()
    });
    format!("{base}/claude/wrapup")
}

/// 絶対パス slug(`tr '/.' '--'`)。
pub fn path_slug(p: &str) -> String {
    p.replace(['/', '.'], "-")
}

/// remote URL → リポジトリ単位 slug(bash の `normalize_remote_url`)。
pub fn normalize_remote_url(u: &str) -> String {
    let mut u = u.strip_suffix('/').unwrap_or(u);
    u = u.strip_suffix(".git").unwrap_or(u);
    if let Some(i) = u.find("://") {
        u = &u[i + 3..];
    }
    if let Some(i) = u.find('@') {
        u = &u[i + 1..];
    }
    let u = u.replacen(':', "/", 1);
    u.to_ascii_lowercase().replace(['/', '.'], "-")
}

/// `git -C <dir> config --get remote.origin.url` を正規化した slug。
pub fn repo_slug(dir: &str) -> Option<String> {
    let url = git_repository::out(dir, &["config", "--get", "remote.origin.url"])?;
    if url.is_empty() {
        return None;
    }
    Some(normalize_remote_url(&url))
}

pub fn inbox_for(project: &str) -> String {
    let slug = repo_slug(project).unwrap_or_else(|| path_slug(project));
    format!("{}/{slug}.jsonl", state_root())
}

// ---------------------------------------------------------------------------
// ロックとファイル操作

/// `( flock 9; ... ) 9>>"$path"`: 追記モードで開いて(なければ作る)排他ロック。
pub fn lock(path: &str) -> std::io::Result<File> {
    let f = File::options().create(true).append(true).open(path)?;
    f.lock()?;
    Ok(f)
}

/// `[[ -s file ]]`
pub fn non_empty_file(p: &str) -> bool {
    fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

/// `wc -l < file`(改行の数)。
pub fn newline_count(p: &str) -> usize {
    fs::read(p)
        .map(|b| b.iter().filter(|&&c| c == b'\n').count())
        .unwrap_or(0)
}

/// grep/awk の「行」: `\n` 区切りで、末尾が改行で終わっていれば最後の空要素は数えない。
fn split_lines(b: &[u8]) -> Vec<&[u8]> {
    if b.is_empty() {
        return Vec::new();
    }
    let body = b.strip_suffix(b"\n").unwrap_or(b);
    body.split(|&c| c == b'\n').collect()
}

/// `while IFS= read -r line` が読む行(改行で終わる完全な行だけ)。
fn complete_lines(b: &[u8]) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = b.split(|&c| c == b'\n').collect();
    v.pop(); // 最後の改行の後ろ(空、または改行無しの末尾行)は読まれない
    v
}

/// 旧(絶対パス slug)の inbox を新(repo slug)の inbox へ append-only で
/// マージする(bash の `migrate_legacy_inbox`、安全性の要点は移植元の
/// コメントと docs/agents/wrapup-inbox.md)。
pub fn migrate_legacy_inbox(project: &str) -> std::io::Result<()> {
    let new = inbox_for(project);
    let legacy = format!("{}/{}.jsonl", state_root(), path_slug(project));
    if new == legacy || !Path::new(&legacy).is_file() {
        return Ok(());
    }
    fs::create_dir_all(state_root())?;
    let _l9 = lock(&format!("{new}.lock"))?;
    let _l8 = lock(&format!("{legacy}.lock"))?;
    if !non_empty_file(&legacy) {
        let _ = fs::remove_file(&legacy);
        return Ok(());
    }
    // touch "$new"
    match File::options().append(true).open(&new) {
        Ok(f) => {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Err(_) => {
            File::create(&new)?;
        }
    }
    let legacy_bytes = fs::read(&legacy)?;
    let new_bytes = fs::read(&new)?;
    // grep -Fvxf "$new" "$legacy" >>"$new"
    {
        let have: std::collections::HashSet<&[u8]> = split_lines(&new_bytes).into_iter().collect();
        let mut add: Vec<u8> = Vec::new();
        for l in split_lines(&legacy_bytes) {
            if !have.contains(l) {
                add.extend_from_slice(l);
                add.push(b'\n');
            }
        }
        if !add.is_empty() {
            File::options().append(true).open(&new)?.write_all(&add)?;
        }
    }
    let merged = fs::read(&new)?;
    let have: std::collections::HashSet<&[u8]> = split_lines(&merged).into_iter().collect();
    if complete_lines(&legacy_bytes)
        .into_iter()
        .all(|l| have.contains(l))
    {
        let _ = fs::remove_file(&legacy);
    }
    Ok(())
}

/// 宣言された vault。宣言がない、または使えない機体では `None`(使えないときは理由を 1 行出す)。
fn open_vault() -> Option<vault_note::VaultNotes> {
    match vault_note::VaultNotes::open(Path::new(&state_root())) {
        None => None,
        Some(Ok(v)) => Some(v),
        Some(Err(e)) => {
            eprintln!("issue-inbox: vault を使えない({e}); inbox の jsonl に退避する");
            None
        }
    }
}

/// 作業中のプロジェクトのディレクトリ(`CLAUDE_PROJECT_DIR`、なければ cwd)。
fn project_dir() -> String {
    process_env::var_nonempty("CLAUDE_PROJECT_DIR").unwrap_or_else(|| {
        std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// 気づきのリポジトリ。行になければ、プロジェクトの `origin` の `owner/repo`、それもなければ
/// inbox のファイル名(slug)。
fn default_repo(project: &str, inbox: &str) -> String {
    git_repository::origin_nwo(Path::new(project)).unwrap_or_else(|| {
        let base = basename(inbox);
        base.strip_suffix(".jsonl").unwrap_or(&base).to_string()
    })
}

fn add_to_vault(vault: &vault_note::VaultNotes, inbox: &str, line: &str) -> Result<(), String> {
    let mut item = vault::parse_item(line)?;
    if item.repo.is_empty() {
        item.repo = default_repo(&project_dir(), inbox);
    }
    let g = vault.lock().map_err(|e| e.to_string())?;
    vault::add_item(&g, &item, &vault::jst_today())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// 気づきの行(`title` を持つオブジェクト)に `ts` がない(ない・null・空文字)とき、先頭に
/// `ts: now` を追加する。呼び出し側が `ts` を渡しているときは触らない。`title` のないオブジェクトと
/// オブジェクト以外の値も触らない(`--add` の `jq -ce .` 相当の出力を、気づきの行でない値では保つ)。
fn fill_missing_ts(v: &mut J, now: &str) {
    let J::Obj(pairs) = v else {
        return;
    };
    if !pairs.iter().any(|(k, _)| k == "title") {
        return;
    }
    let given = pairs
        .iter()
        .any(|(k, val)| k == "ts" && matches!(val, J::Str(s) if !s.is_empty()));
    if !given {
        pairs.retain(|(k, _)| k != "ts");
        pairs.insert(0, ("ts".to_string(), J::str(now)));
    }
}

/// `--add` の宛先の食い違い(F94)。`inbox` が標準の受け箱(`github-com-<owner>-<repo>.jsonl`)なのに、**`"repo"` のない行**の
/// 行き先(プロジェクトの `origin`)がそれと違うときの理由。`"repo"` のない行の行き先は cwd のリポジトリで決まり、渡した
/// jsonl のパスは見ない。別のリポジトリの受け箱のパスを渡して移管したつもりで、cwd のリポジトリのノートに追記され、
/// 読み戻して初めて気づいた。`"repo"` を書いた行は、行き先がその値で決まる設計(`verdict-escalate` は、セッションの受け箱のパスに、
/// `"repo": "<別のリポジトリ>"` の行を追加する)なので、検査しない。パスが標準の形でないときも検査しない。
fn destination_mismatch(inbox: &str, destinations_without_repo: &[String]) -> Option<String> {
    let base = basename(inbox);
    let in_path = base.strip_suffix(".jsonl").unwrap_or(&base);
    if !in_path.starts_with("github-com-") {
        return None;
    }
    destinations_without_repo.iter().find_map(|repo| {
        let slug = normalize_remote_url(&format!("https://github.com/{repo}"));
        (slug != in_path).then(|| {
            format!(
                "wrapup-stop-gate: --add: `\"repo\"` のない行の行き先(cwd のリポジトリ: {repo})と、渡した受け箱のパス({in_path})が食い違います。\
                 `\"repo\"` のない行は、cwd のリポジトリに追記されます(パスは見ません)。\
                 別のリポジトリへ追加するときは、JSON に `\"repo\": \"owner/repo\"` を書いてください"
            )
        })
    })
}

/// `--add`: `jq -ce .` でコンパクト化して 1 行(複数値なら値ごとに 1 行)追記する。
/// 行(JSON オブジェクト)に `ts` がなければ、今の時刻(JST の ISO 8601)を機械が追加する。
/// vault を宣言している機体では、行ごとに vault のノートへ追加する(Issue にはしない)。
/// 書けなかった行(題名がない・vault が書けない)は、従来どおり inbox の jsonl に残す。
pub fn add(inbox: &str, line: &str) -> Code {
    let compact = match parse_stream(line) {
        Ok(mut vals) if vals.last().is_some_and(json::truthy) => {
            let now = vault::jst_now();
            vals.iter_mut().for_each(|v| fill_missing_ts(v, &now));
            vals.iter().map(J::compact).collect::<Vec<_>>()
        }
        _ => {
            eprintln!("wrapup-stop-gate: --add: 不正な JSON です");
            return 64;
        }
    };
    // `"repo"` のない行の行き先(cwd のリポジトリ)を、渡されたパスと突き合わせる(F94)。
    let destinations: Vec<String> = compact
        .iter()
        .filter_map(|l| vault::parse_item(l).ok())
        .filter(|item| item.repo.is_empty())
        .map(|_| default_repo(&project_dir(), inbox))
        .collect();
    if let Some(msg) = destination_mismatch(inbox, &destinations) {
        eprintln!("{msg}");
        return 64;
    }
    let compact = match open_vault() {
        None => compact,
        Some(vault) => compact
            .into_iter()
            .filter(|l| match add_to_vault(&vault, inbox, l) {
                Ok(()) => false,
                Err(e) => {
                    eprintln!("issue-inbox: vault に書けない({e}); inbox の jsonl に退避する");
                    true
                }
            })
            .collect(),
    };
    if compact.is_empty() {
        return 0;
    }
    let compact = compact.join("\n");
    let dir = dirname(inbox);
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("mkdir: cannot create directory '{dir}': {e}");
        return 1;
    }
    let r = (|| -> std::io::Result<()> {
        let _l = lock(&format!("{inbox}.lock"))?;
        let mut f = File::options().create(true).append(true).open(inbox)?;
        f.write_all(format!("{compact}\n").as_bytes())
    })();
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("wrapup-stop-gate: {inbox}: {e}");
            1
        }
    }
}

/// 既に GitHub Issue にした気づきを、状態 `issued`(Issue の URL つき)のノートとして vault に残す。
/// retro の user-correction は feedback なので Inbox には流さず Issue にする(ADR-697)が、そのままだと
/// `signal`・`mechanism` がノートに載らず、兆候ごとの採用・却下の集計(ADR-1276 D6)に入らない。
/// 集計は `issued` を採用として数えるので、起票と同時にこのノートを残す。
///
/// `line` は `--add` と同じ 1 件の JSON(`title` 必須)。ノートのリポジトリは、行になければプロジェクトの
/// `origin`。vault を宣言していない機体では何もせず `Ok(false)`(jsonl の行は状態を持たず、
/// `issued` にすると取り除かれるだけなので、残す意味がない)。残したら `Ok(true)`。
pub fn add_issued(project: &str, line: &str, issue_number: u64) -> Result<bool, String> {
    let Some(vault) = open_vault() else {
        return Ok(false);
    };
    let mut item = vault::parse_item(line)?;
    if item.repo.is_empty() {
        item.repo = default_repo(project, &inbox_for(project));
    }
    let url = format!("https://github.com/{}/issues/{issue_number}", item.repo);
    let g = vault.lock().map_err(|e| e.to_string())?;
    vault::add_item(&g, &item, &vault::jst_today()).map_err(|e| e.to_string())?;
    vault::set_status(&g, &item.title, Some(&item.repo), "issued", &url)?;
    Ok(true)
}

/// プロジェクトの inbox の jsonl に残っている行を、vault のノートへ移す(vault を宣言している
/// 機体だけ)。読めない行と、vault に書けなかった行は jsonl に残す。移した行は
/// `<inbox>.filed.jsonl` に退避する。移した件数を返す。
pub fn drain_to_vault(project: &str) -> Result<usize, String> {
    let Some(vault) = open_vault() else {
        return Ok(0);
    };
    let inbox = inbox_for(project);
    if !non_empty_file(&inbox) {
        return Ok(0);
    }
    let repo = default_repo(project, &inbox);
    let _l = lock(&format!("{inbox}.lock")).map_err(|e| e.to_string())?;
    let orig = fs::read(&inbox).map_err(|e| e.to_string())?;
    let g = vault.lock().map_err(|e| e.to_string())?;
    let mut kept: Vec<&[u8]> = Vec::new();
    let mut moved: Vec<&[u8]> = Vec::new();
    let mut warned = false;
    for rec in split_lines(&orig) {
        let ok = std::str::from_utf8(rec)
            .map_err(|e| e.to_string())
            .and_then(vault::parse_item)
            .and_then(|mut item| {
                if item.repo.is_empty() {
                    item.repo = repo.clone();
                }
                vault::add_item(&g, &item, &vault::jst_today()).map_err(|e| e.to_string())
            });
        match ok {
            Ok(_) => moved.push(rec),
            Err(e) => {
                if !warned {
                    eprintln!("issue-inbox: jsonl の行を vault へ移せない({e}); 残す");
                    warned = true;
                }
                kept.push(rec);
            }
        }
    }
    if moved.is_empty() {
        return Ok(0);
    }
    let mut out: Vec<u8> = Vec::with_capacity(orig.len());
    for rec in &kept {
        out.extend_from_slice(rec);
        out.push(b'\n');
    }
    let mut filed: Vec<u8> = Vec::new();
    for rec in &moved {
        filed.extend_from_slice(rec);
        filed.push(b'\n');
    }
    File::options()
        .create(true)
        .append(true)
        .open(format!("{inbox}.filed.jsonl"))
        .and_then(|mut f| f.write_all(&filed))
        .map_err(|e| e.to_string())?;
    let (tmp, mut f) = tmp_sibling(&inbox).map_err(|e| e.to_string())?;
    f.write_all(&out).map_err(|e| e.to_string())?;
    drop(f);
    if let Ok(m) = fs::metadata(&inbox) {
        let _ = fs::set_permissions(&tmp, m.permissions());
    }
    fs::rename(&tmp, &inbox).map_err(|e| e.to_string())?;
    Ok(moved.len())
}

/// awk の `$0 == ENVIRON["TARGET"]`: 両辺が数値に見えれば数値比較、それ以外は文字列比較。
fn awk_eq(a: &[u8], b: &str) -> bool {
    fn num(s: &[u8]) -> Option<f64> {
        let s = std::str::from_utf8(s).ok()?;
        let t = s.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\n');
        let body = t.strip_prefix(['+', '-']).unwrap_or(t);
        let ok = !body.is_empty() && {
            let (mant, exp) = match body.find(['e', 'E']) {
                Some(i) => (&body[..i], Some(&body[i + 1..])),
                None => (body, None),
            };
            let mut it = mant.splitn(2, '.');
            let ip = it.next().unwrap_or("");
            let fp = it.next();
            let digits = |x: &str| x.bytes().all(|c| c.is_ascii_digit());
            digits(ip)
                && fp.is_none_or(digits)
                && !(ip.is_empty() && fp.is_none_or(str::is_empty))
                && exp.is_none_or(|e| {
                    let e = e.strip_prefix(['+', '-']).unwrap_or(e);
                    !e.is_empty() && digits(e)
                })
        };
        if ok {
            t.parse().ok()
        } else {
            None
        }
    }
    match (num(a), num(b.as_bytes())) {
        (Some(x), Some(y)) => x == y,
        _ => a == b.as_bytes(),
    }
}

fn tmp_sibling(base: &str) -> std::io::Result<(String, File)> {
    use std::os::unix::fs::OpenOptionsExt;
    const AL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ ((std::process::id() as u64) << 32);
    for _ in 0..100 {
        let mut s = String::new();
        for _ in 0..6 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            s.push(AL[(seed >> 33) as usize % AL.len()] as char);
        }
        let p = format!("{base}.{s}");
        match File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)
        {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("mktemp: too many collisions"))
}

/// `--mark-filed`: 行全体が一致する先頭 1 行だけを削除し、削除行を
/// `<inbox>.filed.jsonl` に退避する(#297)。
pub fn mark_filed(inbox: &str, line: &str) -> Code {
    if !Path::new(inbox).is_file() {
        return 0;
    }
    let r = (|| -> std::io::Result<()> {
        let _l = lock(&format!("{inbox}.lock"))?;
        let orig = fs::read(inbox)?;
        let mut out: Vec<u8> = Vec::with_capacity(orig.len() + 1);
        let mut done = false;
        for rec in split_lines(&orig) {
            if !done && awk_eq(rec, line) {
                done = true;
                continue;
            }
            out.extend_from_slice(rec);
            out.push(b'\n');
        }
        let (tmp, mut f) = tmp_sibling(inbox)?;
        f.write_all(&out)?;
        drop(f);
        if out == orig {
            let _ = fs::remove_file(&tmp);
        } else {
            File::options()
                .create(true)
                .append(true)
                .open(format!("{inbox}.filed.jsonl"))?
                .write_all(format!("{line}\n").as_bytes())?;
            if let Ok(m) = fs::metadata(inbox) {
                let _ = fs::set_permissions(&tmp, m.permissions());
            }
            fs::rename(&tmp, inbox)?;
        }
        Ok(())
    })();
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("wrapup-stop-gate: {inbox}: {e}");
            1
        }
    }
}

/// `--check-dup <title> [repo]`: 0 = 重複なし / 1 = 同名 open Issue あり
/// (その Issue 番号を stdout に 1 行出す。再発コメントの宛先) /
/// 3 = 判定不能(gh 失敗・タイムアウト。理由は stderr、#606)。
pub fn check_dup(self_path: &str, title: &str, repo: &str) -> Code {
    lookup(self_path, title, repo, std::time::Duration::from_secs(10))
}

fn lookup(self_path: &str, title: &str, repo: &str, limit: std::time::Duration) -> Code {
    let mut c = Command::new("gh");
    c.args(["issue", "list"]);
    if !repo.is_empty() {
        c.args(["-R", repo]);
    }
    c.args([
        "--state",
        "open",
        "--search",
        &format!("in:title {title}"),
        "--json",
        "number,title",
    ]);
    // Existing process-group timeout; seekable captures also avoid pipe-buffer stalls.
    let output = (|| -> std::io::Result<_> {
        let mut stdout = tempfile::tempfile()?;
        let mut stderr = tempfile::tempfile()?;
        c.stdin(Stdio::null())
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?);
        let mut child = process_control::spawn_group(&mut c)?;
        let status = process_control::wait_with_timeout(&mut child, limit);
        stdout.rewind()?;
        stderr.rewind()?;
        let mut out = String::new();
        let mut err = String::new();
        stdout.read_to_string(&mut out)?;
        stderr.read_to_string(&mut err)?;
        Ok((status, out, err))
    })();
    let (status, stdout, stderr) = match output {
        Ok(output) => output,
        Err(error) => {
            eprintln!("check-dup: gh issue list failed: {self_path}: {error}");
            return 3;
        }
    };
    let Some(status) = status else {
        eprintln!(
            "check-dup: gh issue list timed out after {} seconds; inbox retained",
            limit.as_secs()
        );
        return 3;
    };
    if !status.success() {
        let err = stderr.replace('\n', " ");
        eprintln!("check-dup: gh issue list failed: {err}");
        return 3;
    }
    // jq -e --arg t "$title" 'any(.[]; .title == $t)'
    let Ok(vals) = parse_stream(stdout.trim_end_matches('\n')) else {
        return 0;
    };
    let mut last = None;
    let mut dup_number = None;
    for v in &vals {
        let items: Vec<&J> = match v {
            J::Arr(a) => a.iter().collect(),
            J::Obj(m) => m.iter().map(|(_, x)| x).collect(),
            _ => return 0, // `.[]` できない → jq エラー
        };
        let mut hit = false;
        dup_number = None;
        for it in items {
            match json::index(it, "title") {
                Some(J::Str(s)) if s == title => {
                    hit = true;
                    if let Some(J::Num(n)) = json::index(it, "number") {
                        dup_number = Some(n.clone());
                    }
                    break;
                }
                Some(_) => {}
                None => return 0, // `.title` できない → jq エラー
            }
        }
        last = Some(hit);
    }
    if last == Some(true) {
        if let Some(n) = dup_number {
            println!("{n}");
        }
        1
    } else {
        0
    }
}

/// `--stamp-feedback-session <session_id>`: セッション境界の stamp を作る(#328)。
pub fn stamp_feedback_session(session_id: &str) {
    let dir = feedback_stamp_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    let _ = File::create(feedback_stamp_file(session_id));
}

fn feedback_stamp_dir() -> String {
    process_env::var_nonempty("WRAPUP_FEEDBACK_STAMP_DIR").unwrap_or_else(|| {
        format!(
            "{}/.claude/wrapup-stop-gate/feedback-session",
            process_env::home().display()
        )
    })
}

fn feedback_memory_root() -> String {
    process_env::var_nonempty("WRAPUP_FEEDBACK_MEMORY_DIR")
        .unwrap_or_else(|| format!("{}/.claude/projects", process_env::home().display()))
}

pub fn feedback_stamp_file(session_id: &str) -> String {
    format!(
        "{}/{}.stamp",
        feedback_stamp_dir(),
        agent_session::ledger::sanitize_session_id(session_id)
    )
}

/// `find ROOT -type f -path '*/memory/*.md' -newer STAMP` の `-path` 部分。
fn memory_md_path(p: &str) -> bool {
    // `*` は `/` にも一致する: 最初の "/memory/" の後ろに ".md" で終わる残りがあればよい
    p.ends_with(".md") && p.find("/memory/").is_some_and(|i| i + 8 + 3 <= p.len())
}

/// `^[[:space:]]*type:[[:space:]]*feedback[[:space:]]*$` に一致する行があるか。
fn has_feedback_type(content: &[u8]) -> bool {
    let sp = |c: &u8| matches!(c, b' ' | b'\t' | b'\r' | b'\x0b' | b'\x0c');
    split_lines(content).into_iter().any(|l| {
        let mut i = 0;
        while i < l.len() && sp(&l[i]) {
            i += 1;
        }
        let Some(rest) = l[i..].strip_prefix(b"type:") else {
            return false;
        };
        let mut j = 0;
        while j < rest.len() && sp(&rest[j]) {
            j += 1;
        }
        let Some(tail) = rest[j..].strip_prefix(b"feedback") else {
            return false;
        };
        tail.iter().all(sp)
    })
}

/// frontmatter(先頭の `---` から次の `---` まで)にある `originSessionId: <id>` の値。
/// auto memory は `metadata:` の下に `originSessionId` を持つ(書いたセッションの id)。
/// frontmatter がない・欄がない・空のときは `None`(本文中の同じ語は読まない)。
fn origin_session_id(content: &[u8]) -> Option<String> {
    let lines = split_lines(content);
    let is_fence = |l: &[u8]| l.strip_suffix(b"\r").unwrap_or(l) == b"---";
    if !lines.first().is_some_and(|l| is_fence(l)) {
        return None;
    }
    for l in &lines[1..] {
        if is_fence(l) {
            return None;
        }
        let s = String::from_utf8_lossy(l);
        if let Some(v) = s.trim().strip_prefix("originSessionId:") {
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}

/// `#[0-9]+` を含むか。
fn has_issue_ref(content: &[u8]) -> bool {
    content
        .windows(2)
        .any(|w| w[0] == b'#' && w[1].is_ascii_digit())
}

/// 今セッション中に更新され `#N` 参照を持たない `type: feedback` の auto memory
/// を、find と同じ順(ディレクトリの読み出し順・前順)で列挙する。stamp がない・
/// root がなければ空(判定不能は黙って何もしない側に倒す)。
/// 更新時刻だけでは別セッションが書いたメモリも拾うので、frontmatter に `originSessionId` が
/// あって今のセッションと違うものは除く(欄がない古いメモリは、従来どおり更新時刻だけで帰属させる)。
pub fn unlinked_feedback_memories(session_id: &str) -> Vec<String> {
    feedback_memories(session_id, true)
}

/// 今セッション中に更新された `type: feedback` の auto memory(`#N` の有無を問わない)。
/// レトロが「更新した feedback memory は行に引かれているか」を突き合わせるのに使う。
pub fn updated_feedback_memories(session_id: &str) -> Vec<String> {
    feedback_memories(session_id, false)
}

fn feedback_memories(session_id: &str, only_unlinked: bool) -> Vec<String> {
    let stamp = feedback_stamp_file(session_id);
    if !Path::new(&stamp).is_file() {
        return Vec::new();
    }
    let root = feedback_memory_root();
    if !Path::new(&root).is_dir() {
        return Vec::new();
    }
    let Ok(since) = fs::metadata(&stamp).and_then(|m| m.modified()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(&root, &mut |path, md| {
        if md.is_file() && memory_md_path(path) && md.modified().is_ok_and(|t| t > since) {
            if let Ok(content) = fs::read(path) {
                let by_other_session =
                    origin_session_id(&content).is_some_and(|id| id != session_id);
                if !by_other_session
                    && has_feedback_type(&content)
                    && (!only_unlinked || !has_issue_ref(&content))
                {
                    out.push(path.to_string());
                }
            }
        }
    });
    out
}

/// find の前順走査(symlink は辿らない、読めないディレクトリは黙って飛ばす)。
fn walk(path: &str, f: &mut dyn FnMut(&str, &fs::Metadata)) {
    let Ok(md) = fs::symlink_metadata(path) else {
        return;
    };
    f(path, &md);
    if !md.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(path) else {
        return;
    };
    for e in rd.flatten() {
        let child = format!(
            "{}/{}",
            path.strip_suffix('/').unwrap_or(path),
            e.file_name().to_string_lossy()
        );
        walk(&child, f);
    }
}

// ---------------------------------------------------------------------------
// 指示文

pub fn attribution() -> (String, String) {
    (
        process_env::var_nonempty("ATTRIBUTION_AGENT_NAME").unwrap_or_else(|| "Claude Code".into()),
        process_env::var_nonempty("ATTRIBUTION_AGENT_URL")
            .unwrap_or_else(|| "https://claude.com/claude-code".into()),
    )
}

/// Stop の指示。更新した feedback memory に `#N` 参照がないものだけを示す(気づきは
/// 起票を求めない。ADR-1136)。
fn stop_message(unlinked: &[String]) -> String {
    let list: String = unlinked.iter().map(|p| format!("  - {p}\n")).collect();
    format!(
        "<hook-directive source=\"wrapup-stop-gate\" kind=\"feedback-memory\">\n\
         {n} type: feedback auto memory file(s) updated in this session have no Issue\n\
         reference (#N):\n\
         {list}\
         File general working-policy feedback (not project-specific, not sensitive) as a\n\
         GitHub Issue by default, then add #N to the body of the memory file (shared\n\
         AGENTS.md 「ユーザーからのフィードバックは不可視なローカルメモに閉じ込めない」,\n\
         config/claude/CLAUDE.md 「フィードバックの Issue 化」). Project-specific content\n\
         that does not generalize, or sensitive content (credentials, incidents, personal data), is\n\
         exempt.\n\
         </hook-directive>",
        n = unlinked.len()
    )
}

// ---------------------------------------------------------------------------
// hook 本体

pub use agent_session::legacy_input::{read_hook_stdin, HookJson};

use git_repository::raw as git_ok;

// ---------------------------------------------------------------------------
// 裁定の入口: open な気づきの一覧と、状態の変更(my-cleanup が使う)

/// `--repo R` / `--reason R` / `--json` と位置引数に分けたもの。
struct Flags<'a> {
    pos: Vec<&'a str>,
    repo: Option<&'a str>,
    json: bool,
    /// `--set-status ... dropped` の却下の理由(語彙 codify-signals の `drop_reasons`)。
    reason: Option<&'a str>,
}

fn split_flags(args: &[String]) -> Flags<'_> {
    let mut f = Flags {
        pos: Vec::new(),
        repo: None,
        json: false,
        reason: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--repo" => f.repo = it.next().map(String::as_str),
            "--reason" => f.reason = it.next().map(String::as_str),
            "--json" => f.json = true,
            other => f.pos.push(other),
        }
    }
    f
}

/// vault のない機体で、気づきを指す ID(`--list-open --json` の `note`)。vault のノート名と同じく、
/// repo と題名から決まる短いハッシュで、`--set-status` の第 1 引数に渡せる。
fn jsonl_id(repo: &str, title: &str) -> String {
    format!(
        "jsonl:{}",
        vault_note::short_hash(&format!("{repo}\0{title}"))
    )
}

/// jsonl の行を、vault の open なノートと同じ形(行 1 つ = 再発 1 回)で見せる。
fn jsonl_open(project: &str, repo: Option<&str>) -> Vec<(vault::OpenNote, String)> {
    let inbox = inbox_for(project);
    let default = default_repo(project, &inbox);
    let Ok(bytes) = fs::read(&inbox) else {
        return Vec::new();
    };
    split_lines(&bytes)
        .into_iter()
        .filter_map(|rec| {
            let line = String::from_utf8_lossy(rec).into_owned();
            let item = vault::parse_item(&line).ok()?;
            let repo_of = if item.repo.is_empty() {
                default.clone()
            } else {
                item.repo.clone()
            };
            if repo.is_some_and(|r| r != repo_of) {
                return None;
            }
            let date = if item.ts.len() >= 10 {
                item.ts[..10].to_string()
            } else {
                String::new()
            };
            let row = format!("- {date} {}", item.detail).trim_end().to_string();
            // vault のない機体のノートの代わりの ID。題名の完全一致でなく、これで指せる。
            let id = jsonl_id(&repo_of, &item.title);
            Some((
                vault::OpenNote {
                    note: id,
                    title: item.title,
                    repo: repo_of,
                    first_seen: date,
                    rows: vec![row],
                    signal: item.signal,
                    mechanism: item.mechanism,
                    existing: item.existing,
                },
                line,
            ))
        })
        .collect()
}

/// `--list-open [--repo R] [--json]`: 状態が open の気づきを、再発の行数の多い順に出す。
/// vault を宣言していれば vault のノート、なければ inbox の jsonl(1 行 = 1 回)。
/// vault の絶対パスは出さない(`note` は vault からの相対パス)。
type OpenRow = (vault::OpenNote, &'static str, Option<String>);

/// open な気づきの行(vault のノート、vault のない機体では inbox の jsonl)。
fn open_rows(project: &str, repo: Option<&str>) -> Result<Vec<OpenRow>, String> {
    let _ = drain_to_vault(project);
    match open_vault() {
        Some(v) => v
            .lock()
            .and_then(|g| vault::list_open(&g, repo))
            .map_err(|e| e.to_string())
            .map(|l| l.into_iter().map(|n| (n, "vault", None)).collect()),
        None => Ok(jsonl_open(project, repo)
            .into_iter()
            .map(|(n, line)| (n, "jsonl", Some(line)))
            .collect()),
    }
}

/// `--list-open --json` の配列。
fn open_rows_json(rows: &[OpenRow]) -> serde_json::Value {
    serde_json::Value::Array(
        rows.iter()
            .map(|(n, source, line)| {
                serde_json::json!({
                    "title": n.title, "repo": n.repo, "count": n.rows.len(),
                    "first_seen": n.first_seen, "rows": n.rows, "note": n.note,
                    "signal": n.signal, "mechanism": n.mechanism, "existing": n.existing,
                    "source": source, "line": line,
                })
            })
            .collect(),
    )
}

/// 失効(lapsed)した気づきの行。`lapsed` は vault にだけある状態で、jsonl(1 行 = 1 回)の機体では何もない。
fn lapsed_rows(project: &str, repo: Option<&str>) -> Result<Vec<OpenRow>, String> {
    let _ = drain_to_vault(project);
    match open_vault() {
        Some(v) => v
            .lock()
            .and_then(|g| vault::list_lapsed(&g, repo))
            .map_err(|e| e.to_string())
            .map(|l| l.into_iter().map(|n| (n, "vault", None)).collect()),
        None => Ok(Vec::new()),
    }
}

fn list_open_cmd(args: &[String]) -> Code {
    list_cmd(args, false)
}

/// `--list-lapsed [--repo R] [--json]`: 状態が lapsed(open の放置が失効した)の気づきを、`--list-open` と同じ形で出す。
/// `/my-cleanup` は `--list-open` だけを読むので、失効したものはここで見る。
fn list_lapsed_cmd(args: &[String]) -> Code {
    list_cmd(args, true)
}

/// `--list-open` と `--list-lapsed` の共通の本体。`lapsed` が真なら lapsed のノート、偽なら open のノート。
fn list_cmd(args: &[String], lapsed: bool) -> Code {
    let flag = if lapsed {
        "--list-lapsed"
    } else {
        "--list-open"
    };
    let Flags { repo, json, .. } = split_flags(args);
    let project = project_dir();
    let listed = if lapsed {
        lapsed_rows(&project, repo)
    } else {
        open_rows(&project, repo)
    };
    let rows = match listed {
        Ok(r) => r,
        Err(e) => {
            eprintln!("issue-inbox: {flag}: {e}");
            return 1;
        }
    };
    if json {
        println!("{}", open_rows_json(&rows));
    } else {
        for (n, _, _) in &rows {
            println!("{}\t{}\t{}", n.rows.len(), n.repo, n.title);
        }
    }
    0
}

/// 母集団の取得: open な Issue(除外ラベルを除く)。`--limit` と同数が返ったら打ち切りの可能性があるので、
/// limit を倍にして取り直す(`/my-cleanup` §1)。
fn fetch_population(repo: &str) -> Result<Vec<collect::Pop>, String> {
    let mut limit = 500usize;
    loop {
        let text = github_command::exec::gh_ok(&[
            "issue",
            "list",
            "-R",
            repo,
            "--state",
            "open",
            "--limit",
            &limit.to_string(),
            "--json",
            "number,title,labels,updatedAt",
        ])
        .ok_or_else(|| format!("gh issue list -R {repo} が失敗した(認証・ネットワーク)"))?;
        let all: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Issue の一覧を読めない: {e}"))?;
        if all.as_array().is_some_and(|a| a.len() >= limit) && limit < 8000 {
            limit *= 2;
            continue;
        }
        return collect::parse_population(&text);
    }
}

/// open な PR の一覧(変えるファイルつき)。`--limit` と同数が返ったら、打ち切りの可能性があるので倍にして取り直す。
fn fetch_prs(repo: &str) -> Result<Vec<collect::Pr>, String> {
    let mut limit = 100usize;
    loop {
        let text = github_command::exec::gh_ok(&[
            "pr",
            "list",
            "-R",
            repo,
            "--state",
            "open",
            "--limit",
            &limit.to_string(),
            "--json",
            "number,title,headRefName,updatedAt,files",
        ])
        .ok_or_else(|| format!("gh pr list -R {repo} が失敗した(認証・ネットワーク)"))?;
        let prs = collect::parse_prs(&text)?;
        if prs.len() >= limit && limit < 1600 {
            limit *= 2;
            continue;
        }
        return Ok(prs);
    }
}

/// 収集の入力(リポジトリと保存先)を解く。リポジトリは `--repo` か、作業ディレクトリの remote。
fn collect_target(args: &[String]) -> Result<(String, std::path::PathBuf), String> {
    let Flags { pos, repo, .. } = split_flags(args);
    let dir = pos
        .first()
        .ok_or("usage: issue-inbox --collect <dir> [--repo R]")?;
    let project = project_dir();
    let repo = match repo {
        Some(r) => r.to_string(),
        None => default_repo(&project, &inbox_for(&project)),
    };
    if repo.is_empty() {
        return Err("リポジトリを決められない(--repo owner/repo を渡す)".into());
    }
    Ok((repo, std::path::PathBuf::from(dir)))
}

fn write_json(path: &Path, v: &serde_json::Value) -> Result<(), String> {
    fs::write(
        path,
        format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default()),
    )
    .map_err(|e| format!("{} を書けない: {e}", path.display()))
}

fn read_json(path: &Path) -> Result<serde_json::Value, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("{} を読めない: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} を読めない: {e}", path.display()))
}

/// `--collect <dir> [--repo R]`: open な Issue と open な気づきを、`<dir>` に保存する。
fn collect_cmd(args: &[String]) -> Code {
    let run = || -> Result<(), String> {
        let (repo, dir) = collect_target(args)?;
        let pop = fetch_population(&repo)?;
        let rows = open_rows(&project_dir(), Some(&repo))?;
        fs::create_dir_all(&dir).map_err(|e| format!("{} を作れない: {e}", dir.display()))?;
        write_json(
            &dir.join("population.json"),
            &collect::population_json(&pop),
        )?;
        write_json(&dir.join("findings.json"), &open_rows_json(&rows))?;
        let prs = fetch_prs(&repo)?;
        write_json(&dir.join("prs.json"), &collect::prs_json(&prs))?;
        println!(
            "collected: {} issue(s), {} finding(s), {} open PR(s) -> {}",
            pop.len(),
            rows.len(),
            prs.len(),
            dir.display()
        );
        Ok(())
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("issue-inbox: --collect: {e}");
            1
        }
    }
}

/// `--collect-diff <dir> [--repo R] [--touches PATH]…`: 取り直して、保存した結果との差分だけを出す。差分が
/// なければ `no changes`(終了コード 0)、あれば差分の行(終了コード 1)。保存した結果は書き換えない。
///
/// 差分は、Issue・気づきに加えて、open な PR(`prs.json`が保存してあれば)の増減と更新を含む。
/// `--touches` は、計画が触るファイル(`/` で終わるか、中にファイルがあるディレクトリでもよい)で、それを
/// 変える open な PR を `!` の行で出す(別のセッションの PR や、前日の未マージの積みが、同じ文書を書き換えている
/// ことは、Issue の更新日時にも default branch の先頭にも現れない。#1561)。
fn collect_diff_cmd(args: &[String]) -> Code {
    let run = || -> Result<bool, String> {
        let mut touches: Vec<String> = Vec::new();
        let mut rest: Vec<String> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--touches" => touches.push(
                    it.next()
                        .filter(|v| !v.starts_with("--"))
                        .ok_or("--touches には、計画が触るパスを渡す")?
                        .clone(),
                ),
                _ => rest.push(a.clone()),
            }
        }
        let (repo, dir) = collect_target(&rest)?;
        let old_pop = collect::read_population(&read_json(&dir.join("population.json"))?)?;
        let old_findings = collect::read_findings(&read_json(&dir.join("findings.json"))?)?;
        let new_pop = fetch_population(&repo)?;
        let rows = open_rows(&project_dir(), Some(&repo))?;
        let new_findings = collect::read_findings(&open_rows_json(&rows))?;
        let mut lines = collect::diff_population(&old_pop, &new_pop);
        lines.extend(collect::diff_findings(&old_findings, &new_findings));
        let new_prs = fetch_prs(&repo)?;
        // 保存した PR の一覧がない(PR の収集を追加する前の保存)ときは、PR の増減は出さない(重なりだけ見る)。
        if let Ok(old) = read_json(&dir.join("prs.json")) {
            lines.extend(collect::diff_prs(&collect::read_prs(&old)?, &new_prs));
        }
        lines.extend(collect::overlapping(&new_prs, &touches));
        if lines.is_empty() {
            println!("no changes");
            return Ok(false);
        }
        for l in lines {
            println!("{l}");
        }
        Ok(true)
    };
    match run() {
        Ok(false) => 0,
        Ok(true) => 1,
        Err(e) => {
            eprintln!("issue-inbox: --collect-diff: {e}");
            2
        }
    }
}

/// `--adjudication-items <dir> [--classify <file>] [--rec <file>] [--label L]`: 保存した 2 つの JSON から、
/// 裁定ページの入力(`<dir>/items.json`)を作る。`build.sh --data <dir>/items.json --out <page.html>` に渡す。
///
/// 推奨は 2 つの入口がある。`--classify` は、在庫の分類(項目の id → `{disposition, automatable?, bundle?, why?,
/// when?}`)から、語彙の閉じた表で推奨(`rec_option`・`rec`)を作る(`collect::recs_from_classification`)。
/// `--rec` は、項目の id → `{rec_option, rec, why, when}` を直接渡す。両方あるときは、同じ id では `--rec` が勝つ
/// (分類から作った推奨を、項目ごとに手で直せる)。
fn adjudication_items_cmd(args: &[String]) -> Code {
    let run = || -> Result<std::path::PathBuf, String> {
        const USAGE: &str =
            "usage: issue-inbox --adjudication-items <dir> [--classify <file>] [--rec <file>] [--label L]";
        let mut rec_path: Option<&str> = None;
        let mut classify_path: Option<&str> = None;
        let mut label: Option<&str> = None;
        let mut rest: Vec<String> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--rec" => rec_path = it.next().map(String::as_str),
                "--classify" => classify_path = it.next().map(String::as_str),
                "--label" => label = it.next().map(String::as_str),
                _ => rest.push(a.clone()),
            }
        }
        let dir = std::path::PathBuf::from(rest.first().ok_or(USAGE)?);
        let pop = collect::read_population(&read_json(&dir.join("population.json"))?)?;
        let findings = collect::read_findings(&read_json(&dir.join("findings.json"))?)?;
        let from_cls = classify_path
            .map(|p| collect::recs_from_classification(&read_json(Path::new(p))?))
            .transpose()?;
        let from_rec = rec_path.map(|p| read_json(Path::new(p))).transpose()?;
        let recs = match (from_cls, from_rec) {
            (Some(c), Some(r)) => Some(collect::overlay_recs(c, &r)),
            (c, r) => c.or(r),
        };
        let label = label
            .map(str::to_string)
            .unwrap_or_else(|| format!("my-cleanup {}", civil_time::jst_today()));
        let items = collect::items_json(&label, &pop, &findings, recs.as_ref());
        let out = dir.join("items.json");
        write_json(&out, &items)?;
        Ok(out)
    };
    match run() {
        Ok(out) => {
            println!("{}", out.display());
            0
        }
        Err(e) => {
            eprintln!("issue-inbox: --adjudication-items: {e}");
            1
        }
    }
}

/// `--inventory <dir> --map <file> [--title-chars N]`: 保存した母集団(`population.json`・`findings.json`)と、
/// 処分の対応表(項目 → 処分の文。気づきは `F<番号>`、Issue は `#<番号>`)から、計画の `## 要求インベントリ` の行
/// (`- Rn: … — 段N で実装`)を標準出力に出す。同じ処分の項目は 1 行にまとめる。母集団の全件が対応表にちょうど 1 回ずつ
/// あることを検査し、抜け・母集団にない項目・空の処分があれば、理由を並べて終了コード 1(何も出さない)。手で組むと、
/// 抜けと二重が出た(F9)。
fn inventory_cmd(args: &[String]) -> Code {
    let run = || -> Result<Vec<String>, String> {
        const USAGE: &str = "usage: issue-inbox --inventory <dir> --map <file> [--title-chars N]";
        let (mut map_path, mut chars): (Option<&str>, usize) = (None, 40);
        let mut rest: Vec<String> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--map" => map_path = it.next().map(String::as_str),
                "--title-chars" => {
                    chars = it
                        .next()
                        .and_then(|n| n.parse().ok())
                        .ok_or("--title-chars には数を渡してください")?;
                }
                _ => rest.push(a.clone()),
            }
        }
        let dir = std::path::PathBuf::from(rest.first().ok_or(USAGE)?);
        let pop = collect::read_population(&read_json(&dir.join("population.json"))?)?;
        let findings = collect::read_findings(&read_json(&dir.join("findings.json"))?)?;
        let map = read_json(Path::new(map_path.ok_or(USAGE)?))?;
        let map = map
            .as_object()
            .ok_or("対応表が、項目から処分への写し(オブジェクト)でない")?;
        collect::inventory(&findings, &pop, map, chars).map_err(|p| p.join("\n"))
    };
    match run() {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("issue-inbox: --inventory: {e}");
            1
        }
    }
}

/// `--set-status <title> <fixed|issued|dropped> [url] [--repo R] [--reason R]`: 気づきの状態を変える。
/// vault では frontmatter だけを書き換える。jsonl の機体では、その行を取り除く
/// (`<inbox>.filed.jsonl` に退避)。
///
/// `--reason` は `dropped` のときだけの、閉じた却下の理由(`semantic-judgment` など)。as-code 化の
/// 候補(`signal` を持つノート)を捨てるときは必須で、兆候ごとの採用・却下を後から数える元になる。
/// 理由は vault のノートにだけ残る(jsonl の機体では、行を取り除くので記録先がない)。
fn set_status_cmd(self_path: &str, args: &[String]) -> Code {
    let Flags {
        pos, repo, reason, ..
    } = split_flags(args);
    let (Some(title), Some(status)) = (pos.first(), pos.get(1)) else {
        return usage_error(
            self_path,
            &Usage {
                param: 2,
                text: "usage: issue-inbox --set-status <title> <fixed|issued|dropped> [url] [--repo R] [--reason R]",
            },
        );
    };
    let url = pos.get(2).copied().unwrap_or("");
    if let Some(v) = open_vault() {
        let r = v
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|g| vault::set_status_with_reason(&g, title, repo, status, url, reason));
        return match r {
            Ok(note) => {
                println!("{note}");
                0
            }
            Err(e) => {
                eprintln!("issue-inbox: --set-status: {e}");
                1
            }
        };
    }
    if !["fixed", "issued", "dropped"].contains(status) {
        eprintln!(
            "issue-inbox: --set-status: 状態は fixed | issued | dropped のいずれか: {status}"
        );
        return 1;
    }
    let project = project_dir();
    let hit = jsonl_open(&project, repo)
        .into_iter()
        .find(|(n, _)| n.title == *title || n.note == *title);
    match hit {
        Some((_, line)) => mark_filed(&inbox_for(&project), &line),
        None => {
            eprintln!("issue-inbox: --set-status: 該当する行がない: {title}");
            1
        }
    }
}

/// `--sweep [--dry-run] [--as-of YYYY-MM-DD]`: 状態が `open` のまま、最後の行から
/// [`vault::LAPSE_AFTER_DAYS`] 日以上たった気づきを、全リポジトリについて `lapsed` にする(ADR-1381)。
/// 日次の timer(`promotion-detect`)が同じ関数を呼ぶ。`--dry-run` は何も書かず、なるものを数えるだけ。
/// `--as-of` は日付を差し替える見積り用で、`--dry-run` と一緒にだけ使える。繰り返しても二重に書かない。
/// vault を宣言していない機体では何もしない(jsonl の行は状態を持たない)。
fn sweep_cmd(args: &[String]) -> Code {
    let mut dry_run = false;
    let mut as_of: Option<&str> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--as-of" => match it.next() {
                Some(d) => as_of = Some(d),
                None => {
                    eprintln!("issue-inbox: --sweep: --as-of に日付(YYYY-MM-DD)が必要");
                    return 1;
                }
            },
            other => {
                eprintln!("issue-inbox: --sweep: 未知の引数: {other}");
                return 1;
            }
        }
    }
    if as_of.is_some() && !dry_run {
        eprintln!("issue-inbox: --sweep: --as-of は --dry-run と一緒にだけ使える");
        return 1;
    }
    let Some(v) = open_vault() else {
        println!("sweep: vault を宣言していない機体なので、対象なし");
        return 0;
    };
    let today = as_of.map_or_else(vault::jst_today, str::to_string);
    let r = v
        .lock()
        .and_then(|g| {
            let open = vault::list_open(&g, None)?.len();
            vault::sweep(&g, &today, dry_run).map(|l| (open, l))
        })
        .map_err(|e| e.to_string());
    match r {
        Ok((open, lapsed)) => {
            for l in &lapsed {
                println!("{}\t{}\t{}\t{}", l.age_days, l.last_seen, l.repo, l.title);
            }
            println!(
                "sweep: {today} 時点で open {open} 件のうち、{} 件が{}({} 日以上)",
                lapsed.len(),
                if dry_run {
                    "失効の対象"
                } else {
                    "失効した"
                },
                vault::LAPSE_AFTER_DAYS
            );
            0
        }
        Err(e) => {
            eprintln!("issue-inbox: --sweep: {e}");
            1
        }
    }
}

/// このプロジェクトの、まだ裁定していない気づきの件数(vault の open なノート + jsonl の行)。
/// SessionStart が掲示する。数えられないときは 0。
pub fn pending_count(project: &str) -> usize {
    let inbox = inbox_for(project);
    let jsonl = if non_empty_file(&inbox) {
        newline_count(&inbox)
    } else {
        0
    };
    let in_vault = open_vault()
        .and_then(|v| {
            let repo = default_repo(project, &inbox);
            v.lock()
                .ok()
                .and_then(|g| vault::list_open(&g, Some(&repo)).ok())
        })
        .map_or(0, |l| l.len());
    jsonl + in_vault
}

/// このプロジェクトの、まだ裁定していない気づきのうち、最後の行(初出か再発)からいちばん日数がたっている
/// ものの経過日数(JST の `today`)。vault の open なノートだけを見る。jsonl の行は状態も時計も持たないので
/// 数えず、vault がない機体・数えられないときは `None`。
/// 片付けの提案の判定が使う。失効(`vault::sweep`)と同じ時計。
pub fn pending_oldest_age_days(project: &str, today: &str) -> Option<i64> {
    let inbox = inbox_for(project);
    let repo = default_repo(project, &inbox);
    let vault = open_vault()?;
    let g = vault.lock().ok()?;
    vault::oldest_open_age_days(&g, Some(&repo), today)
        .ok()
        .flatten()
}

/// usage エラーを bash に似せて出す(`<self>: <n>: usage: ...`、exit 1)。
pub fn usage_error(self_path: &str, u: &Usage) -> Code {
    eprintln!("{self_path}: {}: {}", u.param, u.text);
    1
}

/// argv(先頭は除く)で分岐する gate の main。
pub fn gate_main(self_path: &str, args: &[String]) -> Code {
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let need = |i: usize, text: &'static str| -> Result<&str, Code> {
        let v = arg(i);
        if v.is_empty() {
            Err(usage_error(self_path, &Usage { param: i + 1, text }))
        } else {
            Ok(v)
        }
    };
    let run = || -> Result<Code, Code> {
        Ok(match arg(0) {
            "--prepare-vault" => {
                let path = need(
                    1,
                    "usage: issue-inbox --prepare-vault <absolute-path> [--initialize]",
                )?;
                if args.len() > 3 || (args.len() == 3 && arg(2) != "--initialize") {
                    return Ok(1);
                }
                match vault_init::prepare(Path::new(path), arg(2) == "--initialize") {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("issue-inbox: vault preparation failed: {e}");
                        1
                    }
                }
            }
            "--inbox-path" => {
                let p = need(1, "usage: wrapup-stop-gate.sh --inbox-path <project-dir>")?;
                print!("{}", inbox_for(p));
                0
            }
            "--migrate" => {
                let p = need(1, "usage: wrapup-stop-gate.sh --migrate <project-dir>")?;
                match migrate_legacy_inbox(p)
                    .map_err(|e| e.to_string())
                    .and_then(|()| drain_to_vault(p))
                {
                    Ok(_) => 0,
                    Err(e) => {
                        eprintln!("wrapup-stop-gate: --migrate: {e}");
                        1
                    }
                }
            }
            "--stamp-feedback-session" => {
                let sid = need(
                    1,
                    "usage: wrapup-stop-gate.sh --stamp-feedback-session <session_id>",
                )?;
                stamp_feedback_session(sid);
                0
            }
            "--add" => {
                let inbox = need(1, "usage: wrapup-stop-gate.sh --add <inbox> <json>")?;
                let line = need(2, "usage: wrapup-stop-gate.sh --add <inbox> <json>")?;
                // 行き先のリポジトリは JSON の "repo" で決まる。`--repo` などの余分な引数を黙って捨てると、
                // 別のリポジトリのノートに追記されても気づけない(読み戻して初めて分かった)ので、止める。
                if args.len() > 3 {
                    eprintln!(
                        "wrapup-stop-gate: --add: 余分な引数があります({})。--add は <inbox> <json> だけを取ります。\
                         行き先のリポジトリは、JSON の \"repo\" に \"owner/repo\" で書いてください",
                        args[3..].join(" ")
                    );
                    return Ok(64);
                }
                add(inbox, line)
            }
            "--check-dup" => {
                let title = need(1, "usage: wrapup-stop-gate.sh --check-dup <title> [repo]")?;
                check_dup(self_path, title, arg(2))
            }
            "--list-open" => list_open_cmd(&args[1..]),
            "--collect" => collect_cmd(&args[1..]),
            "--collect-diff" => collect_diff_cmd(&args[1..]),
            "--adjudication-items" => adjudication_items_cmd(&args[1..]),
            "--inventory" => inventory_cmd(&args[1..]),
            "--list-lapsed" => list_lapsed_cmd(&args[1..]),
            "--sweep" => sweep_cmd(&args[1..]),
            "--set-status" => set_status_cmd(self_path, &args[1..]),
            "--mark-filed" => {
                let inbox = need(1, "usage: wrapup-stop-gate.sh --mark-filed <inbox> <json>")?;
                let line = need(2, "usage: wrapup-stop-gate.sh --mark-filed <inbox> <json>")?;
                mark_filed(inbox, line)
            }
            _ => {
                eprintln!("issue-inbox: expected an inbox operation");
                1
            }
        })
    };
    run().unwrap_or_else(|c| c)
}

/// wrap-up inbox の Stop の判定部。再入(`stop_hook_active`)の扱いは呼び出し側が宣言して適用する
/// ([`STOP_REENTRY`])。入力が読めなかったときは [`Fault::MALFORMED_INPUT`]、移行に失敗したときは
/// [`Fault::FAILED`]。どちらもブロックしない hook エラー。
pub fn stop_check(self_path: &str, input: &str, h: &HookJson) -> StopResult {
    let project = match h.project() {
        Ok(p) => p,
        Err(_) => return Err(Fault::MALFORMED_INPUT),
    };
    if project.is_empty() {
        return Ok(None);
    }
    let session_id = h.session_id();

    if let Err(e) = migrate_legacy_inbox(&project) {
        eprintln!("wrapup-stop-gate: --migrate: {e}");
        return Err(Fault::FAILED);
    }
    let inbox = inbox_for(&project);

    // 判定レッジャーの集約(ADR-478)は inbox 読み取りより前に逐次呼ぶ。
    let ve = process_env::var_nonempty("WRAPUP_VERDICT_ESCALATE_BIN")
        .unwrap_or_else(|| format!("{}/verdict-escalate", dirname(self_path)));
    if fs::metadata(&ve).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
        if let Ok(mut child) = Command::new(&ve)
            .arg("--inbox")
            .arg(&inbox)
            .stdin(Stdio::piped())
            // Stop の標準出力は JSON だけにする(Codex は平文を無効とする)。子の出力は継承しない。
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(input.as_bytes());
            }
            let _ = child.wait();
        }
    }

    // vault を宣言している機体では、jsonl に残っている行を移す。気づきの起票は Stop では求めない
    // (裁定は my-cleanup。ADR-1136)。
    if let Err(e) = drain_to_vault(&project) {
        eprintln!("wrapup-stop-gate: drain: {e}");
    }

    let unlinked = unlinked_feedback_memories(&session_id);
    if unlinked.is_empty() {
        return Ok(None);
    }
    if !process_control::command_exists("gh") {
        return Ok(None);
    }
    if git_ok(&project, &["rev-parse", "--is-inside-work-tree"]).is_none() {
        return Ok(None);
    }
    match git_ok(&project, &["remote", "-v"]) {
        Some(out) if out.windows(7).any(|w| w == b"github.") => {}
        _ => return Ok(None),
    }

    Ok(Some(StopOutcome::block(stop_message(&unlinked))))
}

/// 立っていたら黙る。block の直後の再呼び出しでは、verdict-escalate の起動・移行・drain も飛ばす。
pub const STOP_REENTRY: Reentry = Reentry::Quiet;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonl_id_is_stable_and_separates_repos() {
        let a = jsonl_id("o/a", "T");
        assert!(
            a.starts_with("jsonl:") && a.len() == "jsonl:".len() + 8,
            "{a}"
        );
        assert_eq!(a, jsonl_id("o/a", "T"));
        assert_ne!(a, jsonl_id("o/b", "T"));
        assert_ne!(a, jsonl_id("o/a", "U"));
    }

    #[test]
    fn add_refuses_a_row_without_repo_whose_destination_differs_from_the_inbox_path() {
        // F94: `"repo"` を書かずに別のリポジトリの受け箱のパスを渡しても、行き先は cwd のリポジトリで決まり、黙って
        // 別のリポジトリのノートに追記された。`"repo"` を書いた行は、行き先がその値で決まる設計なので検査しない。
        let inbox = "/state/claude/wrapup/github-com-tarotene-dotfiles.jsonl";
        let repos = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(destination_mismatch(inbox, &repos(&["tarotene/dotfiles"])).is_none());
        // 大文字・小文字は、slug が畳む。
        assert!(destination_mismatch(inbox, &repos(&["Tarotene/Dotfiles"])).is_none());
        let msg = destination_mismatch(inbox, &repos(&["tarotene/dotfiles", "o/other"]))
            .expect("食い違い");
        assert!(
            msg.contains("o/other") && msg.contains("github-com-tarotene-dotfiles"),
            "{msg}"
        );
        assert!(msg.contains("\"repo\""), "直し方を案内する: {msg}");
        // 標準の形でないパス(テストの一時ファイルなど)と、`"repo"` を書いた行(宛先の一覧に入らない)は、検査しない。
        assert!(destination_mismatch("/tmp/x/inbox.jsonl", &repos(&["o/other"])).is_none());
        assert!(destination_mismatch(inbox, &[]).is_none());
    }

    #[test]
    fn normalize_examples() {
        for u in [
            "https://github.com/tarotene/dotfiles.git",
            "git@github.com:Tarotene/dotfiles",
            "ssh://git@github.com/tarotene/dotfiles",
            "HTTPS://GitHub.com/tarotene/dotfiles/",
        ] {
            assert_eq!(
                normalize_remote_url(u),
                "github-com-tarotene-dotfiles",
                "{u}"
            );
        }
    }

    #[test]
    fn dirname_basename_like_coreutils() {
        assert_eq!(dirname("/a/b"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(dirname("a/b/"), "a");
        assert_eq!(basename("/a/b"), "b");
        assert_eq!(basename("a/b/"), "b");
    }

    #[test]
    fn logical_dir_folds_dotdot() {
        assert_eq!(logical_dir("/a/b/../c/./"), "/a/c");
        assert_eq!(logical_dir("/"), "/");
        assert_eq!(
            self_path_from_argv0(OsStr::new("/x/crates/f/../../hooks/g")),
            "/x/hooks/g"
        );
    }

    #[test]
    fn memory_path_pattern() {
        assert!(memory_md_path("/r/p/memory/x.md"));
        assert!(memory_md_path("/r/p/memory/sub/x.md"));
        assert!(!memory_md_path("/r/p/notes/x.md"));
        assert!(!memory_md_path("/r/p/memory/x.txt"));
        assert!(!memory_md_path("/r/memory.md"));
    }

    #[test]
    fn feedback_type_line() {
        assert!(has_feedback_type(b"---\n  type:   feedback  \n"));
        assert!(has_feedback_type(b"type:feedback"));
        assert!(!has_feedback_type(b"type: feedbacks\n"));
        assert!(!has_feedback_type(b"x type: feedback\n"));
        assert!(has_issue_ref(b"see #12"));
        assert!(!has_issue_ref(b"# heading"));
    }

    #[test]
    fn origin_session_id_is_read_from_the_frontmatter_only() {
        let fm =
            b"---\nname: x\nmetadata:\n  type: feedback\n  originSessionId: abc-123\n---\nbody\n";
        assert_eq!(origin_session_id(fm).as_deref(), Some("abc-123"));
        assert_eq!(
            origin_session_id(b"---\nmetadata:\n  originSessionId: \"q\"\r\n---\n").as_deref(),
            Some("q")
        );
        // 欄がない・空・frontmatter がない・本文中の同じ語は None。
        assert_eq!(origin_session_id(b"---\nname: x\n---\nbody\n"), None);
        assert_eq!(origin_session_id(b"---\n  originSessionId:\n---\n"), None);
        assert_eq!(origin_session_id(b"originSessionId: a\n"), None);
        assert_eq!(
            origin_session_id(b"---\nname: x\n---\noriginSessionId: a\n"),
            None
        );
    }

    #[test]
    fn fill_missing_ts_adds_only_when_absent() {
        let now = "2026-11-08T23:10:00+09:00";
        let mut none = J::obj(vec![("title", J::str("T"))]);
        fill_missing_ts(&mut none, now);
        assert_eq!(
            none.compact(),
            r#"{"ts":"2026-11-08T23:10:00+09:00","title":"T"}"#
        );
        let mut given = J::obj(vec![("ts", J::str("t0")), ("title", J::str("T"))]);
        fill_missing_ts(&mut given, now);
        assert_eq!(given.compact(), r#"{"ts":"t0","title":"T"}"#);
        let mut empty = J::obj(vec![("title", J::str("T")), ("ts", J::str(""))]);
        fill_missing_ts(&mut empty, now);
        assert_eq!(
            empty.compact(),
            r#"{"ts":"2026-11-08T23:10:00+09:00","title":"T"}"#
        );
        // 気づきの行でない(title のない)オブジェクトは、そのまま通す。
        let mut other = J::obj(vec![("z", J::str("1"))]);
        fill_missing_ts(&mut other, now);
        assert_eq!(other.compact(), r#"{"z":"1"}"#);
        let mut not_obj = J::str("x");
        fill_missing_ts(&mut not_obj, now);
        assert_eq!(not_obj.compact(), r#""x""#);
    }

    #[test]
    fn awk_numeric_compare() {
        assert!(awk_eq(b"1", "1.0"));
        assert!(awk_eq(b"abc", "abc"));
        assert!(!awk_eq(b"{\"a\":1}", "{\"a\":1.0}"));
    }
}
