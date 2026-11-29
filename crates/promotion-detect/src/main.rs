//! hook エントリポイント。詳細は lib.rs / docs/adr/543-existing-means-and-
//! deterministic-promotion.md。
//!
//! 日次 timer から無引数で呼ばれる。`--dry-run` を付けると inbox へ書かず
//! stdout に1候補1行(JSON)を出す(手動確認・selftest 用)。
//!
//! 候補には、Issue の流量(PR の影の Issue・確認の台帳の外の実機確認・open の件数。ADR-1529、
//! `promotion_detect::issue_flow`)も含む。`gh issue list` を 2 回呼ぶ(直近の起票と、open の全件)。
//!
//! `--digest-check` を付けると、台帳の日次の通知が途絶えていないかの確認だけを行う(下の ADR-1382 の逆向きの確認。
//! 候補の検出・気づきの失効・生存の記録はしない)。時間ごとの timer が呼ぶ。日次の実行の時刻に Herdr が起動して
//! いなくて通知を出せなかった日を、その日のうちに再試行するため。1 日 1 回の印は日次と共通。
//!
//! 候補の検出とは別に、vault の `inbox/` の気づきのうち、`open` のまま 14 日放置されたものを
//! `lapsed` にする(ADR-1381。全リポジトリのノートが対象。`--dry-run` では書かず、件数を標準エラーに出す)。
//!
//! 最後に、本人の Issue 台帳(非公開のリポジトリ。名前は端末ローカルの設定
//! `$XDG_CONFIG_HOME/ledger-heartbeat/target` から読む。なければ何もしない)の生存の記録を書き、クラウドの
//! 日次の通知が途絶えていないかを確かめる(ADR-1382、`ledger_heartbeat`)。`--dry-run` では書かず、
//! 書く本文を標準エラーに出す。
//!
//! 環境変数(すべて未設定なら妥当な既定値にフォールバックする — due-remind
//! の `DUE_REMIND_*` と同じ形、テストでの差し替えに使う):
//!   PROMOTION_DETECT_REPO         既定 "tarotene/dotfiles"
//!   PROMOTION_DETECT_GH_BIN       既定 "gh"
//!   PROMOTION_DETECT_INBOX_BIN    既定 "$HOME/.claude/hooks/issue-inbox"
//!   PROMOTION_DETECT_CLAUDE_DIR   既定 "$HOME/.claude"
//!   PROMOTION_DETECT_CODEX_DIR    既定 "$HOME/.codex"(codex-plan-gate の skip ファイルの置き場)
//!   PROMOTION_DETECT_STATE_DIR    既定 "${XDG_STATE_HOME:-$HOME/.local/state}/claude"
//!   PROMOTION_DETECT_INBOX_PATH   既定 "<state_dir>/wrapup/<repo_slug>.jsonl"
//!   PROMOTION_DETECT_WORKLOG_BIN  既定 "$HOME/.local/bin/worklog"(vault を宣言している機体だけが呼ぶ)
//!   PROMOTION_DETECT_GHR_DIR      既定 "$HOME/.ghr"(`<host>/<owner>/<repo>` のチェックアウトのうち、記録の層の宣言を持つものだけを読む)
//!   PROMOTION_DETECT_HERDR_BIN    既定 "herdr"(台帳の日次の通知が途絶えたときの通知)
//!   PROMOTION_DETECT_NOW          既定は現在時刻。unix 秒(台帳の生存の記録と確認の時刻。テストでの差し替えに使う)

use agent_session::escape::{self, Hatch};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// skip ファイルの置き場の基準。置き場は各機能が所有する(`docs/agents/tooling-conventions.md`)ので、
/// 機能ごとに違う。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkipBase {
    /// `$HOME/.claude/<dir>/skip`(多くの gate)。
    ClaudeHome,
    /// `${XDG_STATE_HOME:-$HOME/.local/state}/claude/<dir>/skip`(sandbox の書き込み許可の中。new-tool-guard)。
    ClaudeState,
    /// `$HOME/.codex/<dir>/skip`(codex-plan-gate)。
    CodexHome,
}

