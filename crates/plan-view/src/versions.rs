//! 版の記録(段3)。ExitPlanMode のたびに、提出されたプランをそのまま保存し、前の版との差分を出せるようにする。
//!
//! 置き場: `<view_dir>/versions/<key>/<n>.md`(`n` は 1 から。ディレクトリは 0700、ファイルは 0600)。
//! `key` は、hook ではセッション ID、CLI ではプランのファイルのパスから作る(同じファイルを編集しながら
//! 何度も開く使い方でも、差分が出る)。保持期限は、生成物の HTML と同じ(`PLAN_VIEW_RETENTION_DAYS`)。
//!
//! 失敗は、すべて黙って飲む(表示のための記録で、承認の流れを止めない)。記録できなくても、プランは描かれる。

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 1 つのキーに残す版の数の上限。超えたら、古いほうから消す。
pub const MAX_KEPT: usize = 20;
/// ページに載せる、前の版の数(新しいほうから)。
pub const SHOWN: usize = 6;

/// 保存した 1 つの版。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub number: u32,
    /// 保存した時刻(UNIX 秒)。ページ内の JS が、端末のタイムゾーンで時刻にする。
    pub saved: u64,
    pub text: String,
}

/// ファイル名に使えるキーにする(`[A-Za-z0-9._-]` 以外は `_`。先頭の `.` は `_`。最大 64 文字。空なら `unknown`)。
pub fn safe_key(s: &str) -> String {
    let k: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let k = if let Some(rest) = k.strip_prefix('.') {
        format!("_{rest}")
    } else {
        k
    };
    if k.is_empty() {
        "unknown".into()
    } else {
        k
    }
}

/// CLI でファイルを開くときのキー。基本名に、パスの短い印(FNV-1a)を付ける(同じ基本名の別のファイルを混ぜない)。
pub fn key_for_path(path: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let base = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("file-{}-{:08x}", safe_key(&base), h & 0xffff_ffff)
}

