//! Stop hook の統合テスト(旧 `pr-gate.sh --selftest` の Stop 側ケース)。
//! 各 `// ok …` コメントが旧 selftest の `check` / `check_grep` 1 件に対応する。

mod common;
use common::*;

fn has(hay: &str, needle: &str) -> bool {
    hay.contains(needle)
}

// --- 対象外(完全沈黙) ---

#[test]
fn outside_allowlist_is_silent() {
    let fx = Fx::new();
    let other = fx.dir().join("other-repo");
    std::fs::create_dir_all(&other).unwrap();
    fx.git_in(&other, &["init", "-q"]);
    fx.git_in(
        &other,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/other/other.git",
        ],
    );
    let r = fx.run_in(
        &other,
        "stop",
        &format!(r#"{{"cwd":"{}"}}"#, other.display()),
        &[],
    );
    assert_eq!(r.code, 0); // ok   allowlist 外(stop): exit 0
    assert_eq!(r.stdout, ""); // ok   allowlist 外(stop): stdout 空
    assert_eq!(r.stderr, ""); // ok   allowlist 外(stop): stderr 空
}

#[test]
fn gh_missing_is_silent() {
    let mut fx = Fx::new();
    let nogh = fx.dir().join("nogh");
    std::fs::create_dir_all(&nogh).unwrap();
    for c in [
        "jq", "git", "awk", "sed", "grep", "basename", "dirname", "cat", "wc", "tr", "stat",
        "sleep", "date", "timeout", "mktemp", "find", "chmod", "mkdir",
    ] {
        let _ = std::os::unix::fs::symlink(which(c), nogh.join(c));
    }
    fx.path = nogh.display().to_string();
    let r = fx.stop("selftest-sid", &[]);
    assert_eq!(r.code, 0); // ok   gh 不在(stop): exit 0
    assert_eq!(r.all(), ""); // ok   gh 不在(stop): 出力なし
}

// --- G_push ---

#[test]
fn g_push_blocks_unpushed_head() {
    let fx = Fx::new();
    let r = fx.stop("selftest-sid", &[("PR_GATE_STUB_HEAD_OID", ZERO_OID)]);
    assert_eq!(r.code, 2); // ok   未push で block: exit 2
    assert!(has(&r.stderr, "未 push")); // ok   未push で block: メッセージに '未 push'
    assert!(has(&r.stderr, "bleep が deny")); // ok   未push で block: pre-push 迂回は bleep が deny する旨
}

/// 輸送: block は、終了コード 0 の標準出力の JSON(`decision: "block"`)で出る。標準エラーには理由を出さない。
/// 古い観測形(終了コード 2)への読み替えは、ハーネスの `run_in` が持つ。
#[test]
fn stop_block_travels_as_json_on_stdout() {
    let fx = Fx::new();
    let raw = fx.stop_raw("transport-sid", &[("PR_GATE_STUB_HEAD_OID", ZERO_OID)]);
    assert_eq!(raw.code, 0, "{}", raw.all());
    let v: serde_json::Value = serde_json::from_str(&raw.stdout).expect("stdout is JSON");
    assert_eq!(v["decision"], "block");
    let reason = v["reason"].as_str().expect("reason");
    assert!(has(reason, "未 push"), "{reason}");
    assert!(!has(&raw.stderr, "未 push"), "{}", raw.stderr);
    // 読み替えたあとの観測形は、同じ理由 + 改行
    let seen = fx.stop("transport-sid-2", &[("PR_GATE_STUB_HEAD_OID", ZERO_OID)]);
    assert_eq!(seen.code, 2);
    assert!(seen.stderr.ends_with('\n'));
}

// --- 同じ linked worktree を別のセッションが使っている(worktree-lease) ---

/// 本物の checkout から linked worktree を作り、そこで `session` が Bash を 1 回使った印
/// (lease)を置く。返すのは worktree のパス。
fn linked_worktree_used_by(fx: &Fx, session: &str) -> std::path::PathBuf {
    let wt = fx.dir().join("linked-wt");
    fx.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "other-topic",
        wt.to_str().unwrap(),
    ]);
    let used = serde_json::json!({
        "session_id": session, "cwd": wt, "tool_name": "Bash",
        "tool_input": {"command": "ls"}
    });
    assert!(worktree_lease::hook(&used.to_string()).is_none());
    wt
}

#[test]
fn another_live_session_in_the_same_linked_worktree_is_not_blamed() {
    let fx = Fx::new();
    let wt = linked_worktree_used_by(&fx, "other-session");
    let stdin = format!(
        r#"{{"cwd":"{}","session_id":"this-session"}}"#,
        wt.display()
    );
    // 別セッションが使っている間は、未 push の HEAD でも、このセッションの Stop を止めない。
    let r = fx.run_in(&wt, "stop", &stdin, &[("PR_GATE_STUB_HEAD_OID", ZERO_OID)]);
    assert_eq!(r.code, 0, "{}", r.all());
    assert_eq!(r.all(), "");
    // 使っているのが自分自身なら、従来どおり止める。
    let own = format!(
        r#"{{"cwd":"{}","session_id":"other-session"}}"#,
        wt.display()
    );
    let r = fx.run_in(&wt, "stop", &own, &[("PR_GATE_STUB_HEAD_OID", ZERO_OID)]);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(has(&r.stderr, "未 push"));
}

// --- G_unpushed (PR がまだないときの push 忘れ) ---

