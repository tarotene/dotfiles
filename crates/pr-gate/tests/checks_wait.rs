//! `pr-checks-wait`(赤 1 件で即 NG、required 全緑で即 OK の待ち)の統合テスト。
//! gh はスタブ(tests/common)。`gh pr checks --watch` を呼ぶとスタブが exit 97 で失敗する。

mod common;

use common::*;

fn with_rules<'a>(fx: &Fx, rules: &str, extra: &[(&'a str, &'a str)]) -> Vec<(String, String)> {
    let mut v = vec![(
        "PR_GATE_STUB_RULES_FILE".to_string(),
        fx.write("rules.json", rules),
    )];
    v.extend(
        extra
            .iter()
            .map(|(k, val)| (k.to_string(), val.to_string())),
    );
    v
}

fn run(fx: &Fx, args: &[&str], envs: &[(String, String)]) -> Run {
    let e: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    fx.run_wait(args, &e)
}

fn checks_file(fx: &Fx, body: &str) -> (String, String) {
    (
        "PR_GATE_STUB_CHECKS_FILE".to_string(),
        fx.write("checks.json", body),
    )
}

#[test]
fn ok_as_soon_as_required_are_green_even_if_another_is_pending() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(checks_file(&fx, CHECKS_REQ_PASS_OTHER_PENDING));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.stdout.contains("OK: PR #37"), "{}", r.stdout);
    assert!(r.stdout.contains("required でないチェックは待っていません"));
    assert!(r.stdout.contains("altair"));
}

#[test]
fn ng_as_soon_as_any_check_is_red_even_if_required_are_pending() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(checks_file(&fx, CHECKS_OTHER_FAIL_REQ_PENDING));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(r.stdout.contains("NG: PR #37"));
    assert!(r.stdout.contains("失敗: lint"));
    assert!(r.stdout.contains("gh run view 4 --log-failed --job 41"));
    assert!(r.stdout.contains("まだ実行中")); // required は待たずに終える
    assert!(r.stdout.contains("job-a"));
}

#[test]
fn waits_until_required_turn_green() {
    // 1 回目は required が pending、2 回目で全緑。取り直しながら待って OK になる。
    let fx = Fx::new();
    let seq = fx.dir().join("seq");
    let seq = seq.display().to_string();
    std::fs::write(format!("{seq}.0"), CHECKS_PARTIAL_PENDING).unwrap();
    std::fs::write(format!("{seq}.1"), CHECKS_REQ_PASS_OTHER_PENDING).unwrap();
    let log = fx.write("gh.log", "");
    let envs = with_rules(
        &fx,
        RULES_2,
        &[
            ("PR_GATE_STUB_CHECKS_SEQ", seq.as_str()),
            ("PR_GATE_STUB_LOG", log.as_str()),
        ],
    );
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.matches("pr checks").count() >= 2,
        "取り直していない: {calls}"
    );
    assert!(!calls.contains("--watch"), "--watch は呼ばない: {calls}");
}

#[test]
fn aggregate_job_that_appears_late_is_waited_for() {
    // 集約ジョブ(CI passed 相当の job-b)は、他のジョブが pending の間は現れない。
    // 出現待ちの上限(テストでは 0 秒)を過ぎても、pending がある間は待ち続ける。
    let fx = Fx::new();
    let seq = fx.dir().join("seq").display().to_string();
    let pend =
        r#"[{"name":"job-a","bucket":"pending","link":"https://x/runs/1/job/11","workflow":"CI"}]"#;
    std::fs::write(format!("{seq}.0"), pend).unwrap();
    std::fs::write(format!("{seq}.1"), pend).unwrap();
    std::fs::write(format!("{seq}.2"), CHECKS_2PASS).unwrap();
    let envs = with_rules(&fx, RULES_2, &[("PR_GATE_STUB_CHECKS_SEQ", seq.as_str())]);
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
}