/// skip ファイルを持つ逃げ道の一覧。`(逃げ道, 置き場の基準, ディレクトリ名)`。逃げ道は
/// `agent_session::escape` の表の定数で指す(名前を手で書かない)。表で skip ファイルを持つ項目と一致させる
/// (テストが見る。追加漏れで、古い skip の滞留を見つける道具が、その逃げ道に盲目になるのを防ぐ)。
/// ディレクトリ名は gate 名として報告に出る。
const SKIP_FILES: &[(&Hatch, SkipBase, &str)] = &[
    (
        &escape::PLAN_PRECEDENT_GATE,
        SkipBase::ClaudeHome,
        "plan-precedent-gate",
    ),
    (
        &escape::PLAN_SCOPE_GATE,
        SkipBase::ClaudeHome,
        "plan-scope-gate",
    ),
    (
        &escape::PLAN_FRESH_GATE,
        SkipBase::ClaudeHome,
        "plan-fresh-gate",
    ),
    (&escape::PR_GATE, SkipBase::ClaudeHome, "pr-gate"),
    (
        &escape::GH_EDIT_ALLOW,
        SkipBase::ClaudeHome,
        "gh-edit-allow",
    ),
    (
        &escape::NEW_TOOL_GUARD,
        SkipBase::ClaudeState,
        "new-tool-guard",
    ),
    (
        &escape::STACK_BASE_GUARD,
        SkipBase::ClaudeHome,
        "stack-base-guard",
    ),
    (
        &escape::COPILOT_PLAN_REVIEW,
        SkipBase::ClaudeHome,
        "plan-reviews",
    ),
    (
        &escape::CODEX_PLAN_GATE,
        SkipBase::CodexHome,
        "codex-plan-gate",
    ),
    (&escape::PLAN_VIEW, SkipBase::ClaudeHome, "plan-views"),
];

/// 基準ごとの置き場。
struct SkipDirs<'a> {
    claude_home: &'a Path,
    claude_state: &'a Path,
    codex_home: Option<&'a Path>,
}

impl SkipDirs<'_> {
    fn base(&self, base: SkipBase) -> Option<&Path> {
        match base {
            SkipBase::ClaudeHome => Some(self.claude_home),
            SkipBase::ClaudeState => Some(self.claude_state),
            SkipBase::CodexHome => self.codex_home,
        }
    }
}

