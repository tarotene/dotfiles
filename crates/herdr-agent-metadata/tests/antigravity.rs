//! `--agent antigravity`(Antigravity CLI `settings.json` の `title` コマンド)。

mod common;
use common::*;

#[allow(clippy::too_many_arguments)]
fn tokens<'a>(
    plan: &'a str,
    default: &'a str,
    accept: &'a str,
    bypass: &'a str,
    model: &'a str,
    branch: &'a str,
    oshi: &'a str,
    ctx: &'a str,
    cost: &'a str,
    effort: &'a str,
) -> Vec<(&'static str, &'a str)> {
    vec![
        ("mode_plan", plan),
        ("mode_default", default),
        ("mode_accept", accept),
        ("mode_bypass", bypass),
        ("model", model),
        ("branch", branch),
        ("oshi", oshi),
        ("ctx", ctx),
        ("cost", cost),
        ("effort", effort),
    ]
}

fn line(t: &[(&str, &str)], ttl: bool) -> String {
    expected("antigravity-title", t, ttl)
}

#[test]
fn full_payload_prints_title_and_reports_all_tokens() {
    let h = Harness::new();
    let repo = h.git_repo("worktree-suisei-ab12", "worktree/feat/agy");
    h.write_marks("suisei\t\u{2604}\u{fe0f}\n");
    let payload = format!(
        r#"{{
            "conversation_title": "Extend herdr sidebar\nto agy",
            "cwd": "/ignored-when-workspace-present",
            "workspace": {{"current_dir": "{}", "project_dir": "/fallback"}},
            "cycle_mode": "plan",
            "model": {{"id": "gemini-4-neon", "display_name": "Gemini 4 Neon (High)", "effort": "high"}},
            "context_window": {{"used_percentage": 14.6}},
            "cost": {{"total_usd": 0.4213}}
        }}"#,
        repo.display()
    );
    let r = h.run("antigravity", &[], &payload);
    assert_eq!(r.status, 0, "stderr: {}", r.stderr);
    assert_eq!(r.stderr, "");
    assert_eq!(r.stdout, "Extend herdr sidebar to agy\n");
    let b = s("feat/agy");
    let m = s("Gemini 4 Neon");
    let o = r#""\u2604\ufe0f""#;
    let ctx = s("15%");
    let cost = s("$0.42");
    let effort = s("high");
    assert_eq!(
        r.lines,
        vec![line(
            &tokens(PLAN, NULL, NULL, NULL, &m, &b, o, &ctx, &cost, &effort),
            true
        )]
    );
}

#[test]
fn cycle_modes_map_to_matching_tokens_and_clear_others() {
    for (cycle_mode_json, want) in [
        (
            r#""plan""#,
            tokens(PLAN, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
        ),
        (
            r#""accept-edits""#,
            tokens(NULL, NULL, ACCEPT, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
        ),
        (
            r#""auto""#,
            tokens(
                NULL,
                r#""\u25c6 auto""#,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
            ),
        ),
        (
            "null",
            tokens(
                NULL, DEFAULT, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
            ),
        ),
        (
            r#""custom""#,
            tokens(
                NULL,
                r#""\u25c6 custom""#,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
                NULL,
            ),
        ),
    ] {
        let h = Harness::new();
        let payload = format!(r#"{{"cycle_mode": {cycle_mode_json}}}"#);
        let r = h.run("antigravity", &[], &payload);
        assert_quiet(&r);
        assert_eq!(r.lines, vec![line(&want, true)], "mode {cycle_mode_json}");
    }
}

#[test]
fn orchestrator_parenthetical_is_kept_and_model_id_fallback_works() {
    let h = Harness::new();
    let r = h.run(
        "antigravity",
        &[],
        r#"{"model": {"id": "orch-neon", "display_name": "Orchestrator (Neon)", "effort": "medium"}}"#,
    );
    assert_quiet(&r);
    let m = s("Orchestrator (Neon)");
    let e = s("medium");
    assert_eq!(
        r.lines,
        vec![line(
            &tokens(NULL, DEFAULT, NULL, NULL, &m, NULL, NULL, NULL, NULL, &e),
            true
        )]
    );

    let h2 = Harness::new();
    let r2 = h2.run("antigravity", &[], r#"{"model": {"id": "gemini-4-argon"}}"#);
    assert_quiet(&r2);
    let m2 = s("gemini-4-argon");
    assert_eq!(
        r2.lines,
        vec![line(
            &tokens(NULL, DEFAULT, NULL, NULL, &m2, NULL, NULL, NULL, NULL, NULL),
            true
        )]
    );
}

#[test]
fn cwd_falls_back_to_top_cwd_then_project_dir_and_degrades_bad_metrics() {
    let h = Harness::new();
    let repo = h.git_repo("a", "topic");
    let payload = format!(
        r#"{{
            "workspace": {{"project_dir": "{}"}},
            "context_window": {{"used_percentage": "bad"}},
            "cost": {{"total_usd": null}}
        }}"#,
        repo.display()
    );
    let r = h.run("antigravity", &[], &payload);
    assert_quiet(&r);
    let b = s("topic");
    assert_eq!(
        r.lines,
        vec![line(
            &tokens(NULL, DEFAULT, NULL, NULL, NULL, &b, NULL, NULL, NULL, NULL),
            true
        )]
    );
}

#[test]
fn unchanged_fingerprint_is_skipped_and_changes_send_immediately() {
    let h = Harness::new();
    let p1 = r#"{"conversation_title": "T", "cycle_mode": "plan", "cost": {"total_usd": 0.10}}"#;
    let r1 = h.run("antigravity", &[], p1);
    assert_eq!(r1.stdout, "T\n");
    assert_eq!(r1.lines.len(), 1);

    // 同一内容は stdout のみ出し socket 送信はスキップ
    let r2 = h.run("antigravity", &[], p1);
    assert_eq!(r2.stdout, "T\n");
    assert!(r2.lines.is_empty());

    // 変化時は即座に送信
    let p2 = r#"{"conversation_title": "T", "cycle_mode": "auto", "cost": {"total_usd": 0.10}}"#;
    let r3 = h.run("antigravity", &[], p2);
    assert_eq!(r3.stdout, "T\n");
    assert_eq!(r3.lines.len(), 1);
}

#[test]
fn outside_herdr_still_prints_title_without_socket_send() {
    for (k, v) in [("HERDR_ENV", "0"), ("HERDR_PANE_ID", "")] {
        let h = Harness::new();
        let mut c = h.command("antigravity", &[]);
        c.env(k, v);
        let r = h.run_cmd(c, r#"{"conversation_title": "Outside Title"}"#);
        assert_eq!(r.status, 0);
        assert_eq!(r.stdout, "Outside Title\n");
        assert!(r.lines.is_empty(), "{k}={v:?}");
    }
}

#[test]
fn invalid_or_empty_payload_is_quiet_and_exits_zero() {
    for input in ["", "null", "{", "[1]", "\"x\""] {
        let h = Harness::new();
        let r = h.run("antigravity", &[], input);
        assert_quiet(&r);
        assert!(r.lines.is_empty(), "input {input:?}");
    }
}