#[test]
fn partial_set_that_is_green_is_not_ok() {
    // cli/cli#9973: 出現した部分集合(job-a)が緑でも、job-b が未出現なら OK にしない。
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(checks_file(&fx, CHECKS_1OF2));
    let r = run(&fx, &["37", "--timeout", "0"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(r.stdout.contains("UNKNOWN"));
    assert!(r.stdout.contains("job-b"));
}

#[test]
fn progress_lines_go_to_stderr_and_stdout_keeps_only_the_result() {
    // 1 回目は required が pending なので、取り直しへ進むときに途中経過を 1 行出す。2 回目で全緑。
    let fx = Fx::new();
    let seq = fx.dir().join("seq");
    let seq = seq.display().to_string();
    std::fs::write(format!("{seq}.0"), CHECKS_PARTIAL_PENDING).unwrap();
    std::fs::write(format!("{seq}.1"), CHECKS_REQ_PASS_OTHER_PENDING).unwrap();
    let envs = with_rules(
        &fx,
        RULES_2,
        &[
            ("PR_GATE_STUB_CHECKS_SEQ", seq.as_str()),
            ("PR_GATE_PROGRESS_INTERVAL", "0"),
        ],
    );
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.stderr.contains("progress: PR #37 — 完了 ") && r.stderr.contains(" 件、経過 "),
        "{}",
        r.all()
    );
    assert!(r.stderr.contains("上限まで "), "{}", r.all());
    assert!(!r.stdout.contains("progress:"), "{}", r.all());
    assert!(r.stdout.starts_with("OK: PR #37"), "{}", r.all());
}

#[test]
fn no_progress_line_before_the_interval_has_passed() {
    // 既定の間隔(60 秒)より前に終わる待ちでは、途中経過を出さない。
    let fx = Fx::new();
    let seq = fx.dir().join("seq");
    let seq = seq.display().to_string();
    std::fs::write(format!("{seq}.0"), CHECKS_PARTIAL_PENDING).unwrap();
    std::fs::write(format!("{seq}.1"), CHECKS_REQ_PASS_OTHER_PENDING).unwrap();
    let envs = with_rules(&fx, RULES_2, &[("PR_GATE_STUB_CHECKS_SEQ", seq.as_str())]);
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(!r.stderr.contains("progress:"), "{}", r.all());
}

#[test]
fn pending_at_timeout_is_exit_8_and_names_required_only() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(checks_file(&fx, CHECKS_PARTIAL_PENDING));
    let r = run(&fx, &["37", "--timeout", "0"], &envs);
    assert_eq!(r.code, 8, "{}", r.all());
    assert!(r.stdout.contains("PENDING: PR #37"));
    assert!(r.stdout.contains("job-b"));
}

#[test]
fn gh_exit_8_with_json_is_still_read() {
    // pending があると gh は exit 8 を返しうる。標準出力が配列なら終了コードに関わらず読む。
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[("PR_GATE_STUB_CHECKS_RC", "8")]);
    envs.push(checks_file(&fx, CHECKS_REQ_PASS_OTHER_PENDING));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
}