fn main() {
    let dry_run = std::env::args().any(|a| a == "--dry-run");

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let repo = env_string("PROMOTION_DETECT_REPO", "tarotene/dotfiles");
    let gh_bin = env_string("PROMOTION_DETECT_GH_BIN", "gh");
    let claude_dir = process_env::var_nonempty_path("PROMOTION_DETECT_CLAUDE_DIR")
        .or_else(|| home.as_ref().map(|h| h.join(".claude")));
    let state_dir = process_env::var_nonempty_path("PROMOTION_DETECT_STATE_DIR").or_else(|| {
        let base = process_env::Xdg::State.resolve()?;
        Some(base.join("claude"))
    });
    let wrapup_bin = process_env::var_nonempty_path("PROMOTION_DETECT_INBOX_BIN")
        .or_else(|| claude_dir.as_ref().map(|d| d.join("hooks/issue-inbox")));
    let inbox_path = process_env::var_nonempty_path("PROMOTION_DETECT_INBOX_PATH").or_else(|| {
        state_dir.as_ref().map(|d| {
            d.join("wrapup")
                .join(format!("{}.jsonl", promotion_detect::repo_slug(&repo)))
        })
    });

    let (Some(claude_dir), Some(state_dir), Some(wrapup_bin), Some(inbox_path)) =
        (claude_dir, state_dir, wrapup_bin, inbox_path)
    else {
        return; // $HOME が解決できない環境では何もしない(fail-open)
    };

    // 台帳の日次の通知の確認だけを行う入口(時間ごとの timer が呼ぶ)。候補の検出も気づきの失効も生存の記録もしない。
    if std::env::args().any(|a| a == "--digest-check") {
        ledger_digest_check(&state_dir, &gh_bin, dry_run);
        return;
    }

    let mut candidates: Vec<(String, String)> = Vec::new();

    // --- 再発 ---
    let issues = fetch_feedback_issues(&gh_bin, &repo);
    for c in promotion_detect::detect_recurrence(&issues, promotion_detect::RECURRENCE_THRESHOLD) {
        candidates.push((
            promotion_detect::recurrence_title(&c),
            promotion_detect::recurrence_detail(&c),
        ));
    }

    // --- 逐語反復 ---
    let hash_records = read_cmd_hashes(&state_dir.join("cmd-hashes.jsonl"));
    let repeated = promotion_detect::detect_verbatim_hashes(
        &hash_records,
        promotion_detect::VERBATIM_MIN_SESSIONS,
    );
    if !repeated.is_empty() {
        let blocks = scan_skill_blocks(&claude_dir.join("skills"));
        for c in promotion_detect::match_skill_blocks(&blocks, &repeated) {
            candidates.push((
                promotion_detect::verbatim_title(&c),
                promotion_detect::verbatim_detail(&c),
            ));
        }
    }

    // --- 降格: skip ファイルの滞留 ---
    let codex_dir = process_env::var_nonempty_path("PROMOTION_DETECT_CODEX_DIR")
        .or_else(|| home.as_ref().map(|h| h.join(".codex")));
    let skip_dirs = SkipDirs {
        claude_home: &claude_dir,
        claude_state: &state_dir,
        codex_home: codex_dir.as_deref(),
    };
    let skip_ages = scan_skip_ages(&skip_dirs, SystemTime::now());
    for c in promotion_detect::detect_stale_skips(&skip_ages, promotion_detect::SKIP_STALE_DAYS) {
        candidates.push((
            promotion_detect::stale_skip_title(&c),
            promotion_detect::stale_skip_detail(&c),
        ));
    }

    // --- 降格: gate-events.jsonl の skip 多発 ---
    let gate_events = read_gate_events(&state_dir.join("gate-events.jsonl"));
    for c in promotion_detect::detect_demotion_candidates(
        &gate_events,
        promotion_detect::DEMOTION_SKIP_THRESHOLD,
    ) {
        candidates.push((
            promotion_detect::demotion_title(&c),
            promotion_detect::demotion_detail(&c),
        ));
    }

    // --- 語彙の較正: 兆候ごとの採用・却下(ADR-1276)。vault のある機体だけ ---
    for (title, detail) in promotion_detect::calibrate(
        &read_signal_notes(&state_dir.join("wrapup")),
        issue_inbox::codify::Vocabulary::get(),
    ) {
        candidates.push((title, detail));
    }

    // --- Git の外の状態の整合: vault の mail の状態。vault のある機体だけ ---
    // 状態を Git の外(vault)に置くと、PR の差分の遷移検査が効かない。書き込み口(`worklog add mail`)は語彙にない
    // 遷移を拒むが、vault は Obsidian の画面から手で直せるので、書き込み口の検査を通らない編集を毎日読んで拾う。
    if vault_declared(&state_dir.join("wrapup")) {
        let worklog_bin = process_env::var_nonempty_path("PROMOTION_DETECT_WORKLOG_BIN")
            .or_else(|| home.as_ref().map(|h| h.join(".local/bin/worklog")));
        if let Some(candidate) = worklog_bin.as_deref().and_then(check_mail_state) {
            candidates.push(candidate);
        }
    }

    // --- 記録の層(#1310): 宣言のあるチェックアウトの、宣言の欠陥と、変化の速さのずれ ---
    // Write の拒否(`record-layer-guard`)は Edit と Bash の書き込みを見ないので、宣言と実測のずれはここで毎日拾う。
    // 宣言を持たないチェックアウト(会社・org のリポジトリを含む)は読まない(opt-in)。
    let ghr_dir = process_env::var_nonempty_path("PROMOTION_DETECT_GHR_DIR")
        .or_else(|| home.as_ref().map(|h| h.join(".ghr")));
    if let Some(ghr_dir) = ghr_dir {
        for (label, checkout) in declared_checkouts(&ghr_dir) {
            candidates.extend(check_record_layers(&label, &checkout));
        }
    }

    // --- Issue の流量(ADR-1529): 置き場の順から外れた起票と、open の件数 ---
    // 起票の前に置き場を選ぶ順(共有 AGENTS.md「Issue に置くのは…」)は散文なので、外れた起票を毎日数える。
    // 取得に失敗したら何も出さない(次の日にやり直す)。
    let now = now_unix();
    let since = civil_time::utc_date(
        u64::try_from(now - promotion_detect::issue_flow::WINDOW_DAYS * 86_400).unwrap_or(0),
    );
    let recent = fetch_flow_issues(&gh_bin, &repo, "all", FLOW_RECENT_FIELDS, Some(&since));
    let open = fetch_flow_issues(&gh_bin, &repo, "open", FLOW_OPEN_FIELDS, None);
    if let (Some(recent), Some(open)) = (recent, open) {
        for f in promotion_detect::issue_flow::detect(&recent, &open, now) {
            candidates.push((f.title, f.detail));
        }
    }

    // 前回と同じ候補(題も本文も同じ)は入れ直さない。毎日の timer が同じ候補を入れると、ノートの行が
    // 1 日に 1 つ増え、「再発の回数」(行数)が膨らむ。本文が変われば(件数が増えた、など)入れ直す。
    let emitted_path = state_dir.join("promotion-detect").join("emitted.json");
    let mut emitted = if dry_run {
        std::collections::BTreeMap::new()
    } else {
        read_emitted(&emitted_path)
    };
    // --- 気づきの失効(ADR-1381): open のまま放置された気づきを lapsed にする。vault のある機体だけ ---
    // セッションを始めたプロジェクトの件数通知(`remind`)は、別のプロジェクトの open には届かない。
    // timer が全リポジトリのノートを日次で読んで、放置を終わらせる。失効したノートの候補は、まだ検出される
    // なら入れ直す(再発として open に戻る)ので、上の `emitted` から外す。外さないと、条件が続いている
    // 候補が「前回と同じ」のまま二度と入らず、14 日で黙って消える。
    for lapsed in sweep_inbox(&state_dir.join("wrapup"), dry_run) {
        if lapsed.repo == repo {
            emitted.remove(&lapsed.title);
        }
    }

    for (title, detail) in candidates {
        if !dry_run && emitted.get(&title) == Some(&detail) {
            continue;
        }
        if emit_candidate(&wrapup_bin, &inbox_path, &repo, &title, &detail, dry_run) {
            emitted.insert(title, detail);
        }
    }
    if !dry_run {
        write_emitted(&emitted_path, &emitted);
    }

    // --- 本人の Issue 台帳: 生存の記録と、クラウドの日次の通知が途絶えていないかの確認(ADR-1382) ---
    // 掃除のあとに数えるので、失効した気づきは件数に入らない。設定がない機体では何もしない。
    ledger_heartbeat(&state_dir, &gh_bin, dry_run);
}