/// 版の置き場。
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(view_dir: &Path) -> Self {
        Store {
            root: view_dir.join("versions"),
        }
    }

    fn dir(&self, key: &str) -> PathBuf {
        self.root.join(safe_key(key))
    }

    fn numbered(dir: &Path) -> Vec<(u32, PathBuf)> {
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut v: Vec<(u32, PathBuf)> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let p = e.path();
                let n = p.file_name()?.to_str()?.strip_suffix(".md")?.parse().ok()?;
                Some((n, p))
            })
            .collect();
        v.sort_by_key(|(n, _)| *n);
        v
    }

    /// 版を保存し、その番号を返す。直前の版と同じ内容なら、保存せずに、その番号を返す。
    /// 保存できなかったら `None`。
    pub fn record(&self, key: &str, text: &str) -> Option<u32> {
        let dir = self.dir(key);
        for d in [&self.root, &dir] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)
                .ok()?;
            let _ = fs::set_permissions(d, fs::Permissions::from_mode(0o700));
        }
        let existing = Self::numbered(&dir);
        if let Some((n, p)) = existing.last() {
            if fs::read_to_string(p).ok().as_deref() == Some(text) {
                return Some(*n);
            }
        }
        let next = existing.last().map_or(1, |(n, _)| n + 1);
        let path = dir.join(format!("{next}.md"));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .ok()?;
        f.write_all(text.as_bytes()).ok()?;
        drop(f);
        // 上限を超えた古い版を消す。
        let total = existing.len() + 1;
        for (_, p) in existing.iter().take(total.saturating_sub(MAX_KEPT)) {
            let _ = fs::remove_file(p);
        }
        Some(next)
    }

    /// `before` より前の版を、新しい側から `limit` 件、番号の昇順で返す。
    pub fn earlier(&self, key: &str, before: u32, limit: usize) -> Vec<Version> {
        let all: Vec<(u32, PathBuf)> = Self::numbered(&self.dir(key))
            .into_iter()
            .filter(|(n, _)| *n < before)
            .collect();
        let skip = all.len().saturating_sub(limit);
        all.into_iter()
            .skip(skip)
            .filter_map(|(number, p)| {
                let text = fs::read_to_string(&p).ok()?;
                let saved = fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                Some(Version {
                    number,
                    saved,
                    text,
                })
            })
            .collect()
    }

    /// 最後の更新が `days` 日より前のキーを、まるごと消す(`find -mtime +N` と同じ、切り捨ての日数)。
    pub fn prune(&self, days: u64) {
        let Ok(rd) = fs::read_dir(&self.root) else {
            return;
        };
        let now = SystemTime::now();
        for e in rd.filter_map(|e| e.ok()) {
            let dir = e.path();
            if !dir.is_dir() {
                continue;
            }
            let newest = Self::numbered(&dir)
                .iter()
                .filter_map(|(_, p)| fs::metadata(p).and_then(|m| m.modified()).ok())
                .max();
            // 版を持たない空のディレクトリは、ディレクトリ自身の時刻で見る。
            let newest = newest.or_else(|| fs::metadata(&dir).and_then(|m| m.modified()).ok());
            let Some(t) = newest else { continue };
            let age = now.duration_since(t).unwrap_or(Duration::ZERO);
            if age.as_secs() / 86400 > days {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdate(p: &Path, days: u64) {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * 86400))
            .unwrap();
    }

    #[test]
    fn keys_are_filename_safe() {
        assert_eq!(safe_key("abc-123_x.y"), "abc-123_x.y");
        // `/` は `_` になり、先頭の `.` も `_` になる(`..` で、置き場の外へ出られない)。
        assert_eq!(safe_key("../etc/passwd"), "_._etc_passwd");
        assert_eq!(safe_key(".hidden"), "_hidden");
        assert_eq!(safe_key(""), "unknown");
        assert_eq!(safe_key(&"あ".repeat(100)).chars().count(), 64);
        let a = key_for_path(Path::new("/x/plans/a.md"));
        let b = key_for_path(Path::new("/y/plans/a.md"));
        assert!(a.starts_with("file-a.md-") && b.starts_with("file-a.md-"));
        assert_ne!(a, b, "同じ基本名の別のファイルは、別のキー");
    }

    #[test]
    fn record_numbers_dedupes_and_lists() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        assert_eq!(s.record("k", "一"), Some(1));
        assert_eq!(s.record("k", "二"), Some(2));
        // 直前と同じ内容は、保存しない(同じ番号を返す)。
        assert_eq!(s.record("k", "二"), Some(2));
        assert_eq!(s.record("k", "三"), Some(3));
        // 前に戻した内容は、新しい版として保存する(直前と違うので)。
        assert_eq!(s.record("k", "二"), Some(4));
        assert_eq!(s.record("other", "別"), Some(1));

        let e = s.earlier("k", 4, 10);
        assert_eq!(
            e.iter()
                .map(|v| (v.number, v.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "一"), (2, "二"), (3, "三")]
        );
        // 新しい側から limit 件。
        let e = s.earlier("k", 4, 2);
        assert_eq!(e.iter().map(|v| v.number).collect::<Vec<_>>(), vec![2, 3]);
        assert!(s.earlier("k", 1, 5).is_empty());
        assert!(s.earlier("none", 9, 5).is_empty());
    }

    #[test]
    fn permissions_are_private() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        s.record("k", "x").unwrap();
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(d.path().join("versions")), 0o700);
        assert_eq!(mode(d.path().join("versions/k")), 0o700);
        assert_eq!(mode(d.path().join("versions/k/1.md")), 0o600);
    }

    #[test]
    fn old_versions_are_trimmed_to_the_cap() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        for i in 0..(MAX_KEPT + 5) {
            s.record("k", &format!("版 {i}")).unwrap();
        }
        let nums: Vec<u32> = Store::numbered(&d.path().join("versions/k"))
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(nums.len(), MAX_KEPT);
        assert_eq!(*nums.last().unwrap() as usize, MAX_KEPT + 5);
        assert_eq!(*nums.first().unwrap() as usize, 6);
    }

    #[test]
    fn prune_removes_only_stale_keys() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        s.record("old", "x").unwrap();
        s.record("fresh", "x").unwrap();
        backdate(&d.path().join("versions/old/1.md"), 40);
        s.prune(30);
        assert!(!d.path().join("versions/old").exists());
        assert!(d.path().join("versions/fresh/1.md").exists());
        // 期限の境(経過 30 日、切り捨て)は、消さない。
        s.record("edge", "x").unwrap();
        backdate(&d.path().join("versions/edge/1.md"), 30);
        s.prune(30);
        assert!(d.path().join("versions/edge").exists());
    }

    #[test]
    fn a_file_in_the_root_is_not_a_key() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        s.record("k", "x").unwrap();
        fs::write(d.path().join("versions/stray.txt"), "x").unwrap();
        s.prune(0);
        assert!(d.path().join("versions/stray.txt").exists());
    }
}