#[test]
fn conflicting_pr_explains_why_no_checks_arrive() {
    // 衝突している PR には CI が起動しない。待っても来ないので、原因を注記する。
    let fx = Fx::new();
    let conflicting = ("PR_GATE_STUB_MERGEABLE", "CONFLICTING");
    let mut envs = with_rules(&fx, RULES_2, &[conflicting]);
    envs.push(checks_file(&fx, "[]"));
    let r = run(&fx, &["37", "--timeout", "0"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(r.stdout.contains("mergeable: CONFLICTING"), "{}", r.stdout);
    assert!(r.stdout.contains("job-a"), "{}", r.stdout); // 未出現の required も出る
                                                         // 衝突していなければ注記しない。
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(checks_file(&fx, "[]"));
    let r = run(&fx, &["37", "--timeout", "0"], &envs);
    assert_eq!(r.code, 2);
    assert!(!r.stdout.contains("CONFLICTING"));
}

#[test]
fn rules_api_failure_is_unknown_not_green() {
    // #135: required の取得失敗を「required 無し」と読んで緑にしない。
    let fx = Fx::new();
    let mut envs = vec![("PR_GATE_STUB_RULES_FAIL".to_string(), "1".to_string())];
    envs.push(checks_file(&fx, CHECKS_2PASS));
    let r = run(&fx, &["37"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(r.stdout.contains("取得に失敗"));
}

#[test]
fn stacked_pr_uses_the_default_branch_required() {
    let fx = Fx::new();
    fx.set_origin_head("main", None);
    let default_rules = fx.write("default-rules.json", RULES_2);
    let mut envs = with_rules(
        &fx,
        "[]",
        &[
            ("PR_GATE_STUB_BASE", "feature-x"),
            ("PR_GATE_STUB_RULES_DEFAULT_FILE", default_rules.as_str()),
        ],
    );
    envs.push(checks_file(&fx, CHECKS_REQ_PASS_OTHER_PENDING));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.stdout.contains("既定ブランチ main の required"));
}

#[test]
fn no_rules_anywhere_falls_back_to_quiesce_and_still_fails_fast() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, "[]", &[]);
    envs.push(checks_file(&fx, CHECKS_QUIESCE_FAIL));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 1, "{}", r.all());
}

#[test]
fn zero_required_checks_is_unknown_not_green() {
    // #1343: required が 0 件のとき、quiesce の Pass を成功(exit 0)と読ませない。
    // 待つ側は「required の全緑」と読み違える。判定不能(exit 2)にして、状態を読ませる。
    let fx = Fx::new();
    let mut envs = with_rules(&fx, "[]", &[]);
    envs.push(checks_file(&fx, CHECKS_QUIESCE_PASS));
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(
        r.stdout.contains("required のチェックが 0 件"),
        "{}",
        r.stdout
    );
    assert!(!r.stdout.starts_with("OK:"), "{}", r.stdout);
}