/// 台帳のリポジトリを書いた端末ローカルの設定ファイル(`$XDG_CONFIG_HOME` か `~/.config` の下)。
fn ledger_target_file() -> Option<PathBuf> {
    let base = process_env::Xdg::Config.resolve()?;
    Some(base.join(promotion_detect::ledger_heartbeat::CONFIG_REL))
}

/// 現在時刻の unix 秒。`PROMOTION_DETECT_NOW` があればそれ(テストでの差し替え)。
fn now_unix() -> i64 {
    std::env::var("PROMOTION_DETECT_NOW")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        })
}

/// vault の `inbox/` の `open` を、プロジェクト(`repo`)ごとに数える。vault を宣言していない・読めない機体では `None`。
fn open_counts(lock_dir: &Path) -> Option<std::collections::BTreeMap<String, usize>> {
    let vault = match vault_note::VaultNotes::open(lock_dir) {
        None => return None,
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            eprintln!("promotion-detect: vault を開けない: {e}");
            return None;
        }
    };
    let listed = vault
        .lock()
        .and_then(|g| issue_inbox::vault::list_open(&g, None));
    match listed {
        Ok(notes) => Some(promotion_detect::ledger_heartbeat::project_counts(
            notes.into_iter().map(|n| n.repo),
        )),
        Err(e) => {
            eprintln!("promotion-detect: wrap-up inbox の open を数えられない: {e}");
            None
        }
    }
}

/// 端末ローカルの設定から、台帳のリポジトリ(`OWNER/REPO`)を読む。設定がない機体では `None`(機能は無効)。
/// 書式が違うときは、理由を標準エラーに出して `None`。
fn ledger_repo() -> Option<String> {
    use promotion_detect::ledger_heartbeat as lh;
    let target_file = ledger_target_file()?;
    let text = std::fs::read_to_string(&target_file).ok()?; // 設定ファイルがない: 機能は無効
    let repo = lh::parse_target(&text);
    if repo.is_none() {
        eprintln!(
            "promotion-detect: {} が OWNER/REPO の形でない。台帳の確認を飛ばす",
            target_file.display()
        );
    }
    repo
}

/// `--digest-check`: 台帳の日次の通知が途絶えていないかの確認だけを行う(`ledger_heartbeat::run_digest_check`)。
/// 生存の記録は書かない。時間ごとの timer が呼び、通知を出せなかった日の再試行を担う。`--dry-run` では何も確かめない
/// (確認は通知を出す副作用があるため)。設定がなければ何もしない。
fn ledger_digest_check(state_dir: &Path, gh_bin: &str, dry_run: bool) {
    use promotion_detect::ledger_heartbeat as lh;
    let Some(repo) = ledger_repo() else {
        return;
    };
    if dry_run {
        eprintln!("promotion-detect: 日次の通知の確認(dry-run: 確かめない)");
        return;
    }
    let gh = lh::CommandGh {
        bin: gh_bin.to_string(),
    };
    let herdr = lh::CommandHerdr {
        bin: env_string("PROMOTION_DETECT_HERDR_BIN", "herdr"),
    };
    let digest = lh::run_digest_check(&lh::Run {
        gh: &gh,
        herdr: &herdr,
        repo: &repo,
        now_unix: now_unix(),
        counts: None,
        notified_path: &state_dir
            .join("promotion-detect")
            .join("ledger-digest-notified"),
    });
    eprintln!("promotion-detect: 日次の通知の確認: {digest:?}");
}