#[test]
fn g_unpushed_blocks_when_commits_not_on_remote() {
    let fx = Fx::new();
    fx.set_upstream(&fx.rev("HEAD~2"));
    let r = fx.stop("gu-behind-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 2); // ok   PR 無し + 未push commit あり: exit 2
    assert!(has(&r.stderr, "未 push の commit が 2 件")); // ok   PR 無し + 未push: 件数が出る
    assert!(has(&r.stderr, "gh pr create")); // ok   PR 無し + 未push: push と PR 作成まで促す
}

#[test]
fn g_unpushed_ignores_commits_already_on_a_lower_stack_branch() {
    // upstream も origin/<branch> もない新しい段のブランチ。下の段 (origin/lower) が
    // c1 まで push 済みなら、未 push は c2 の 1 件だけ(origin/main..HEAD の 2 件ではない)。
    let fx = Fx::new();
    fx.set_origin_head("main", None);
    fx.git(&["update-ref", "refs/remotes/origin/lower", &fx.rev("HEAD~1")]);
    let r = fx.stop("gu-stack-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 2); // ok   下の段に載らない commit が残る: exit 2
    assert!(has(&r.stderr, "未 push の commit が 1 件")); // ok   下の段の push 済み commit は数えない
}

#[test]
fn g_unpushed_silent_when_every_commit_is_on_a_lower_stack_branch() {
    let fx = Fx::new();
    fx.set_origin_head("main", None);
    fx.git(&["update-ref", "refs/remotes/origin/lower", &fx.real_head]);
    let r = fx.stop("gu-stack-clean-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    // 未 push は 0 件。(push 済みで PR がない G_pr の指摘は別の gate の仕事で、ここでは見ない)
    assert!(!has(&r.stderr, "未 push")); // ok   全 commit が下の段に載っている: 未 push と数えない
}

#[test]
fn g_unpushed_silent_when_head_is_the_head_of_a_merged_pr() {
    // squash マージのあと、ローカルに元の commit が残る。upstream(origin/main)との差では 2 件
    // 「未 push」だが、HEAD はマージ済みの PR の head と同じなので、push するものはない。
    let fx = Fx::new();
    fx.set_upstream(&fx.rev("HEAD~2"));
    let head = fx.real_head.clone();
    let r = fx.stop(
        "gu-merged-sid",
        &[
            ("PR_GATE_STUB_NO_PR", "1"),
            ("PR_GATE_STUB_MERGED_HEAD_OID", head.as_str()),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.all()); // ok   HEAD がマージ済み PR の head: block しない
    assert!(!has(&r.stderr, "未 push")); // ok   HEAD がマージ済み PR の head: 未 push と数えない
}

#[test]
fn g_unpushed_blocks_when_a_merged_pr_head_is_not_the_current_head() {
    // 同じ名前のブランチで以前の PR がマージ済みでも、いまの HEAD がその head と違えば、
    // 積んだ commit はまだ push していない。
    let fx = Fx::new();
    fx.set_upstream(&fx.rev("HEAD~2"));
    let older = fx.rev("HEAD~1");
    let r = fx.stop(
        "gu-merged-older-sid",
        &[
            ("PR_GATE_STUB_NO_PR", "1"),
            ("PR_GATE_STUB_MERGED_HEAD_OID", older.as_str()),
        ],
    );
    assert_eq!(r.code, 2); // ok   マージ済み PR の head が今の HEAD と違う: exit 2
    assert!(has(&r.stderr, "未 push の commit が 2 件")); // ok   従来どおり件数が出る
}

#[test]
fn g_unpushed_silent_when_all_pushed() {
    let fx = Fx::new();
    fx.set_upstream(&fx.real_head);
    let r = fx.stop("gu-clean-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 0); // ok   PR 無し + 未push commit 0 件: exit 0
    assert_eq!(r.all(), ""); // ok   PR 無し + 未push commit 0 件: 出力なし
}

// --- G_pr (push 済み・PR 無し・ahead>0 の block) ---
// default branch 名に "main" を使うと、init.defaultBranch が "main" の環境で
// 現在のブランチと一致し、branch==default_br の skip 条件で全ケースが素通りして
// しまう。専用名 gate-test-default にする。

fn gpr_fixture() -> Fx {
    let fx = Fx::new();
    fx.set_origin_head("gate-test-default", Some(&fx.rev("HEAD~2")));
    fx.set_upstream(&fx.real_head);
    fx
}

#[test]
fn g_pr_blocks_pushed_branch_without_pr() {
    let fx = gpr_fixture();
    let r = fx.stop("gpr-block-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 2); // ok   push 済み+PR無し+ahead>0: exit 2
    assert!(has(&r.stderr, "gh pr create")); // ok   push済み+PR無し: gh pr create を促す
    assert!(has(&r.stderr, "pr-description")); // ok   push済み+PR無し: pr-description を案内
}

#[test]
fn g_pr_silent_when_merged_pr_exists() {
    let fx = gpr_fixture();
    let r = fx.stop(
        "gpr-merged-sid",
        &[
            ("PR_GATE_STUB_NO_PR", "1"),
            ("PR_GATE_STUB_ALL_STATE", "MERGED"),
        ],
    );
    assert_eq!(r.code, 0); // ok   merged PR 既存: exit 0(squash 残骸を block しない)
    assert_eq!(r.all(), ""); // ok   merged PR 既存: 出力なし
}

#[test]
fn g_pr_silent_without_origin_head() {
    let fx = gpr_fixture();
    fx.git(&["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
    let r = fx.stop("gpr-nodefault-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 0); // ok   origin/HEAD 不明: exit 0(判定不能を断定に変えない)
    assert_eq!(r.all(), ""); // ok   origin/HEAD 不明: 出力なし
}

#[test]
fn g_pr_silent_when_ahead_zero() {
    let fx = gpr_fixture();
    fx.set_origin_head("gate-test-default", Some(&fx.real_head));
    let r = fx.stop("gpr-ahead0-sid", &[("PR_GATE_STUB_NO_PR", "1")]);
    assert_eq!(r.code, 0); // ok   ahead 0: exit 0(PR に値する commit がない)
    assert_eq!(r.all(), ""); // ok   ahead 0: 出力なし
}

// --- G_CI ---

fn ci(
    fx: &Fx,
    sid: &str,
    rules: Option<&str>,
    checks: &str,
    extra: &[(&str, &str)],
) -> common::Run {
    let checks = fx.write(&format!("{sid}-checks.json"), checks);
    let mut envs: Vec<(&str, String)> = vec![
        ("PR_GATE_STUB_HEAD_OID", fx.real_head.clone()),
        ("PR_GATE_STUB_CHECKS_FILE", checks),
    ];
    if let Some(r) = rules {
        envs.push((
            "PR_GATE_STUB_RULES_FILE",
            fx.write(&format!("{sid}-rules.json"), r),
        ));
    }
    let mut all: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    all.extend_from_slice(extra);
    fx.stop(sid, &all)
}

#[test]
fn g_ci_all_required_pass() {
    // G_CI (PASS 経路の到達可能性 — #26 の回帰対象)
    let fx = Fx::new();
    let r = ci(&fx, "pass-sid", Some(RULES_2), CHECKS_2PASS, &[]);
    assert_eq!(r.code, 0); // ok   push 済み + 全 required pass: 素通り(exit 0)
}

#[test]
fn g_ci_rules_api_failure_blocks() {
    // G_CI (required 無しと API 障害を区別する — #135 の回帰対象)
    let fx = Fx::new();
    let r = ci(
        &fx,
        "apifail-sid",
        None,
        CHECKS_2PASS,
        &[("PR_GATE_STUB_RULES_FAIL", "1")],
    );
    assert_eq!(r.code, 2); // ok   rules/branches の gh api 失敗: exit 2(quiesce に縮退しない)
    assert!(has(&r.stderr, "取得に失敗")); // ok   API 障害メッセージ
}

#[test]
fn g_ci_no_checks_blocks() {
    let fx = Fx::new();
    let r = ci(&fx, "empty-sid", None, "[]", &[]);
    assert_eq!(r.code, 2); // ok   チェック0件: exit 2
    assert!(has(&r.stderr, "1 件も報告されていません")); // ok   チェック0件: メッセージ
}

#[test]
fn g_ci_missing_required_blocks() {
    let fx = Fx::new();
    let r = ci(&fx, "missing-sid", Some(RULES_2), CHECKS_1OF2, &[]);
    assert_eq!(r.code, 2); // ok   2件中1件しか出現していない: exit 2
    assert!(has(&r.stderr, "job-b")); // ok   未出現の job-b が列挙される
}

#[test]
fn g_ci_partial_pending_blocks() {
    // R2-C-1 / R2-C-2 の核心: job-a が pass でも、E の job-b がまだ pending なら
    // 部分集合が緑でも素通りしない(`gh pr checks --watch` は呼ばない)。
    let fx = Fx::new();
    let r = ci(
        &fx,
        "partial-sid",
        Some(RULES_2),
        CHECKS_PARTIAL_PENDING,
        &[],
    );
    assert_eq!(r.code, 2); // ok   部分 pending は block される
    assert!(has(&r.stderr, "pending")); // ok   pending メッセージ
}

// --- G_CI と背景の待機(pr-checks-wait を背景で起動してターンを終える) ---
// transcript の形は agent-session の `pending_background_tasks` のテストと同じ:
// 開始は `toolUseResult.backgroundTaskId`、完了は queued_command の task-notification。

const BG_STARTED: &str = r#"{"type":"user","toolUseResult":{"backgroundTaskId":"bg1","stdout":"","stderr":""}}
"#;
const BG_DONE: &str = r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>bg1</task-id>\n<status>completed</status>\n</task-notification>"}}
"#;

/// `ci()` と同じ状況に、`transcript`(None なら `transcript_path` 自体を渡さない)を追加して
/// Stop を流す。
fn ci_with_transcript(
    fx: &Fx,
    sid: &str,
    checks: &str,
    transcript: Option<&str>,
    extra: &[(&str, &str)],
) -> common::Run {
    let rules = fx.write(&format!("{sid}-rules.json"), RULES_2);
    let checks = fx.write(&format!("{sid}-checks.json"), checks);
    let mut all = vec![
        ("PR_GATE_STUB_HEAD_OID", fx.real_head.as_str()),
        ("PR_GATE_STUB_RULES_FILE", rules.as_str()),
        ("PR_GATE_STUB_CHECKS_FILE", checks.as_str()),
    ];
    all.extend_from_slice(extra);
    let stdin = match transcript {
        Some(body) => {
            let path = fx.write(&format!("{sid}-transcript.jsonl"), body);
            format!(
                r#"{{"cwd":"{}","session_id":"{sid}","transcript_path":"{path}"}}"#,
                fx.repo.display()
            )
        }
        None => fx.hookinput(sid),
    };
    fx.run_in(&fx.repo, "stop", &stdin, &all)
}

#[test]
fn g_ci_pending_or_missing_is_advisory_while_a_background_task_is_running() {
    for (sid, checks) in [
        ("bg-pending-sid", CHECKS_PARTIAL_PENDING),
        ("bg-missing-sid", CHECKS_1OF2),
    ] {
        let fx = Fx::new();
        let r = ci_with_transcript(&fx, sid, checks, Some(BG_STARTED), &[]);
        assert_eq!(r.code, 0, "{sid}: {}", r.stderr); // 未完了の背景タスクあり: block せず exit 0
        assert!(has(&r.stderr, "未完了の背景タスク"), "{sid}: {}", r.stderr); // advisory に出る
    }
}

#[test]
fn g_ci_still_blocks_without_a_pending_background_task() {
    let fx = Fx::new();
    // 開始と完了通知が揃っている(背景タスクは終わった)
    let done = format!("{BG_STARTED}{BG_DONE}");
    let r = ci_with_transcript(&fx, "bg-done-sid", CHECKS_PARTIAL_PENDING, Some(&done), &[]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "pending"), "{}", r.stderr);
    // transcript がない・背景タスクの記録がない
    let r = ci_with_transcript(&fx, "bg-none-sid", CHECKS_PARTIAL_PENDING, None, &[]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    let r = ci_with_transcript(&fx, "bg-empty-sid", CHECKS_PARTIAL_PENDING, Some(""), &[]);
    assert_eq!(r.code, 2, "{}", r.stderr);
}

#[test]
fn g_ci_red_still_blocks_while_a_background_task_is_running() {
    // 赤は待っても直らない。背景の待機があっても block する。
    let fx = Fx::new();
    let r = ci_with_transcript(
        &fx,
        "bg-red-sid",
        CHECKS_PARTIAL_FAIL,
        Some(BG_STARTED),
        &[],
    );
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "CI が赤です"), "{}", r.stderr);
}

#[test]
fn g_ci_failed_job_blocks_with_log_command() {
    let fx = Fx::new();
    let r = ci(&fx, "failsid", Some(RULES_2), CHECKS_PARTIAL_FAIL, &[]);
    assert_eq!(r.code, 2); // ok   job-b が fail: exit 2
    assert!(has(&r.stderr, "job-b")); // ok   失敗ジョブ名が出る
    assert!(has(&r.stderr, "gh run view 1 --log-failed --job 12")); // ok   gh run view コマンドが出る
}

#[test]
fn g_ci_quiesce_pass_with_note() {
    // G_CI (stacked PR: required 0件 → quiesce フォールバック)
    let fx = Fx::new();
    let r = ci(
        &fx,
        "quiesce-pass-sid",
        Some("[]"),
        CHECKS_QUIESCE_PASS,
        &[],
    );
    assert_eq!(r.code, 0); // ok   stacked PR + 全チェック pass: 素通り(exit 0)
    assert!(has(&r.stderr, "ruleset の対象外")); // ok   stacked PR: 注記が出る
}

#[test]
fn g_ci_quiesce_fail_blocks() {
    let fx = Fx::new();
    let r = ci(
        &fx,
        "quiesce-fail-sid",
        Some("[]"),
        CHECKS_QUIESCE_FAIL,
        &[],
    );
    assert_eq!(r.code, 2); // ok   stacked PR + 1件 fail: exit 2
}

#[test]
fn g_ci_required_green_passes_while_other_check_is_pending() {
    // required 全緑の時点で OK: required でない altair の pending は待たない。
    let fx = Fx::new();
    let r = ci(
        &fx,
        "req-green-sid",
        Some(RULES_2),
        CHECKS_REQ_PASS_OTHER_PENDING,
        &[],
    );
    assert_eq!(r.code, 0); // ok   E 全緑 + E 外 pending: 素通り
}

#[test]
fn g_ci_non_required_red_blocks_before_required_finish() {
    // 赤 1 件で即 NG: required(job-a/b)がまだ pending でも、lint が赤なら待たずに block。
    let fx = Fx::new();
    let r = ci(
        &fx,
        "other-red-sid",
        Some(RULES_2),
        CHECKS_OTHER_FAIL_REQ_PENDING,
        &[],
    );
    assert_eq!(r.code, 2); // ok   E 外の赤でも即 block
    assert!(has(&r.stderr, "CI が赤です")); // ok   赤のメッセージ(pending のメッセージではない)
    assert!(has(&r.stderr, "lint")); // ok   赤のチェック名が出る
}

#[test]
fn g_ci_never_calls_watch_and_points_to_pr_checks_wait() {
    // 案内先は `pr-checks-wait`。`gh pr checks --watch` は(スタブが exit 97 で落とすので)
    // 呼ばれていれば結果が変わる。ログでも呼ばれていないことを読む。
    let fx = Fx::new();
    let log = fx.write("gh.log", "");
    let r = ci(
        &fx,
        "no-watch-sid",
        Some(RULES_2),
        CHECKS_PARTIAL_PENDING,
        &[("PR_GATE_STUB_LOG", log.as_str())],
    );
    assert_eq!(r.code, 2);
    assert!(has(&r.stderr, "pr-checks-wait")); // ok   待ち方の案内
    assert!(!has(&r.stderr, "gh pr checks --watch")); // ok   旧案内は出ない
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains("pr checks")); // ok   取り直しは行った
    assert!(!calls.contains("--watch")); // ok   --watch は一度も呼ばない
}

#[test]
fn g_ci_stacked_pr_uses_default_branch_required() {
    // base が ruleset の対象外(stacked PR)でも、既定ブランチの required が全緑なら
    // quiesce でなく E で判定する(E 外 pending を待たない)。注記が出る。
    let fx = Fx::new();
    fx.set_origin_head("main", None);
    let default_rules = fx.write("default-rules.json", RULES_2);
    let r = ci(
        &fx,
        "stacked-default-sid",
        Some("[]"),
        CHECKS_REQ_PASS_OTHER_PENDING,
        &[
            ("PR_GATE_STUB_BASE", "feature-x"),
            ("PR_GATE_STUB_RULES_DEFAULT_FILE", default_rules.as_str()),
        ],
    );
    assert_eq!(r.code, 0); // ok   既定ブランチの required が全緑: 素通り
    assert!(has(&r.stderr, "既定ブランチ main の required")); // ok   注記
}

// --- G_link (PR 本文 → Issue のリンク) ---
// push 済み + 全 required pass、つまり「あとは終わるだけ」の状態で回す。

#[test]
fn g_link_missing_blocks_and_merges_with_visual() {
    let fx = Fx::new();
    let r = fx.glink("link-missing-sid", "本文に Issue への言及が一切ない PR。");
    assert_eq!(r.code, 2); // ok   closing keyword も No-Issue: もない: exit 2
    assert!(has(&r.stderr, "Closes #<番号>")); // ok   block メッセージが Closes を教える
    assert!(has(&r.stderr, "No-Issue: <理由>")); // ok   block メッセージが No-Issue: を教える
                                                 // この body は視覚証跡もないので、G_link と G_visual が 1 つの block に合流する。
    assert!(has(&r.stderr, "gh pr edit")); // ok   同じ block に --attach の案内も乗る
    assert!(has(&r.stderr, "No-Visual: <理由>")); // ok   同じ block に No-Visual: の案内も乗る
}

#[test]
fn g_link_mention_without_keyword_blocks() {
    // #28/#29 を実質解決した PR は Issue に一切言及していなかった。
    let fx = Fx::new();
    let r = fx.glink(
        "link-mention-only-sid",
        "関連: #30 の調査で見つけた問題を直す。",
    );
    assert_eq!(r.code, 2); // ok   番号への言及はあるが keyword がない: exit 2
}

#[test]
fn g_link_accepted_forms() {
    let fx = Fx::new();
    let cases = [
        // ok   Closes #N: 素通り(exit 0)
        ("link-closes-sid", "本文。\n\nCloses #30\nNo-Visual: selftest"),
        // ok   大文字 + コロン形式も GitHub の仕様どおり受理
        ("link-colon-sid", "CLOSES: #30\nNo-Visual: selftest"),
        // ok   クロスリポジトリ形式を受理
        ("link-crossrepo-sid", "Fixes octo-org/octo-repo#100\nNo-Visual: selftest"),
        // ok   issue URL 形式を受理
        (
            "link-url-sid",
            "Resolves https://github.com/example/example/issues/7\nNo-Visual: selftest",
        ),
        // ok   No-Issue: + 理由: 素通り(exit 0)
        (
            "link-noissue-sid",
            "No-Issue: セッション中に生まれた作業で対応 Issue がない\nNo-Visual: selftest",
        ),
        // ok   コード外に本物があれば LINKED(exit 0)
        (
            "link-fence-plus-real-sid",
            "規約の例:\n\n```\nCloses #99\n```\n\nCloses #30\nNo-Visual: selftest",
        ),
        // ok   コード内 keyword + No-Issue: は No-Issue: が効く(exit 0)
        (
            "link-code-then-noissue-sid",
            "`Closes #99` の書き方を説明する PR。\n\nNo-Issue: 規約を説明するだけで対応 Issue はない\nNo-Visual: selftest",
        ),
    ];
    for (sid, body) in cases {
        let r = fx.glink(sid, body);
        assert_eq!(r.code, 0, "{sid}: {}", r.stderr);
    }
}

#[test]
fn g_link_keyword_list_blocks_and_names_the_dropped_refs() {
    // `Closes #30 #31` は #30 しか閉じない(1 keyword 1 Issue、#722)。
    // keyword 自体はあるので「なし」とは別の理由で block する。
    let fx = Fx::new();
    let r = fx.glink("link-list-sid", "Closes #30 #31\nNo-Visual: selftest");
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "番号を並べた書き方")); // ok   理由を名指しする
    assert!(has(&r.stderr, "#31")); // ok   閉じられない参照を挙げる
    assert!(!has(&r.stderr, "closing keyword なし")); // ok   「keyword なし」とは区別する
}

#[test]
fn g_link_rejected_forms() {
    let fx = Fx::new();
    let cases = [
        // ok   理由のない No-Issue: は逃がさない(exit 2)
        ("link-noissue-bare-sid", "No-Issue:"),
        // ok   インラインのコードスパン内の keyword は数えない(exit 2)
        (
            "link-inline-code-sid",
            "本文に `Closes #30` と書く規約を説明する PR。",
        ),
        // ok   fenced code block 内の keyword は数えない(exit 2)
        (
            "link-fence-sid",
            "規約の例:\n\n```\nCloses #30\n```\n\n説明の続き。",
        ),
    ];
    for (sid, body) in cases {
        let r = fx.glink(sid, body);
        assert_eq!(r.code, 2, "{sid}: {}", r.stderr);
    }
}

#[test]
fn g_link_and_visual_ride_on_g_push() {
    // G_push が止める場面では、本文の指摘は単独 block ではなく相乗りで伝える。
    let fx = Fx::new();
    let r = fx.stop(
        "link-rider-sid",
        &[
            ("PR_GATE_STUB_HEAD_OID", ZERO_OID),
            ("PR_GATE_STUB_PR_BODY", "言及なし"),
        ],
    );
    assert_eq!(r.code, 2); // ok   G_push block 時: exit 2
    assert!(has(&r.stderr, "closing keyword なし")); // ok   G_push block に G_link が相乗りする
    assert!(has(&r.stderr, "視覚証跡がありません")); // ok   G_push block に G_visual も相乗りする
    assert!(has(&r.stderr, "未 push")); // ok   G_push の指摘も残る
}

fn offbase(fx: &Fx, sid: &str) -> common::Run {
    ci(
        fx,
        sid,
        Some("[]"),
        CHECKS_QUIESCE_PASS,
        &[
            ("PR_GATE_STUB_BASE", "stacked-base"),
            ("PR_GATE_STUB_PR_BODY", "Closes #30\nNo-Visual: selftest"),
        ],
    )
}

#[test]
fn g_link_offbase_advisory() {
    // closing keyword は default branch へのマージでのみ発火する(GitHub 公式)。
    let fx = Fx::new();
    fx.set_origin_head("main", None);
    let r = offbase(&fx, "link-offbase-sid");
    assert_eq!(r.code, 0); // ok   base が default branch でない: block はしない(exit 0)
    assert!(has(&r.stderr, "発火しません")); // ok   発火しない旨の advisory が出る
}

#[test]
fn g_link_offbase_without_origin_head_is_quiet() {
    let fx = Fx::new();
    let r = offbase(&fx, "link-nohead-sid");
    assert_eq!(r.code, 0); // ok   origin/HEAD 不明: exit 0
    assert!(!has(&r.stderr, "発火しません")); // ok   origin/HEAD 不明: 発火しない旨は出さない
}

// --- 中断ハンドオフ(Handoff: #N — G_link / G_CI の緩和) ---
// CI が揃っていない(チェック 0 件、G_CI 単独なら block)状態で回し、Handoff
// 成立時だけそれが advisory に下がることを検査する。

type Envs<'a> = &'a [(&'a str, &'a str)];

const HANDOFF_BODY: &str = "作業ログ。\n\nHandoff: #1\nNo-Visual: selftest";

fn ghandoff(fx: &Fx, sid: &str, body: &str, extra: &[(&str, &str)]) -> common::Run {
    let mut envs = vec![("PR_GATE_STUB_PR_BODY", body)];
    envs.extend_from_slice(extra);
    ci(fx, sid, None, "[]", &envs)
}

#[test]
fn handoff_draft_open_relaxes_link_and_ci() {
    let fx = Fx::new();
    let r = ghandoff(
        &fx,
        "handoff-ok-sid",
        HANDOFF_BODY,
        &[("PR_GATE_STUB_DRAFT", "true")],
    );
    assert_eq!(r.code, 0); // ok   draft+Handoff+open: 素通り(exit 0)
    assert!(has(&r.stderr, "中断")); // ok   closing keyword 省略を許容する advisory
    assert!(has(&r.stderr, "G_CI: EMPTY")); // ok   G_CI も advisory に下がる
}

#[test]
fn handoff_not_relaxed_cases() {
    let fx = Fx::new();
    let fenced = "本文。\n\nCloses #30\nNo-Visual: selftest\n\n```\nHandoff: #1\n```";
    let cases: [(&str, &str, Envs); 5] = [
        // ok   非 draft + Handoff: 緩和されず block(exit 2)
        ("handoff-nondraft-sid", HANDOFF_BODY, &[]),
        // ok   draft+Handoff+参照先が closed: 判定不能扱いで block(exit 2)
        (
            "handoff-closed-sid",
            HANDOFF_BODY,
            &[
                ("PR_GATE_STUB_DRAFT", "true"),
                ("PR_GATE_STUB_HANDOFF_STATE", "CLOSED"),
            ],
        ),
        // ok   draft+Handoff+gh issue view 失敗: fail-closed で block(exit 2)
        (
            "handoff-apifail-sid",
            HANDOFF_BODY,
            &[
                ("PR_GATE_STUB_DRAFT", "true"),
                ("PR_GATE_STUB_HANDOFF_FAIL", "1"),
            ],
        ),
        // ok   fenced code block 内の Handoff は数えない(G_CI が block、exit 2)
        (
            "handoff-fenced-sid",
            fenced,
            &[("PR_GATE_STUB_DRAFT", "true")],
        ),
        // ok   draft だが Handoff 行自体がない: G_link が block(exit 2)
        (
            "handoff-none-sid",
            "本文にはどの Issue への言及もない。",
            &[("PR_GATE_STUB_DRAFT", "true")],
        ),
    ];
    for (sid, body, extra) in cases {
        let r = ghandoff(&fx, sid, body, extra);
        assert_eq!(r.code, 2, "{sid}: {}", r.stderr);
    }
}

// --- G_visual (PR 本文の Before/After 視覚証跡) ---
// body には常に Closes #1 を含め、G_link 側を LINKED に固定して切り出す。

#[test]
fn g_visual_accepted_forms() {
    let fx = Fx::new();
    let cases = [
        // ok   user-attachments 画像: 素通り(exit 0)
        (
            "visual-image-sid",
            "Closes #1\n\n## Before / After\n\n![After](https://github.com/user-attachments/assets/abc123-def456)",
        ),
        // ok   Before/After 見出し配下の fenced code block: 素通り(exit 0)
        (
            "visual-codeblock-sid",
            "Closes #1\n\n## Before / After\n\n```\n- before: 3 columns\n+ after:  4 columns\n```",
        ),
        // ok   No-Visual: + 理由: 素通り(exit 0)
        ("visual-noissue-sid", "Closes #1\nNo-Visual: 外観に影響しない内部リファクタ"),
    ];
    for (sid, body) in cases {
        let r = fx.glink(sid, body);
        assert_eq!(r.code, 0, "{sid}: {}", r.stderr);
    }
}

#[test]
fn g_visual_missing_blocks_with_guidance() {
    let fx = Fx::new();
    let r = fx.glink("visual-missing-sid", "Closes #1");
    assert_eq!(r.code, 2); // ok   証跡が何もない: exit 2
    assert!(has(&r.stderr, "gh pr edit")); // ok   証跡なし: --attach の案内が出る
    assert!(has(&r.stderr, "No-Visual: <理由>")); // ok   証跡なし: No-Visual: の案内が出る
}

#[test]
fn g_visual_rejected_forms() {
    let fx = Fx::new();
    let cases = [
        // ok   理由のない No-Visual: は逃がさない(exit 2)
        ("visual-noissue-bare-sid", "Closes #1\nNo-Visual:"),
        // ok   インラインのコードスパン内の画像記法は数えない(exit 2)
        (
            "visual-inline-code-sid",
            "Closes #1\n\n## Before / After\n\n画像記法の例: `![After](https://github.com/user-attachments/assets/abc)` の形で貼る。",
        ),
        // ok   Before/After 以外の見出し配下の fence は数えない(exit 2)
        (
            "visual-wrong-heading-sid",
            "Closes #1\n\n## 検証\n\n```\n$ nix flake check\n...\n```",
        ),
        // ok   ローカルパスの画像記法はアップロード未証明として扱う(exit 2)
        (
            "visual-local-path-sid",
            "Closes #1\n\n## Before / After\n\n![Before](./before.png)\n![After](./after.png)",
        ),
    ];
    for (sid, body) in cases {
        let r = fx.glink(sid, body);
        assert_eq!(r.code, 2, "{sid}: {}", r.stderr);
    }
}

// --- G_stack (stacked PR チェーンの link 検査、ADR-0027) ---

const CHAIN_2: &str = r#"[{"number":38,"headRefName":"stage1","baseRefName":"main"},{"number":39,"headRefName":"stage2","baseRefName":"stage1"}]"#;
const CHAIN_1: &str = r#"[{"number":38,"headRefName":"stage1","baseRefName":"main"}]"#;
const STACKS_LINKED: &str = r#"[{"open":true,"pull_requests":[{"number":38},{"number":39}]}]"#;

/// 旧 selftest の `gstack <sid> <branch> <pr_num> <base> <chain> [<stacks>] [<stacks_rc>] [<ext_rc>]`。
#[allow(clippy::too_many_arguments)]
fn gstack(
    fx: &Fx,
    sid: &str,
    br: &str,
    num: &str,
    base: &str,
    chain: &str,
    stacks: Option<&str>,
    stacks_rc: &str,
    ext_rc: &str,
) -> common::Run {
    fx.git(&["switch", "-q", br]);
    let chainf = fx.write(&format!("{sid}-chain.json"), chain);
    let stacksf = stacks
        .map(|s| fx.write(&format!("{sid}-stacks.json"), s))
        .unwrap_or_default();
    ci(
        fx,
        sid,
        Some("[]"),
        CHECKS_QUIESCE_PASS,
        &[
            ("PR_GATE_STUB_PR_NUM", num),
            ("PR_GATE_STUB_BASE", base),
            ("PR_GATE_STUB_CHAIN_FILE", &chainf),
            ("PR_GATE_STUB_STACKS_FILE", &stacksf),
            ("PR_GATE_STUB_STACKS_RC", stacks_rc),
            ("PR_GATE_STUB_STACK_EXT_RC", ext_rc),
        ],
    )
}

fn stack_fixture() -> Fx {
    let fx = Fx::new();
    fx.git(&["branch", "-q", "stage1"]);
    fx.git(&["branch", "-q", "stage2"]);
    fx
}

#[test]
fn g_stack_unlinked_chain_blocks() {
    let fx = stack_fixture();
    let r = gstack(
        &fx,
        "chain-block-sid",
        "stage2",
        "39",
        "stage1",
        CHAIN_2,
        Some("[]"),
        "0",
        "0",
    );
    assert_eq!(r.code, 2); // ok   チェーンあり・未リンクは block(exit 2)
    assert!(has(&r.stderr, "gh stack link 38 39")); // ok   gh stack link コマンドを案内(PR番号、bottom→top)
}

#[test]
fn g_stack_link_is_not_asked_while_ci_is_still_running() {
    // gh stack link は CI が緑になってから 1 回だけ行う手順(stacked-pr スキル)。
    // CI 待ちの block(未出現・pending)には載せず、通った後の単独 block だけが案内する。
    let fx = stack_fixture();
    fx.git(&["switch", "-q", "stage2"]);
    let chain = fx.write("rider-chain.json", CHAIN_2);
    let stacks = fx.write("rider-stacks.json", "[]");
    let stack_env = [
        ("PR_GATE_STUB_PR_NUM", "39"),
        ("PR_GATE_STUB_BASE", "stage1"),
        ("PR_GATE_STUB_CHAIN_FILE", chain.as_str()),
        ("PR_GATE_STUB_STACKS_FILE", stacks.as_str()),
    ];

    // CI 未出現(required 2 件中 1 件)の block
    let r = ci(
        &fx,
        "rider-missing-sid",
        Some(RULES_2),
        CHECKS_1OF2,
        &stack_env,
    );
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "job-b"), "{}", r.stderr); // CI 待ちの block である
    assert!(!has(&r.stderr, "gh stack link"), "{}", r.stderr); // stack の案内は載らない

    // CI が pending の block
    let r = ci(
        &fx,
        "rider-pending-sid",
        Some(RULES_2),
        CHECKS_PARTIAL_PENDING,
        &stack_env,
    );
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "pending"), "{}", r.stderr);
    assert!(!has(&r.stderr, "gh stack link"), "{}", r.stderr);

    // CI が通った後の単独 block には載る
    let r = ci(
        &fx,
        "rider-pass-sid",
        Some(RULES_2),
        CHECKS_2PASS,
        &stack_env,
    );
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "gh stack link 38 39"), "{}", r.stderr);
}

