//! new-tool-guard — Q1(既存手段で足りないか)を「新しい道具・単位の誕生」
//! に前倒しで問う PreToolUse(Write) hook。設計は
//! `docs/adr/543-existing-means-and-deterministic-promotion.md`。
//!
//! 判定は 2 段:
//! 1. [`is_new_tool_unit`] — 対象ファイルが「新しい道具・単位」か
//!    (述語そのものは pr-gate `judge_prior` からも同じ2値判定として
//!    呼ばれる。`classify` サブコマンドが単一正本、ADR-0024 の
//!    「hook と CI が同じ判定エンジンを呼ぶ」型)。
//! 2. [`ledger_has_record`] — そのパスについて `既存手段:` が既に
//!    session ledger(`crates/agent-session::SessionLedger`、キーは
//!    session_id ではなく git toplevel、ADR-543)に登録済みか。

use std::path::Path;

pub mod hook;

/// 除外パス(テスト・fixture・scratchpad)。これらは新しい道具・単位の
/// 述語から常に除外する — テストコードは対象読者が別。
pub fn is_excluded_path(path: &str) -> bool {
    let lower = path.replace('\\', "/");
    let segs: Vec<&str> = lower.split('/').collect();
    let in_test_dir = segs
        .iter()
        .any(|s| matches!(*s, "tests" | "test" | "fixtures" | "fixture" | "spec"));
    let file_marks_test = segs
        .last()
        .map(|f| f.contains("_test.") || f.contains(".test."))
        .unwrap_or(false);
    // scratchpad の実パスは `/tmp/claude-<uid>/<project>/<session>/scratchpad/` で、`/scratchpad/` を
    // 含む。`/tmp/claude-` の接頭辞では除外しない: sandbox の TMPDIR(`/tmp/claude-<uid>`)の下に
    // `tempfile` が作る一時リポジトリまで外れ、sandbox の中だけでテストが失敗した(2026-10-28)。
    let in_scratchpad = lower.contains("/scratchpad/");
    in_test_dir || file_marks_test || in_scratchpad
}

/// パスの各構成要素に `bin`/`scripts`/`hooks`/`cmd` のいずれかが
/// 完全一致で含まれるか。
pub fn has_tool_dir_component(path: &str) -> bool {
    path.replace('\\', "/")
        .split('/')
        .any(|seg| matches!(seg, "bin" | "scripts" | "hooks" | "cmd"))
}

/// 新設パッケージマニフェストのファイル名(閉集合)。
pub const MANIFEST_FILENAMES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "go.mod",
    "flake.nix",
];

pub fn is_manifest_filename(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|f| f.to_str())
        .map(|f| MANIFEST_FILENAMES.contains(&f))
        .unwrap_or(false)
}

/// 「新しい道具・単位」の述語(ADR-543 D1)。行数閾値は設けない。
///
/// - shebang(`#!`)で始まる新規ファイル
/// - パス要素に `bin`/`scripts`/`hooks`/`cmd` を含む新規ファイル
/// - パッケージマニフェストの新設
///
/// いずれも `tests?/`・`fixtures?/`・`spec/`・scratchpad 配下は除外する。
pub fn is_new_tool_unit(path: &str, content: &str) -> bool {
    if is_excluded_path(path) {
        return false;
    }
    content.starts_with("#!") || has_tool_dir_component(path) || is_manifest_filename(path)
}