/// 設定がなければ何もしない。失敗は標準エラーに出して続ける(日次の他の処理を止めない)。
fn ledger_heartbeat(state_dir: &Path, gh_bin: &str, dry_run: bool) {
    use promotion_detect::ledger_heartbeat as lh;
    let Some(repo) = ledger_repo() else {
        return;
    };
    let counts = open_counts(&state_dir.join("wrapup"));
    let now = now_unix();
    if dry_run {
        match &counts {
            Some(c) => eprintln!(
                "promotion-detect: 台帳の生存の記録(dry-run: 書かない):\n{}",
                lh::render_body(now, c)
            ),
            None => eprintln!("promotion-detect: 台帳の生存の記録(dry-run: 件数を数えられない)"),
        }
        return;
    }
    let gh = lh::CommandGh {
        bin: gh_bin.to_string(),
    };
    let herdr = lh::CommandHerdr {
        bin: env_string("PROMOTION_DETECT_HERDR_BIN", "herdr"),
    };
    let report = lh::run(&lh::Run {
        gh: &gh,
        herdr: &herdr,
        repo: &repo,
        now_unix: now,
        counts: counts.as_ref(),
        notified_path: &state_dir
            .join("promotion-detect")
            .join("ledger-digest-notified"),
    });
    eprintln!(
        "promotion-detect: 台帳の生存の記録: {:?}、日次の通知の確認: {:?}",
        report.heartbeat, report.digest
    );
}

type Emitted = std::collections::BTreeMap<String, String>;

fn read_emitted(path: &Path) -> Emitted {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_emitted(path: &Path, emitted: &Emitted) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(emitted) {
        let _ = std::fs::write(path, text);
    }
}

/// `<ghr>/<host>/<owner>/<repo>` のうち、記録の層の宣言(`.config/record-layers.toml`)を持つチェックアウト。
/// `(owner/repo, パス)` を、ラベルの昇順で返す。`git-audit-worktrees` と同じ置き場の規約(`~/.ghr`)。
fn declared_checkouts(ghr_dir: &Path) -> Vec<(String, PathBuf)> {
    fn dirs(p: &Path) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(p) else {
            return Vec::new();
        };
        let mut v: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        v.sort();
        v
    }
    let mut out = Vec::new();
    for host in dirs(ghr_dir) {
        for owner in dirs(&host) {
            for repo in dirs(&owner) {
                if !repo.join(record_layer::DECLARATION_PATH).is_file() {
                    continue;
                }
                let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).map(str::to_string);
                if let (Some(o), Some(r)) = (name(&owner), name(&repo)) {
                    out.push((format!("{o}/{r}"), repo));
                }
            }
        }
    }
    out.sort();
    out
}

/// 1 つのチェックアウトの記録の層を検査して、候補(題, 本文)にする。
/// 宣言を読めない・追跡ファイルを覆えていない → 宣言の欠陥。宣言が正しければ、直近 7 日の書き換えの速さを実測する。
/// git が読めないチェックアウトは何も出さない(別の検査の領分)。
fn check_record_layers(label: &str, checkout: &Path) -> Vec<(String, String)> {
    let declaration = |problems: Vec<String>| {
        (
            promotion_detect::layer_declaration_title(label),
            promotion_detect::layer_declaration_detail(label, &problems),
        )
    };
    let Ok(text) = std::fs::read_to_string(checkout.join(record_layer::DECLARATION_PATH)) else {
        return Vec::new();
    };
    let decl = match record_layer::Declaration::parse(&text) {
        Ok(d) => d,
        Err(e) => return vec![declaration(vec![e.to_string()])],
    };
    let Some(listing) = git_repository::raw(checkout, &["ls-files", "-z"]) else {
        return Vec::new();
    };
    let files: Vec<String> = String::from_utf8_lossy(&listing)
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect();
    let defects = record_layer::check_files(&decl, files.iter().map(String::as_str));
    if !defects.is_empty() {
        return vec![declaration(
            defects
                .iter()
                .map(promotion_detect::layer_defect_line)
                .collect(),
        )];
    }
    let since = format!("--since={}.days.ago", record_layer::drift::WINDOW_DAYS);
    let Some(log) = git_repository::out(
        checkout,
        &[
            "log",
            &since,
            "--name-only",
            "--no-renames",
            "--format=@%cs",
        ],
    ) else {
        return Vec::new();
    };
    let tracked: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
    let touch: std::collections::BTreeMap<String, usize> =
        record_layer::drift::parse_touch_log(&log)
            .into_iter()
            .filter(|(p, _)| tracked.contains(p.as_str()))
            .collect();
    let drifts = record_layer::drift::detect_layer_drift(&decl, &touch);
    if drifts.is_empty() {
        return Vec::new();
    }
    vec![(
        promotion_detect::layer_drift_title(label),
        promotion_detect::layer_drift_detail(label, &drifts),
    )]
}