#[test]
fn g_stack_link_waits_for_green_even_when_ci_is_left_to_a_background_task() {
    // 背景の待機に任せて CI を block しなかったターンでも、CI が緑でないうちは
    // 単独 block で stack のリンクを求めない。
    let fx = stack_fixture();
    fx.git(&["switch", "-q", "stage2"]);
    let chain = fx.write("bgstack-chain.json", CHAIN_2);
    let stacks = fx.write("bgstack-stacks.json", "[]");
    let r = ci_with_transcript(
        &fx,
        "bgstack-sid",
        CHECKS_PARTIAL_PENDING,
        Some(BG_STARTED),
        &[
            ("PR_GATE_STUB_PR_NUM", "39"),
            ("PR_GATE_STUB_BASE", "stage1"),
            ("PR_GATE_STUB_CHAIN_FILE", chain.as_str()),
            ("PR_GATE_STUB_STACKS_FILE", stacks.as_str()),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(!has(&r.stderr, "gh stack link"), "{}", r.stderr);
}

#[test]
fn g_stack_link_is_not_asked_while_another_stage_is_still_pending() {
    // 現在の PR(#39)の CI が緑でも、チェーンの別の段(#38)の CI が pending のうちは、
    // `gh stack link` を求めて block しない。link は全段の CI が緑になってから 1 回だけ。
    let fx = stack_fixture();
    fx.git(&["switch", "-q", "stage2"]);
    let chain = fx.write("otherpending-chain.json", CHAIN_2);
    let stacks = fx.write("otherpending-stacks.json", "[]");
    let other = fx.write("otherpending-checks-38.json", CHECKS_PARTIAL_PENDING);
    let r = ci(
        &fx,
        "otherpending-sid",
        Some("[]"),
        CHECKS_QUIESCE_PASS,
        &[
            ("PR_GATE_STUB_PR_NUM", "39"),
            ("PR_GATE_STUB_BASE", "stage1"),
            ("PR_GATE_STUB_CHAIN_FILE", chain.as_str()),
            ("PR_GATE_STUB_STACKS_FILE", stacks.as_str()),
            ("PR_GATE_STUB_CHECKS_FILE_38", other.as_str()),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(!has(&r.stderr, "gh stack link 38 39"), "{}", r.stderr);
    assert!(
        has(&r.stderr, "別の段(#38)の CI が pending"),
        "{}",
        r.stderr
    );

    // 別の段も緑なら、従来どおり案内する。
    let green = fx.write("otherpending-checks-38-green.json", CHECKS_QUIESCE_PASS);
    let r = ci(
        &fx,
        "otherpending-green-sid",
        Some("[]"),
        CHECKS_QUIESCE_PASS,
        &[
            ("PR_GATE_STUB_PR_NUM", "39"),
            ("PR_GATE_STUB_BASE", "stage1"),
            ("PR_GATE_STUB_CHAIN_FILE", chain.as_str()),
            ("PR_GATE_STUB_STACKS_FILE", stacks.as_str()),
            ("PR_GATE_STUB_CHECKS_FILE_38", green.as_str()),
        ],
    );
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(has(&r.stderr, "gh stack link 38 39"), "{}", r.stderr);
}

#[test]
fn g_stack_linked_chain_passes() {
    let fx = stack_fixture();
    let r = gstack(
        &fx,
        "chain-linked-sid",
        "stage2",
        "39",
        "stage1",
        CHAIN_2,
        Some(STACKS_LINKED),
        "0",
        "0",
    );
    assert_eq!(r.code, 0); // ok   リンク済みは pass(exit 0)
}

#[test]
fn g_stack_single_pr_is_silent() {
    let fx = stack_fixture();
    let r = gstack(
        &fx,
        "chain-single-sid",
        "stage1",
        "38",
        "main",
        CHAIN_1,
        Some("[]"),
        "0",
        "0",
    );
    assert_eq!(r.code, 0); // ok   単独 PR(chain size 1)は沈黙・pass(exit 0)
}

#[test]
fn g_stack_without_extension_is_advisory() {
    let fx = stack_fixture();
    let r = gstack(
        &fx,
        "chain-noext-sid",
        "stage2",
        "39",
        "stage1",
        CHAIN_2,
        None,
        "0",
        "1",
    );
    assert_eq!(r.code, 0); // ok   gh-stack 拡張不在は advisory 降格・pass(exit 0)
    assert!(has(&r.stderr, "gh-stack 拡張がない")); // ok   拡張不在の advisory 文言
}

#[test]
fn g_stack_api_failure_is_advisory() {
    let fx = stack_fixture();
    let r = gstack(
        &fx,
        "chain-apifail-sid",
        "stage2",
        "39",
        "stage1",
        CHAIN_2,
        Some("[]"),
        "1",
        "0",
    );
    assert_eq!(r.code, 0); // ok   stacks API 失敗は advisory 降格・pass(exit 0)
    assert!(has(&r.stderr, "stacks API の取得に失敗")); // ok   stacks API 失敗の advisory 文言
}

// --- escalate (独自カウンタ + 上限) ---

#[test]
fn escalates_after_max_blocks_then_passes() {
    let fx = Fx::new();
    let mut last = None;
    // 同じ文面の連続での escalate(`PR_GATE_SAME_BLOCK_LIMIT`)は切って、block の総回数の上限だけを見る。
    let off = [("PR_GATE_SAME_BLOCK_LIMIT", "0")];
    for _ in 0..6 {
        last = Some(fx.stop("esc-sid", &off));
    }
    let last = last.unwrap();
    // ok   6 回目で escalate 文言
    assert_eq!(
        last.stderr
            .lines()
            .filter(|l| l.contains("AskUserQuestion"))
            .count(),
        1
    );
    let r = fx.stop("esc-sid", &off);
    assert_eq!(r.code, 0); // ok   escalated 後は素通り(exit 0)
    assert_eq!(r.all(), ""); // ok   escalated 後は出力なし
}

#[test]
fn escalates_early_when_the_same_block_repeats_then_passes() {
    // F9: 同じ文面の block が連続したら、上限(6 回)を待たずに GO/NO-GO へ進める(既定は 2 回目)。
    let fx = Fx::new();
    let first = fx.stop("same-sid", &[]);
    assert_eq!(first.code, 2, "1 回目は通常の block");
    assert!(!has(&first.stderr, "AskUserQuestion"), "{}", first.stderr);
    let second = fx.stop("same-sid", &[]);
    assert_eq!(second.code, 2);
    assert!(
        has(&second.stderr, "同じ内容で 2 回続けてブロックしました"),
        "{}",
        second.stderr
    );
    assert!(has(&second.stderr, "AskUserQuestion"));
    // escalated 後は素通り。
    let third = fx.stop("same-sid", &[]);
    assert_eq!(third.code, 0);
    assert_eq!(third.all(), "");
}

#[test]
fn the_same_block_limit_counts_only_consecutive_identical_blocks() {
    // 上限 3: 同じ文面が 2 回続いても escalate しない。3 回続いたときだけ escalate する。
    let fx = Fx::new();
    let three = [("PR_GATE_SAME_BLOCK_LIMIT", "3")];
    for _ in 0..2 {
        let r = fx.stop("same3-sid", &three);
        assert_eq!(r.code, 2);
        assert!(!has(&r.stderr, "AskUserQuestion"), "{}", r.stderr);
    }
    let r = fx.stop("same3-sid", &three);
    assert!(
        has(&r.stderr, "同じ内容で 3 回続けてブロックしました"),
        "{}",
        r.stderr
    );
}

// --- G_prior(ADR-543)— 移植時に追加(旧 selftest は new-tool-guard バイナリの
// 有無に依存するため検査していなかった。Rust 版は判定関数を直接リンクする) ---

#[test]
fn g_prior_blocks_new_tool_without_kizon() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.repo.join("scripts")).unwrap();
    std::fs::write(fx.repo.join("scripts/a"), "#!/bin/sh\n").unwrap();
    std::fs::write(fx.repo.join("scripts/b"), "x\n").unwrap();
    fx.git(&["add", "scripts"]);
    fx.commit("tools");
    let head = fx.rev("HEAD");
    let checks = fx.write("c.json", CHECKS_QUIESCE_PASS);
    let base_env = [
        ("PR_GATE_STUB_HEAD_OID", head.as_str()),
        ("PR_GATE_STUB_CHECKS_FILE", checks.as_str()),
    ];
    let r = fx.stop("prior-sid", &base_env);
    assert_eq!(r.code, 2, "{}", r.stderr);
    // bash 版の printf の都合で 2 件目以降には "  - " が付かない(挙動を保存)。
    assert!(
        r.stderr.contains("  - scripts/a\nscripts/b\n"),
        "{}",
        r.stderr
    );

    let mut env = base_env.to_vec();
    let body =
        "Closes #1\nNo-Visual: x\n既存手段: scripts/a — 採用: sh\n既存手段: scripts/b — 採用: sh";
    env.push(("PR_GATE_STUB_PR_BODY", body));
    let r = fx.stop("prior-ok-sid", &env);
    assert_eq!(r.code, 0, "{}", r.stderr);
}