/// 節内整合性用の閉語彙。`register` の入力検査と pr-gate 側の PR 本文検査が
/// 共有する(judge_precedent 相当の判定を Rust 側でも同じ形にする)。
pub fn is_valid_kizon_line(line: &str) -> Result<(), &'static str> {
    let body = line
        .trim()
        .strip_prefix("既存手段:")
        .ok_or("「既存手段:」で始まっていません")?;
    let body = body.trim_start();
    if body.is_empty() || record_path(line).is_none() {
        return Err("パスが空です");
    }
    // 選んだ手段は、パスの後ろの区切りダッシュの直後の語(`— 採用:`・`— 拡張:`・`— 自前`)。説明文に「自前」が出てくるだけ
    // (`— 採用: jq。自前の実装は却下した`)で、自前を選んだことにしない(F14)。ダッシュがない形は、従来どおり全体から探す。
    let choice = after_path_dash(line).unwrap_or(body).trim_start();
    let picks = |t: &str| {
        if after_path_dash(line).is_some() {
            choice.starts_with(t)
        } else {
            body.contains(t)
        }
    };
    if !(picks("採用:") || picks("拡張:") || picks("自前")) {
        return Err("採用:/拡張:/自前 のいずれでもありません");
    }
    if picks("自前") && !(choice.contains("却下:") || choice.contains("探索:")) {
        return Err("自前 を選ぶ場合は 却下:/探索: の理由が必要です");
    }
    Ok(())
}

/// `既存手段:` 行の、パスと区切りダッシュ(-/—/–)の後ろの部分。ダッシュがなければ `None`。
fn after_path_dash(record: &str) -> Option<&str> {
    let body = record.trim().strip_prefix("既存手段:")?;
    let mut best: Option<(usize, usize)> = None;
    for dash in [" - ", " — ", " – "] {
        if let Some(idx) = body.find(dash) {
            if best.is_none_or(|(i, _)| idx < i) {
                best = Some((idx, dash.len()));
            }
        }
    }
    best.map(|(i, n)| &body[i + n..])
}

/// 承認された計画の `## 先行例との対比` の節にある、書式が正しい `既存手段:` 行(前後の空白と
/// 行頭の `- ` を除いたもの、重複なし、出現順)。台帳は計画の派生で、正本は計画 —
/// ExitPlanMode の承認後に、この行を台帳へ書けば、同じ行を手で `register` し直さずに済む。
///
/// 別の節の行(設計メモ、検証など)と、書式が不正な行(`is_valid_kizon_line` を通らないもの、
/// 例: 理由のない `自前`)は拾わない。節は、見出し `## 先行例との対比` から、次の `## ` の
/// 見出しの手前まで。
pub fn kizon_lines_in_plan(plan: &str) -> Vec<String> {
    let mut in_section = false;
    let mut out: Vec<String> = Vec::new();
    for line in plan.lines() {
        let t = line.trim();
        if t.starts_with("## ") {
            in_section = t.trim_start_matches('#').trim() == "先行例との対比";
            continue;
        }
        if !in_section {
            continue;
        }
        let body = t.strip_prefix("- ").unwrap_or(t).trim_start();
        if body.starts_with("既存手段:")
            && is_valid_kizon_line(body).is_ok()
            && !out.iter().any(|x| x == body)
        {
            out.push(body.to_string());
        }
    }
    out
}

/// `既存手段:` 行から対象パスだけを取り出す。ダッシュ種(-/—/–)を問わず、
/// 前後に空白を伴う最初のダッシュより前をパスとみなす(plan-precedent-
/// gate.sh の `CITATION_RE` 相当の緩さ)。
pub fn record_path(record: &str) -> Option<String> {
    // `trim_start()` はしない: パスが空のとき「既存手段: — 採用: ...」の
    // ように区切りダッシュの直前が単一スペースだけになる。先に trim すると
    // その空パスを見失う(前後の空白ごと `body[..cut]` へ含め、最後に
    // まとめて trim する)。
    let body = record.trim().strip_prefix("既存手段:")?;
    let mut cut = body.len();
    for dash in [" - ", " — ", " – "] {
        if let Some(idx) = body.find(dash) {
            cut = cut.min(idx);
        }
    }
    let p = body[..cut].trim();
    (!p.is_empty()).then(|| p.to_string())
}

/// `path` を `root`(git toplevel)からの相対パスに正規化する。絶対パスなら
/// `root` の接頭辞を外し、相対パスなら先頭の `./` を外す。`root` の外の
/// 絶対パスはそのまま返す(`pr-gate.sh` の G_prior がリポジトリ相対で照合するのと
/// 同じ書式に揃える — #661)。
pub fn normalize_path(root: &std::path::Path, path: &str) -> String {
    let p = std::path::Path::new(path);
    if p.is_absolute() {
        if let Ok(rel) = p.strip_prefix(root) {
            return rel.to_string_lossy().into_owned();
        }
        return path.to_string();
    }
    path.strip_prefix("./").unwrap_or(path).to_string()
}