/// vault の `inbox/` の、`open` のまま 14 日以上放置された気づきを `lapsed` にする(全 repo)。
/// `dry_run` なら書かない。結果の件数は標準エラーに 1 行出す(標準出力は候補の JSON 用)。vault を宣言していない・
/// 使えない機体では何もしない。失敗は次の日にまたやり直せるので、理由を 1 行出して続ける。
fn sweep_inbox(lock_dir: &Path, dry_run: bool) -> Vec<issue_inbox::vault::Lapsed> {
    let Some(Ok(vault)) = vault_note::VaultNotes::open(lock_dir) else {
        return Vec::new();
    };
    let swept = vault
        .lock()
        .and_then(|g| issue_inbox::vault::sweep(&g, &issue_inbox::vault::jst_today(), dry_run));
    match swept {
        Ok(lapsed) => {
            eprintln!(
                "promotion-detect: 気づきの失効: {} 件{}",
                lapsed.len(),
                if dry_run {
                    "(dry-run: 書かない)"
                } else {
                    ""
                }
            );
            lapsed
        }
        Err(e) => {
            eprintln!("promotion-detect: 気づきの失効を読めない: {e}");
            Vec::new()
        }
    }
}

/// この機体が vault を宣言しているか(`OBSIDIAN_VAULT` かマーカーファイル。他の道具と同じ宣言)。
/// 宣言がない機体では、vault の状態の検査を飛ばす(検査を回せない理由が「vault がない」ことだから)。
fn vault_declared(lock_dir: &Path) -> bool {
    vault_note::VaultNotes::open(lock_dir).is_some()
}

/// `worklog mail check` を回し、結果を候補(題, 本文)にする。整合していれば `None`。
/// 終了コード 0 は整合、1 は食い違い(標準出力に 1 件 1 行)、それ以外・起動の失敗は「検査を読めなかった」候補にする
/// (黙って飛ばすと、検査が回っていないことに誰も気づかない)。
fn check_mail_state(worklog_bin: &Path) -> Option<(String, String)> {
    let failed = |reason: String| {
        Some((
            promotion_detect::mail_check_failed_title(),
            promotion_detect::mail_check_failed_detail(&reason),
        ))
    };
    let out = match std::process::Command::new(worklog_bin)
        .args(["mail", "check"])
        .output()
    {
        Ok(out) => out,
        Err(e) => return failed(format!("{}: {e}", worklog_bin.display())),
    };
    match out.status.code() {
        Some(0) => None,
        Some(1) => {
            let items = promotion_detect::parse_mail_check(&String::from_utf8_lossy(&out.stdout));
            if items.is_empty() {
                return failed("終了コード 1 だが、食い違いの行を読めなかった".to_string());
            }
            Some((
                promotion_detect::mail_check_title(items.len()),
                promotion_detect::mail_check_detail(&items),
            ))
        }
        code => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let first = stderr.lines().next().unwrap_or("").trim();
            let status = code.map_or("シグナルで終了".to_string(), |c| {
                format!("終了コード {c}")
            });
            failed(if first.is_empty() {
                status
            } else {
                format!("{status}: {first}")
            })
        }
    }
}

/// vault の `inbox/` の、as-code 化の候補(`signal` を持つノート)を読む。vault を宣言していない・使えない
/// 機体では空(較正は vault の機体だけで効く)。`lock_dir` は issue-inbox の状態ディレクトリ
/// (`<state>/wrapup`)。
fn read_signal_notes(lock_dir: &Path) -> Vec<promotion_detect::SignalNote> {
    let Some(Ok(vault)) = vault_note::VaultNotes::open(lock_dir) else {
        return Vec::new();
    };
    let Ok(guard) = vault.lock() else {
        return Vec::new();
    };
    issue_inbox::vault::candidate_notes(&guard)
        .unwrap_or_default()
        .into_iter()
        .map(|n| promotion_detect::SignalNote {
            signal: n.signal,
            status: n.status,
            drop_reason: n.drop_reason,
            first_seen: n.first_seen,
        })
        .collect()
}