#[test]
fn no_checks_at_all_is_unknown() {
    let fx = Fx::new();
    let envs = with_rules(&fx, "[]", &[]);
    let r = run(&fx, &["37", "--timeout", "0"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
    assert!(r.stdout.contains("1 件も報告されていません"));
}

#[test]
fn pr_defaults_to_the_current_branch() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[("PR_GATE_STUB_PR_NUM", "55")]);
    envs.push(checks_file(&fx, CHECKS_2PASS));
    let r = run(&fx, &["--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(r.stdout.contains("PR #55"));
}

#[test]
fn usage_errors_exit_2_and_help_exits_0() {
    let fx = Fx::new();
    let r = run(&fx, &["--watch"], &[]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("usage:"));
    let r = run(&fx, &["--help"], &[]);
    assert_eq!(r.code, 0);
    assert!(r.stdout.contains("usage:"));
}

fn per_pr_checks(fx: &Fx, pr: &str, body: &str) -> (String, String) {
    (
        format!("PR_GATE_STUB_CHECKS_FILE_{pr}"),
        fx.write(&format!("checks-{pr}.json"), body),
    )
}

#[test]
fn several_prs_are_ok_only_when_every_one_is_ok() {
    // #1661: stack の全段を渡す。最上段だけの緑を「全緑」と読まない。
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(per_pr_checks(&fx, "41", CHECKS_2PASS));
    envs.push(per_pr_checks(&fx, "42", CHECKS_2PASS));
    let r = run(&fx, &["41", "42", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    assert!(
        r.stdout.starts_with("OK: 2 本の PR がすべて通りました"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("#41: OK: PR #41") && r.stdout.contains("#42: OK: PR #42"));
}

#[test]
fn a_red_lower_stage_is_ng_even_when_the_top_stage_is_green_and_the_rest_are_cut_short() {
    // 最上段(#43)が緑でも、下の段(#41)が赤なら NG。待っていた段(#42)は、待たずに中断として並べる。
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(per_pr_checks(&fx, "41", CHECKS_PARTIAL_FAIL));
    envs.push(per_pr_checks(&fx, "42", CHECKS_PARTIAL_PENDING));
    envs.push(per_pr_checks(&fx, "43", CHECKS_2PASS));
    let r = run(&fx, &["41", "42", "43", "--timeout", "30"], &envs);
    assert_eq!(r.code, 1, "{}", r.all());
    assert!(
        r.stdout.starts_with("NG: 3 本の PR のうち赤があります"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("#41: NG: PR #41"), "{}", r.stdout);
    // 緑の段(#43)は、赤の旗が先に立てば「中断」になり、先に判定できれば OK のまま(どちらも仕様どおり)。
    assert!(
        r.stdout.contains("#43: OK: PR #43") || r.stdout.contains("#43: 中断(別の PR が赤)"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains("--- #41 ---") && r.stdout.contains("失敗: job-b"),
        "{}",
        r.stdout
    );
    // 打ち切られた PR は、時間切れの文言にしない。
    assert!(r.stdout.contains("#42: 中断(別の PR が赤)"), "{}", r.stdout);
}

#[test]
fn several_prs_with_one_still_pending_at_the_timeout_exit_8() {
    let fx = Fx::new();
    let mut envs = with_rules(&fx, RULES_2, &[]);
    envs.push(per_pr_checks(&fx, "41", CHECKS_2PASS));
    envs.push(per_pr_checks(&fx, "42", CHECKS_PARTIAL_PENDING));
    let r = run(&fx, &["41", "42", "--timeout", "0"], &envs);
    assert_eq!(r.code, 8, "{}", r.all());
    assert!(
        r.stdout.starts_with("PENDING: 2 本の PR のうち"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("--- #42 ---"), "{}", r.stdout);
    assert!(
        !r.stdout.contains("--- #41 ---"),
        "OK の PR の詳細は並べない: {}",
        r.stdout
    );
}

const OTHER_ONLY: &str = r#"[{"name":"pr-title","bucket":"pass","link":"https://x/runs/9/job/91","workflow":"PR Title"}]"#;

#[test]
fn right_after_the_pr_is_created_a_running_workflow_keeps_the_wait_going_instead_of_unknown() {
    // F78: 別の workflow(pr-title)の報告だけが先に出て終わり(pending 0)、required を持つ workflow は起動待ち。
    // 走っている run がある間は、出現待ちの上限(テストでは 0 秒)を過ぎても確定せず、required が現れるのを待つ。
    let fx = Fx::new();
    let seq = fx.dir().join("seq").display().to_string();
    std::fs::write(format!("{seq}.0"), OTHER_ONLY).unwrap();
    std::fs::write(format!("{seq}.1"), OTHER_ONLY).unwrap();
    std::fs::write(format!("{seq}.2"), CHECKS_2PASS).unwrap();
    let envs = with_rules(
        &fx,
        RULES_2,
        &[
            ("PR_GATE_STUB_CHECKS_SEQ", seq.as_str()),
            ("PR_GATE_STUB_INFLIGHT", "1"),
        ],
    );
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 0, "{}", r.all());
    // 走っている run がなければ、これまでどおり、起動していないと確定する(判定不能)。
    let envs = with_rules(
        &fx,
        RULES_2,
        &[
            (
                "PR_GATE_STUB_CHECKS_FILE",
                fx.write("other.json", OTHER_ONLY).as_str(),
            ),
            ("PR_GATE_STUB_INFLIGHT", "0"),
        ],
    );
    let r = run(&fx, &["37", "--timeout", "30"], &envs);
    assert_eq!(r.code, 2, "{}", r.all());
}