/// ledger の全レコードのうち、`file_path`(絶対でも相対でもよい)について既に
/// 登録済みか。レコード側のパスも `root` 相対に正規化して比べるので、
/// 絶対パスで register しても相対パスで register しても一致する。
pub fn ledger_has_record(records: &[String], root: &std::path::Path, file_path: &str) -> bool {
    let want = normalize_path(root, file_path);
    records
        .iter()
        .filter_map(|r| record_path(r))
        .any(|rp| normalize_path(root, &rp) == want)
}

/// deny メッセージ(register コマンドの完全形を同梱し、往復を1回で終える —
/// plan-precedent-gate.sh の `example_block` と同じ理由)。
pub fn deny_message(path: &str) -> String {
    format!(
        "新しい道具・単位を追加しようとしています: {path}\n\n\
既存の枯れた技術で足りないか検討し、次のコマンドで登録してから再試行してください\n\
(ADR-543「既存手段の前倒し接地と、決定論への昇格導線」):\n\n\
  ~/.claude/hooks/new-tool-guard register '既存手段: {path} — 採用: <ツール名/URL>'\n\
  ~/.claude/hooks/new-tool-guard register '既存手段: {path} — 拡張: <既存パス>'\n\
  ~/.claude/hooks/new-tool-guard register '既存手段: {path} — 自前 — 却下: <候補> (<理由>)'\n\n\
`register` は現在の worktree(git toplevel)にだけ効く。PR 作成時は本文にも\n\
同じ行(またはそれと矛盾しない内容)を書く(pr-description スキル)。"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shebang_new_file_is_tool_unit() {
        assert!(is_new_tool_unit(
            "scripts/foo.sh",
            "#!/usr/bin/env bash\necho hi\n"
        ));
        assert!(is_new_tool_unit(
            "crates/x/src/main.rs",
            "#!/usr/bin/env -S cargo\n"
        ));
    }

    #[test]
    fn tool_dir_component_without_shebang_is_tool_unit() {
        assert!(is_new_tool_unit(
            "config/claude/hooks/new-thing.py",
            "print('hi')\n"
        ));
        assert!(is_new_tool_unit("bin/greet", "not a script\n"));
        assert!(!is_new_tool_unit(
            "src/binder.rs",
            "// 'bin' はセグメント一致のみ\n"
        ));
    }

    #[test]
    fn manifest_filenames_are_tool_units() {
        for f in [
            "crates/new-tool-guard/Cargo.toml",
            "web/package.json",
            "py/pyproject.toml",
            "go/go.mod",
            "flake.nix",
        ] {
            assert!(is_new_tool_unit(f, "{}"), "{f}");
        }
        assert!(!is_new_tool_unit("crates/new-tool-guard/Cargo.lock", "{}"));
    }

    #[test]
    fn plain_module_is_not_tool_unit() {
        assert!(!is_new_tool_unit(
            "crates/agent-session/src/plan.rs",
            "pub fn x() {}\n"
        ));
    }

    #[test]
    fn excluded_paths_never_count() {
        for p in [
            "crates/foo/tests/cli.rs",
            "crates/foo/src/bin_test.rs",
            "config/claude/hooks/fixtures/x.sh",
            "spec/bin/x.sh",
            "/tmp/claude-1000/-home-u-proj/sess/scratchpad/scripts/x.sh",
        ] {
            assert!(!is_new_tool_unit(p, "#!/bin/sh\n"), "{p}");
        }
    }

    #[test]
    fn sandbox_tmpdir_is_not_excluded_by_its_prefix() {
        // sandbox の TMPDIR 直下は scratchpad ではない。名前だけで外さない。
        assert!(is_new_tool_unit(
            "/tmp/claude-1000/repo/scripts/x.sh",
            "#!/bin/sh\n"
        ));
    }

    #[test]
    fn kizon_line_validation() {
        assert!(is_valid_kizon_line("既存手段: p — 採用: jq").is_ok());
        assert!(is_valid_kizon_line("既存手段: p — 拡張: crates/x").is_ok());
        assert!(is_valid_kizon_line("既存手段: p — 自前 — 却下: jq (理由)").is_ok());
        assert!(is_valid_kizon_line("既存手段: p — 自前").is_err());
        // F14: 採用・拡張の説明文に「自前」が出てくるだけでは、自前を選んだことにしない。
        assert!(is_valid_kizon_line("既存手段: p — 採用: jq。自前の実装は却下した").is_ok());
        assert!(is_valid_kizon_line("既存手段: p — 拡張: crates/x(自前で足さない)").is_ok());
        // 自前を選んだときは、理由が要る(説明に他の語があっても、先頭の語で決まる)。
        assert!(is_valid_kizon_line("既存手段: p — 自前 — 探索: crates を grep").is_ok());
        assert!(is_valid_kizon_line("既存手段: p — 自前 — 理由なし 採用: jq").is_err());
        assert!(is_valid_kizon_line("既存手段: — 採用: jq").is_err());
        assert!(is_valid_kizon_line("採用: jq").is_err());
    }

    #[test]
    fn record_path_extraction() {
        assert_eq!(
            record_path("既存手段: crates/new-tool-guard/src/main.rs — 自前 — 却下: jq"),
            Some("crates/new-tool-guard/src/main.rs".to_string())
        );
        assert_eq!(
            record_path("既存手段: scripts/x.sh — 採用: jq"),
            Some("scripts/x.sh".to_string())
        );
        assert_eq!(record_path("先行例: 何か"), None);
    }

    #[test]
    fn ledger_lookup() {
        let root = std::path::Path::new("/repo");
        let records = vec![
            "既存手段: scripts/x.sh — 採用: jq".to_string(),
            "既存手段: bin/y — 自前 — 却下: なし (理由)".to_string(),
        ];
        assert!(ledger_has_record(&records, root, "scripts/x.sh"));
        assert!(ledger_has_record(&records, root, "bin/y"));
        assert!(!ledger_has_record(&records, root, "bin/z"));
    }

    #[test]
    fn ledger_lookup_normalizes_absolute_and_relative() {
        let root = std::path::Path::new("/repo");
        // 相対で register → 絶対の Write と一致する
        let rel = vec!["既存手段: crates/x/Cargo.toml — 採用: cargo".to_string()];
        assert!(ledger_has_record(&rel, root, "/repo/crates/x/Cargo.toml"));
        // 絶対で register → 相対(./ 付き含む)の照合と一致する
        let abs = vec!["既存手段: /repo/crates/x/Cargo.toml — 採用: cargo".to_string()];
        assert!(ledger_has_record(&abs, root, "crates/x/Cargo.toml"));
        assert!(ledger_has_record(&abs, root, "./crates/x/Cargo.toml"));
        // 別の worktree の絶対パスは一致しない
        assert!(!ledger_has_record(&abs, root, "/other/crates/x/Cargo.toml"));
    }

    #[test]
    fn plan_lines_come_from_the_precedent_section_only() {
        let plan = "## 先行例との対比\n\
- D1: a\n  既存手段: scripts/a.sh — 採用: jq\n\
- D2: b\n  既存手段: scripts/b.sh — 自前\n\
- 既存手段: scripts/c.sh — 拡張: scripts/a.sh\n  既存手段: scripts/a.sh — 採用: jq\n\
## 設計メモ\n  既存手段: scripts/d.sh — 採用: jq\n";
        assert_eq!(
            kizon_lines_in_plan(plan),
            vec![
                "既存手段: scripts/a.sh — 採用: jq".to_string(),
                "既存手段: scripts/c.sh — 拡張: scripts/a.sh".to_string(),
            ],
            "自前の理由なしは除く、別の節は除く、重複は 1 つ、行頭の `- ` は除く"
        );
        assert!(kizon_lines_in_plan("# 計画\n既存手段: x — 採用: y\n").is_empty());
    }
}