fn env_string(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

#[derive(Debug, Deserialize)]
struct RawGhIssue {
    number: u64,
    body: Option<String>,
}

fn fetch_feedback_issues(gh_bin: &str, repo: &str) -> Vec<promotion_detect::FeedbackIssue> {
    let out = std::process::Command::new(gh_bin)
        .args([
            "issue",
            "list",
            "-R",
            repo,
            "--label",
            "feedback",
            "--state",
            "all",
            "--json",
            "number,body",
            "--limit",
            "200",
        ])
        .output();
    let Ok(out) = out else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    let Ok(text) = String::from_utf8(out.stdout) else {
        return Vec::new();
    };
    let Ok(raw): Result<Vec<RawGhIssue>, _> = serde_json::from_str(&text) else {
        return Vec::new();
    };
    raw.into_iter()
        .map(|r| promotion_detect::FeedbackIssue {
            number: r.number,
            target: r.body.as_deref().and_then(promotion_detect::parse_target),
        })
        .collect()
}

/// 直近の起票の判定に必要な欄(PR の影・台帳の外の実機確認)。
const FLOW_RECENT_FIELDS: &str =
    "number,title,createdAt,closedAt,comments,closedByPullRequestsReferences,labels,author";
/// open の件数と古さに必要な欄。
const FLOW_OPEN_FIELDS: &str = "number,title,createdAt,author";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFlowIssue {
    number: u64,
    #[serde(default)]
    title: String,
    created_at: Option<String>,
    closed_at: Option<String>,
    #[serde(default)]
    comments: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    closed_by_pull_requests_references: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    labels: Vec<RawLabel>,
    author: Option<RawAuthor>,
}

#[derive(Debug, Deserialize)]
struct RawLabel {
    name: String,
}

#[derive(Debug, Deserialize)]
struct RawAuthor {
    login: String,
}

/// `gh issue list` で Issue を読む。`since`(`YYYY-MM-DD`)があれば、その日以後の起票だけを読む。
/// 起票の時刻を読めない行は捨てる。取得や解析に失敗したら `None`(判定しない)。
fn fetch_flow_issues(
    gh_bin: &str,
    repo: &str,
    state: &str,
    fields: &str,
    since: Option<&str>,
) -> Option<Vec<promotion_detect::issue_flow::FlowIssue>> {
    let mut cmd = std::process::Command::new(gh_bin);
    cmd.args([
        "issue", "list", "-R", repo, "--state", state, "--limit", "1000", "--json", fields,
    ]);
    if let Some(since) = since {
        cmd.args(["--search", &format!("created:>={since}")]);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let raw: Vec<RawFlowIssue> = serde_json::from_slice(&out.stdout).ok()?;
    Some(
        raw.into_iter()
            .filter_map(|r| {
                Some(promotion_detect::issue_flow::FlowIssue {
                    number: r.number,
                    title: r.title,
                    created: civil_time::parse_iso_epoch(r.created_at.as_deref()?)?,
                    closed: r.closed_at.as_deref().and_then(civil_time::parse_iso_epoch),
                    comments: r.comments.len(),
                    closed_by_pr: !r.closed_by_pull_requests_references.is_empty(),
                    labels: r.labels.into_iter().map(|l| l.name).collect(),
                    author: r.author.map(|a| a.login).unwrap_or_default(),
                })
            })
            .collect(),
    )
}

#[derive(Debug, Deserialize)]
struct RawCmdHash {
    session_id: String,
    hash: String,
}

fn read_cmd_hashes(path: &Path) -> Vec<promotion_detect::CmdHashRecord> {
    read_jsonl::<RawCmdHash>(path)
        .into_iter()
        .map(|r| promotion_detect::CmdHashRecord {
            session_id: r.session_id,
            hash: r.hash,
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct RawGateEvent {
    gate: String,
    decision: String,
}

fn read_gate_events(path: &Path) -> Vec<promotion_detect::GateEventRecord> {
    read_jsonl::<RawGateEvent>(path)
        .into_iter()
        .map(|r| promotion_detect::GateEventRecord {
            gate: r.gate,
            decision: r.decision,
        })
        .collect()
}

fn read_jsonl<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn scan_skill_blocks(skills_dir: &Path) -> std::collections::HashMap<String, Vec<String>> {
    let mut out = std::collections::HashMap::new();
    let Ok(entries) = std::fs::read_dir(skills_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(content) = std::fs::read_to_string(path.join("SKILL.md")) else {
            continue;
        };
        let blocks = promotion_detect::extract_shell_code_blocks(&content);
        if !blocks.is_empty() {
            out.insert(name.to_string(), blocks);
        }
    }
    out
}

fn scan_skip_ages(dirs: &SkipDirs<'_>, now: SystemTime) -> Vec<(String, u64)> {
    SKIP_FILES
        .iter()
        .filter_map(|(_, base, dir)| {
            let path = dirs.base(*base)?.join(dir).join(escape::SKIP_FILE);
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            let age = now.duration_since(modified).ok()?.as_secs();
            Some(((*dir).to_string(), age))
        })
        .collect()
}

/// 候補を 1 件、wrap-up inbox に入れる。入れた(`--add` が成功した)なら `true`。
/// 同名の open Issue がある・`--add` が失敗した・道具がないときは `false`(次回また試す)。
fn emit_candidate(
    wrapup_bin: &Path,
    inbox_path: &Path,
    repo: &str,
    title: &str,
    detail: &str,
    dry_run: bool,
) -> bool {
    let line = promotion_detect::inbox_line(title, detail, repo);
    if dry_run {
        println!("{line}");
        return true;
    }
    if !wrapup_bin.is_file() {
        return false;
    }
    let is_dup = std::process::Command::new(wrapup_bin)
        .args(["--check-dup", title, repo])
        .status()
        .map(|s| s.code() == Some(1))
        .unwrap_or(false);
    if is_dup {
        return false;
    }
    std::process::Command::new(wrapup_bin)
        .arg("--add")
        .arg(inbox_path)
        .arg(&line)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// cmd-hash-log は各行に `shape`(コマンドの形の閉じた語)を添える(ADR-1276)。
    /// 形を追加する前の古い行(`shape` がない)と、形つきの新しい行の両方を読める。
    #[test]
    fn cmd_hashes_with_and_without_a_shape_are_both_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cmd-hashes.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"hash":"aaaaaaaaaaaaaaaa","repo_key":"/r","session_id":"s1","ts_unix":1}"#,
                "\n",
                r#"{"hash":"bbbbbbbbbbbbbbbb","repo_key":"/r","session_id":"s2","shape":["inline-interp"],"ts_unix":2}"#,
                "\n"
            ),
        )
        .unwrap();
        let rows = read_cmd_hashes(&path);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].hash, "bbbbbbbbbbbbbbbb");
    }

    /// 逃げ道の表(`escape::ALL`)で skip ファイルを持つ項目と、この一覧が一致する。追加漏れがあると、
    /// 古い skip の滞留を見つける道具が、その逃げ道に盲目になる(2026-11-09 に 2 件の欠落が見つかった)。
    #[test]
    fn skip_files_cover_every_escape_hatch_with_a_skip_file() {
        let mut want: Vec<&str> = agent_session::escape::ALL
            .iter()
            .filter(|h| h.skip_file)
            .map(|h| h.stem)
            .collect();
        let mut have: Vec<&str> = SKIP_FILES.iter().map(|(h, _, _)| h.stem).collect();
        want.sort_unstable();
        have.sort_unstable();
        assert_eq!(have, want);
        let mut dirs: Vec<&str> = SKIP_FILES.iter().map(|(_, _, d)| *d).collect();
        dirs.sort_unstable();
        dirs.dedup();
        assert_eq!(dirs.len(), SKIP_FILES.len(), "ディレクトリ名が重複している");
    }

    /// 置き場の基準ごとに、skip ファイルを見つける(new-tool-guard は状態の置き場、codex-plan-gate は
    /// Codex の home)。置き場を取り違えると、その 1 件が永久に見つからない。
    #[test]
    fn skip_ages_are_read_from_each_gates_own_base() {
        let root = tempfile::tempdir().unwrap();
        let (claude, state, codex) = (
            root.path().join("claude"),
            root.path().join("state"),
            root.path().join("codex"),
        );
        for (base, dir) in [
            (&claude, "pr-gate"),
            (&claude, "plan-views"),
            (&state, "new-tool-guard"),
            (&codex, "codex-plan-gate"),
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            std::fs::write(base.join(dir).join(escape::SKIP_FILE), "").unwrap();
        }
        // 取り違えた置き場の skip は見つけない。
        std::fs::create_dir_all(claude.join("new-tool-guard")).unwrap();
        std::fs::write(claude.join("new-tool-guard").join(escape::SKIP_FILE), "").unwrap();
        let dirs = SkipDirs {
            claude_home: &claude,
            claude_state: &state,
            codex_home: Some(&codex),
        };
        let now = SystemTime::now() + std::time::Duration::from_secs(60);
        let mut found: Vec<String> = scan_skip_ages(&dirs, now)
            .into_iter()
            .map(|(gate, _)| gate)
            .collect();
        found.sort();
        assert_eq!(
            found,
            ["codex-plan-gate", "new-tool-guard", "plan-views", "pr-gate"]
        );
        // Codex の home が解決できないときは、その 1 件だけ見ない。
        let no_codex = SkipDirs {
            codex_home: None,
            ..dirs
        };
        assert_eq!(scan_skip_ages(&no_codex, now).len(), 3);
    }
}
