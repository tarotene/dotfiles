//! bash 版 `--selftest` のうち、バイナリを通しで動かす検査(bash#1〜#48、
//! bash#163〜#178)。`bash#N` は bash 版 selftest の N 番目の FAIL 検査に
//! 1 対 1 で対応する(番号は selftest() 内の出現順)。

mod common;

use common::{write_exec, Fx, Out};
use github_audit::{findings_from_json, Domain, Finding, RepoFindings, ReviewLayer, Verdict};
use std::fs;

fn parse(out: &Out) -> Vec<RepoFindings> {
    findings_from_json(out.stdout.trim_end()).unwrap_or_else(|| {
        panic!(
            "--json の出力が読めない: stdout={} stderr={}",
            out.stdout, out.stderr
        )
    })
}

fn get<'a>(fs: &'a [RepoFindings], repo: &str, d: Domain) -> &'a Finding {
    fs.iter()
        .find(|r| r.repo == repo)
        .unwrap_or_else(|| panic!("リポジトリ {repo} がない"))
        .domain(d)
        .unwrap_or_else(|| panic!("{repo} に {} がない", d.as_str()))
}

#[test]
fn main_fixture_pipeline() {
    let fx = Fx::new();
    let out = fx.rust(&["--json"], &[]);
    let fs = parse(&out);
    let f = |repo: &str, d: Domain| get(&fs, repo, d).clone();

    // naming
    assert_eq!(f("all-ok", Domain::Naming).verdict, Verdict::Ok, "bash#1");
    assert!(
        f("all-drifted", Domain::Naming).has("class-undeclared"),
        "bash#2"
    );
    assert!(
        f("pj-ambiguous", Domain::Naming).has("class-ambiguous"),
        "bash#3"
    );
    assert!(
        f("not-pj-prefixed", Domain::Naming).has("pattern-mismatch:naming-pj"),
        "bash#4"
    );
    assert_eq!(
        f(".github", Domain::Naming).verdict,
        Verdict::Exempt,
        "bash#5"
    );

    // plan-free-private 宣言(docs/agents/free-plan-declaration.md): 非公開かつ無料
    // プランでは自動マージも rulesets もないが、宣言があれば drift にしない。
    // 宣言が実態と食い違えば(自動マージが有効)stale を出す。
    assert_eq!(
        f("plan-free", Domain::Settings).verdict,
        Verdict::Ok,
        "plan-free: settings"
    );
    assert_eq!(
        f("plan-free", Domain::Rulesets).verdict,
        Verdict::NotApplicable,
        "plan-free: rulesets"
    );
    assert!(
        f("plan-free-stale", Domain::Settings).has("plan-free-private-stale"),
        "plan-free-stale: settings"
    );

    // settings
    assert_eq!(f("all-ok", Domain::Settings).verdict, Verdict::Ok, "bash#6");
    let s = f("all-drifted", Domain::Settings);
    assert!(s.has("merge-not-squash-only"), "bash#7");
    assert!(s.has("default-branch-not-main"), "bash#8");
    // all-drifted の REST fixture は has_pages しか持たない — フィールド欠落は
    // drift 側(ADR-568 D2/D5b)。
    assert!(s.has("auto-merge-disabled"), "bash#9");
    assert!(s.has("dependabot-security-updates-enabled"), "bash#10");

    // docs(GraphQL の cargoToml → docs_stacks_for、REST の has_pages は PRIVATE のみ)
    let d = f("all-ok", Domain::Docs);
    assert!(
        d.verdict == Verdict::Drifted
            && d.has("docs-absent:rust")
            && !d.has("private-pages-enabled"),
        "bash#11: {d:?}"
    );
    let d = f("all-drifted", Domain::Docs);
    assert!(
        d.has("docs-absent:rust") && d.has("private-pages-enabled"),
        "bash#12: {d:?}"
    );

    // renovate
    assert_eq!(
        f("all-ok", Domain::Renovate).verdict,
        Verdict::Ok,
        "bash#13"
    );
    assert_eq!(
        f("not-pj-prefixed", Domain::Renovate).verdict,
        Verdict::Drifted,
        "bash#14"
    );
    assert_eq!(
        f("no-renovate-target", Domain::Renovate).verdict,
        Verdict::NotApplicable,
        "bash#15"
    );

    // charters
    let c = f("all-ok", Domain::Charters);
    assert_eq!(c.verdict, Verdict::Ok, "bash#16: {c:?}");
    let c = f("all-drifted", Domain::Charters);
    assert!(c.has("readme-missing"), "bash#17");
    assert!(c.has("contributing-missing"), "bash#18");
    assert!(c.has("root-doc-not-allowlisted:CONTEXT.md"), "bash#19");
    assert!(c.has("claude-md-not-routed"), "bash#20");
    assert!(c.has("skills-not-routed:bar"), "bash#21");
    // ADR-0017: 廃止された "## Issue litmus" は許可外の見出しとして拾う。
    let c = f("pj-ambiguous", Domain::Charters);
    assert!(c.has("contributing-stray-heading:Issue litmus"), "bash#22");
    assert!(
        c.has("contributing-schema-incomplete-or-out-of-order"),
        "bash#23"
    );

    // nav-doc(ADR-0033)。all-ok は使われている path-inventory 除外を持つ —
    // ok のままなら、除外が効くことと unused と誤判定しないことの両方が言える。
    let c = f("all-ok", Domain::Charters);
    assert_eq!(c.verdict, Verdict::Ok, "bash#24: {c:?}");
    let c = f("all-drifted", Domain::Charters);
    assert!(
        c.has("nav-doc-path-inventory:CLAUDE.md:Structure:4"),
        "bash#25: {:?}",
        c.missing
    );
    let c = f("no-renovate-target", Domain::Charters);
    assert!(
        c.has("nav-doc-tree-fence:README.md"),
        "bash#26: {:?}",
        c.missing
    );
    assert!(
        c.has("nav-doc-exempt-unused:README.md:tree-fence"),
        "bash#27: {:?}",
        c.missing
    );
    assert!(
        !c.missing
            .iter()
            .any(|m| m.starts_with("nav-doc-path-inventory:README.md:Scope")),
        "bash#28: {:?}",
        c.missing
    );
    assert!(
        c.has("nav-doc-exempt-malformed:CLAUDE.md"),
        "bash#29: {:?}",
        c.missing
    );

    // rulesets(ADR-0021 review layer)
    assert_eq!(
        f("all-ok", Domain::Rulesets).review_layer(),
        Some(ReviewLayer::Complete),
        "bash#30"
    );
    // ADR-503: 宣言のない fixture は rulesets-declaration-missing も出る(正しい)。
    let r = f("rulesets-core-only", Domain::Rulesets);
    assert!(
        r.verdict == Verdict::Drifted
            && r.review_layer() == Some(ReviewLayer::Absent)
            && r.missing == ["rulesets-declaration-missing"],
        "bash#31: {r:?}"
    );
    let r = f("rulesets-partial-review", Domain::Rulesets);
    assert!(
        r.verdict == Verdict::Drifted && r.review_layer() == Some(ReviewLayer::PartialDrift),
        "bash#32"
    );
    assert!(
        r.has("review_layer.required_review_thread_resolution"),
        "bash#33"
    );
    assert!(!r.has("review_layer.copilot_code_review"), "bash#34");

    // 2 つの active ruleset にまたがる集約(OR と積集合)。
    let r = f("rulesets-review-split", Domain::Rulesets);
    assert!(
        r.verdict == Verdict::Drifted
            && r.review_layer() == Some(ReviewLayer::Complete)
            && r.missing == ["rulesets-declaration-missing"],
        "bash#35: {r:?}"
    );
    let r = f("rulesets-squash-conflict", Domain::Rulesets);
    assert!(
        r.verdict == Verdict::Drifted && r.has("pull_request.allowed_merge_methods"),
        "bash#36: {r:?}"
    );
    // #349: 別々の 2 ruleset が pull_request を持ち review layer はない → 重複。
    assert_eq!(
        r.missing
            .iter()
            .filter(|m| m.starts_with("duplicate-ruleset:pull_request:"))
            .count(),
        1,
        "bash#37: {:?}",
        r.missing
    );
    let split = f("rulesets-review-split", Domain::Rulesets);
    assert!(
        !split
            .missing
            .iter()
            .any(|m| m.starts_with("duplicate-ruleset:")),
        "bash#38: {:?}",
        split.missing
    );
    assert_eq!(r.review_layer(), Some(ReviewLayer::Absent), "bash#39");

    // exempt の短絡
    let ex = fs.iter().find(|r| r.repo == "exempted").unwrap();
    assert!(
        ex.domains.iter().all(|(_, f)| f.verdict == Verdict::Exempt),
        "bash#40"
    );

    // overrides を空にすると exempted も自前の drift で判定される(短絡して
    // いるだけで、たまたま同じ結果だったわけではないことの回帰)。
    fx.write("config/overrides.tsv", "");
    let fs2 = parse(&fx.rust(&["--json"], &[]));
    let c = get(&fs2, "exempted", Domain::Charters);
    assert!(
        c.verdict == Verdict::Drifted && c.has("readme-missing"),
        "bash#41"
    );
    let n = get(&fs2, "exempted", Domain::Naming);
    assert!(
        n.verdict == Verdict::Drifted && n.has("class-undeclared"),
        "bash#42"
    );
    fx.write("config/overrides.tsv", "exempted\t*\texempt\n");

    // ledger + human report
    let ledger = fx.p("state/ledger.json");
    assert!(ledger.is_file(), "bash#43");
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&ledger).unwrap()).unwrap();
    assert_eq!(
        v["repos"].as_array().map(Vec::len),
        Some(13),
        "bash#44(plan-free の 2 件を追加して 11 → 13)"
    );

    let rep = fx.rust(&[], &[]);
    assert_ne!(rep.code, 0, "bash#45");
    assert!(rep.stdout.contains("repo=all-ok"), "bash#46");

    // 要求したドメインだけを判定する
    let only = parse(&fx.rust(&["--json", "rulesets"], &[]));
    assert_eq!(
        get(&only, "all-ok", Domain::Rulesets).verdict,
        Verdict::Ok,
        "bash#47: {:?}",
        get(&only, "all-ok", Domain::Rulesets)
    );
    let keys: Vec<Domain> = only
        .iter()
        .find(|r| r.repo == "all-ok")
        .unwrap()
        .domains
        .iter()
        .map(|(d, _)| *d)
        .collect();
    assert_eq!(keys, vec![Domain::Rulesets], "bash#48");
}

/// app-snapshot.json(ADR-590、ADR-436 Amendment 2026-09-30)を audit() が
/// 実際に読み、releaser の verdict に反映すること。
#[test]
fn snapshot_pipeline() {
    let fx = Fx::new();
    fx.overlay("snapshot");
    let snap = fx.p("state/app-snapshot.json");
    let out = fx.rust(
        &["--json", "releaser"],
        &[("GITHUB_AUDIT_APP_SNAPSHOT_FILE", snap.to_str().unwrap())],
    );
    let fs = parse(&out);
    let r = get(&fs, "snap-installed", Domain::Releaser);
    assert_eq!(r.verdict, Verdict::Ok, "bash#163: {r:?}");
    let r = get(&fs, "snap-not-installed", Domain::Releaser);
    assert!(
        r.verdict == Verdict::Drifted && r.has("releaser-app-not-installed"),
        "bash#164: {r:?}"
    );
}

/// REST 経由の secret 名取得を含む releaser の配線(#613 の改名 workflow も)。
#[test]
fn releaser_pipeline() {
    let fx = Fx::new();
    fx.overlay("snapshot");
    // bash 版は次の段の前に snapshot を消す(以後は snapshot 無しの
    // secret-only フォールバックが前提)。
    fs::remove_file(fx.p("state/app-snapshot.json")).unwrap();
    fx.overlay("releaser");
    let fs = parse(&fx.rust(&["--json"], &[]));
    let r = get(&fs, "releaser-ok", Domain::Releaser);
    assert_eq!(r.verdict, Verdict::Ok, "bash#165: {r:?}");
    let r = get(&fs, "releaser-legacy", Domain::Releaser);
    assert!(
        r.verdict == Verdict::Drifted && r.has("releaser-secret-name-legacy"),
        "bash#166: {r:?}"
    );
    let r = get(&fs, "releaser-missing", Domain::Releaser);
    assert!(
        r.verdict == Verdict::Drifted && r.has("releaser-app-secrets-missing"),
        "bash#167: {r:?}"
    );
    let r = get(&fs, "releaser-renamed", Domain::Releaser);
    assert!(
        r.verdict == Verdict::Drifted
            && r.has("releaser-workflow-refs-nonstandard")
            && r.has("releaser-app-secrets-missing"),
        "bash#168: {r:?}"
    );
    let r = get(&fs, "releaser-na", Domain::Releaser);
    assert_eq!(r.verdict, Verdict::NotApplicable, "bash#169: {r:?}");
}

/// #278: archived は naming・charters 以外 not-applicable、naming は lifecycle 候補を出す。
#[test]
fn archived_pipeline() {
    let fx = Fx::new();
    fx.overlay("archived");
    let fs = parse(&fx.rust(&["--json"], &[]));
    assert_eq!(
        get(&fs, "archived-repo", Domain::Rulesets).verdict,
        Verdict::NotApplicable,
        "bash#170"
    );
    // ADR-833 の Amendment: charters は README 側だけ判定する(CONTRIBUTING は要求しない)。
    let c = get(&fs, "archived-repo", Domain::Charters);
    assert!(
        c.verdict == Verdict::Drifted && c.has("readme-missing") && !c.has("contributing-missing"),
        "bash#171: {c:?}"
    );
    assert_eq!(
        get(&fs, "archived-repo", Domain::Lifecycle).verdict,
        Verdict::NotApplicable,
        "bash#172"
    );
    let n = get(&fs, "archived-repo", Domain::Naming);
    let study = matches!(&n.detail, github_audit::Detail::Naming { lifecycle_candidates, .. }
        if lifecycle_candidates.iter().any(|c| c.starts_with("lifecycle-study-candidate:")));
    assert!(n.verdict == Verdict::Ok && study, "bash#173: {n:?}");
}

/// `--all-owners`: 持ち主の表の、機体と同じ側の持ち主を順に判定し、`ADMIN` のリポジトリだけを
/// 数える。台帳の鍵は所有者 + リポジトリで、overrides は `owner/repo` と `repo`(全所有者)の両方を受ける。
/// スタブの `gh` はどの所有者にも同じ一覧を返すので、同じ名前のリポジトリが所有者ごとに現れる。
#[test]
fn all_owners_pipeline() {
    let fx = Fx::new();
    fx.overlay("owners");
    fx.write(
        "xdg/dotfiles/github-owners.toml",
        "[owners]\nAlice = \"personal\"\nAcme-Org = \"personal\"\nWork = \"company\"\n",
    );
    // `acme-org/shared` だけを naming から免除する。`mine` は全所有者の分を免除する。
    fx.write(
        "config/overrides.tsv",
        "acme-org/shared\tnaming\texempt\nmine\tnaming\texempt\n",
    );
    let xdg = fx.p("xdg");
    let xdg = xdg.to_string_lossy().into_owned();
    // 機体の契約の側は、環境の `DOTFILES_IDENTITY` が決める。検証が通らなければ個人として扱う。
    let env = [
        ("GITHUB_AUDIT_OWNER", ""),
        ("XDG_CONFIG_HOME", xdg.as_str()),
        ("DOTFILES_IDENTITY", "unset"),
    ];
    let out = fx.rust(&["--json", "--all-owners", "naming"], &env);
    let fs = parse(&out);

    let owners: std::collections::BTreeSet<&str> = fs.iter().map(|r| r.owner.as_str()).collect();
    assert_eq!(
        owners.into_iter().collect::<Vec<_>>(),
        vec!["acme-org", "alice"],
        "個人側の持ち主だけ。会社側(work)は入らない: {out:?}",
        out = out.stderr
    );
    let find = |owner: &str, repo: &str| {
        fs.iter()
            .find(|r| r.owner == owner && r.repo == repo)
            .unwrap_or_else(|| panic!("{owner}/{repo} がない"))
            .domain(Domain::Naming)
            .unwrap()
    };
    // ADMIN でない `someone-elses` は、どの所有者でも数えない。
    assert!(!fs.iter().any(|r| r.repo == "someone-elses"));
    // 名前の同じ `shared` が 2 つの所有者に現れ、免除は `acme-org` のほうだけ。
    assert_eq!(find("acme-org", "shared").verdict, Verdict::Exempt);
    assert_eq!(find("alice", "shared").verdict, Verdict::Drifted);
    // 所有者なしの鍵は、全所有者のその名前に効く。
    assert_eq!(find("acme-org", "mine").verdict, Verdict::Exempt);
    assert_eq!(find("alice", "mine").verdict, Verdict::Exempt);

    // 所有者を 1 つに決める環境変数とは両立しない。
    let out = fx.rust(
        &["--json", "--all-owners", "naming"],
        &[("XDG_CONFIG_HOME", xdg.as_str())],
    );
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("GITHUB_AUDIT_OWNER"), "{}", out.stderr);

    // 持ち主の表がない機体は、使えない。
    let none = fx.p("no-table");
    let none = none.to_string_lossy().into_owned();
    let out = fx.rust(
        &["--json", "--all-owners", "naming"],
        &[
            ("GITHUB_AUDIT_OWNER", ""),
            ("XDG_CONFIG_HOME", none.as_str()),
        ],
    );
    assert_eq!(out.code, 2, "{}", out.stderr);
}

/// bash 版の gh-viewer-stub。ログの書き先は埋め込む(ライブラリ直呼びで
/// 環境変数を渡せないため)。
fn viewer_stub(log: &str) -> String {
    format!(
        r#"#!/usr/bin/env bash
if [[ "$1" == "repo" && "$2" == "list" ]]; then
  printf '%s\n' "$*" >>"{log}"
  printf '[{{"name":"admin-repo","viewerPermission":"ADMIN"}},{{"name":"write-repo","viewerPermission":"WRITE"}}]\n'
else
  exit 1
fi
"#
    )
}

/// #533: GITHUB_AUDIT_VIEWER_PERMISSION / GITHUB_AUDIT_REPO_LIMIT を
/// list_repos_meta 単体で検査する(bash 版も関数だけを source して叩く)。
#[test]
fn list_repos_meta_knobs() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-viewer-stub");
    let log = fx.p("gh-viewer.log");
    write_exec(&stub, &viewer_stub(log.to_str().unwrap()));
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");

    let got = gh.list_repos_meta("500", Some("ADMIN")).unwrap();
    let want = vec![github_audit::RepoMeta {
        name: "admin-repo".into(),
        viewer_permission: Some("ADMIN".into()),
        ..Default::default()
    }];
    assert_eq!(got, want, "bash#174");
    assert!(
        fs::read_to_string(&log).unwrap().contains("--limit 500"),
        "bash#175"
    );

    fs::write(&log, "").unwrap();
    // REPO_LIMIT は Config::from_env が読む値 — バイナリ経由で環境変数から通す。
    fx.rust(
        &["--json", "naming"],
        &[
            ("GITHUB_AUDIT_GH_BIN", stub.to_str().unwrap()),
            ("GITHUB_AUDIT_REPO_LIMIT", "37"),
        ],
    );
    assert!(
        fs::read_to_string(&log).unwrap().contains("--limit 37"),
        "bash#176"
    );
}

/// #614: gh repo list の失敗は「0 リポジトリで正常終了」ではなく abort。
#[test]
fn list_failure_aborts() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-list-fail-stub");
    write_exec(
        &stub,
        "#!/usr/bin/env bash\nprintf 'GraphQL: API rate limit already exceeded\\n' >&2\nexit 1\n",
    );
    // ライブラリ直呼び(bash 版も list_repos_meta を source して直接叩く)。
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");
    assert!(gh.list_repos_meta("500", None).is_err(), "bash#177");
    // stderr の中身はバイナリ経由で見る(gh の理由と abort の両方)。
    let out = fx.rust(
        &["--json", "naming"],
        &[("GITHUB_AUDIT_GH_BIN", stub.to_str().unwrap())],
    );
    assert!(
        out.code == 1
            && out.stderr.contains("rate limit already exceeded")
            && out.stderr.contains("aborting"),
        "bash#178: {}",
        out.stderr
    );
    assert!(!fx.p("state/ledger.json").exists());
}

/// #678 / #793 / #806: 非公開リポジトリのリポジトリオブジェクトは
/// `security_and_analysis` を含まない。Dependabot の状態は専用 endpoint
/// (`automated-security-fixes`)から引き直す。bash 版 selftest の
/// `fetch_repo_settings` の 4 ケース(private-off / private-on /
/// private-unreadable / public-on)と対にする。
#[test]
fn fetch_repo_settings_folds_automated_security_fixes() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-settings-stub");
    write_exec(
        &stub,
        r#"#!/usr/bin/env bash
case "$2" in
  repos/tarotene/private-off/automated-security-fixes) printf '{"enabled":false,"paused":false}' ;;
  repos/tarotene/private-on/automated-security-fixes) printf '{"enabled":true,"paused":false}' ;;
  repos/tarotene/private-unreadable/automated-security-fixes) exit 1 ;;
  repos/tarotene/public-on) printf '{"allow_auto_merge":true,"security_and_analysis":{"dependabot_security_updates":{"status":"enabled"}}}' ;;
  repos/tarotene/private-*) printf '{"allow_auto_merge":true}' ;;
  *) exit 1 ;;
esac
"#,
    );
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");
    let status = |repo: &str| {
        gh.fetch_repo_settings(repo)
            .dependabot_security_updates_status
    };

    assert_eq!(
        status("private-off").as_deref(),
        Some("disabled"),
        "private で enabled=false は disabled に畳む"
    );
    assert_eq!(
        status("private-on").as_deref(),
        Some("enabled"),
        "private で enabled=true は enabled に畳む"
    );
    assert_eq!(
        status("private-unreadable"),
        None,
        "endpoint も読めなければ欠落のまま(drift 側に倒す)"
    );
    assert_eq!(
        status("public-on").as_deref(),
        Some("enabled"),
        "リポジトリオブジェクトに status があれば引き直さない"
    );
    // 兄弟のキーを壊さない。
    assert_eq!(
        gh.fetch_repo_settings("private-off").allow_auto_merge,
        Some(true)
    );
}

/// #843: rulesets ドメインの「最新 PR」は、既定ブランチ宛ての open または merged の
/// PR のうち最後に更新されたもの。close しただけの古い PR や、積み重ねの 2 段目以降
/// (base が既定ブランチでない PR)を選ぶと、実際は報告されている必須 check を
/// 「報告不能」と誤報する。スタブは `gh` が `--jq` で返す形(射影後)の JSON を返す。
#[test]
fn latest_pr_head_sha_skips_closed_unmerged_and_stacked_prs() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-pulls-stub");
    write_exec(
        &stub,
        r#"#!/usr/bin/env bash
case "$2" in
  repos/tarotene/closed-newest/pulls)
    printf '[{"state":"closed","merged":false,"base":"main","default":"main","sha":"aaa"},{"state":"closed","merged":true,"base":"main","default":"main","sha":"bbb"}]' ;;
  repos/tarotene/stacked-newest/pulls)
    printf '[{"state":"open","merged":false,"base":"feat-1","default":"main","sha":"ccc"},{"state":"open","merged":false,"base":"main","default":"main","sha":"ddd"}]' ;;
  repos/tarotene/plain/pulls)
    printf '[{"state":"open","merged":false,"base":"main","default":"main","sha":"eee"}]' ;;
  repos/tarotene/none-qualify/pulls)
    printf '[{"state":"closed","merged":false,"base":"main","default":"main","sha":"fff"},{"state":"open","merged":false,"base":"x","default":"main","sha":"ggg"}]' ;;
  repos/tarotene/empty/pulls) printf '[]' ;;
  *) exit 1 ;;
esac
"#,
    );
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");
    let sha = |repo: &str| gh.latest_pr_head_sha(repo);

    assert_eq!(
        sha("closed-newest").as_deref(),
        Some("bbb"),
        "close しただけの新しい PR を飛ばし、merged の PR を採る"
    );
    assert_eq!(
        sha("stacked-newest").as_deref(),
        Some("ddd"),
        "base が既定ブランチでない積み重ねの PR を飛ばす"
    );
    assert_eq!(
        sha("plain").as_deref(),
        Some("eee"),
        "既定ブランチ宛ての open の PR はそのまま採る"
    );
    assert_eq!(
        sha("none-qualify"),
        None,
        "条件に合う PR がなければ ground truth がない(報告不能と判定しない)"
    );
    assert_eq!(sha("empty"), None, "PR がない");
    assert_eq!(sha("unfetchable"), None, "取得できない");
}

/// annotations ドメイン(ADR-568 Amendment 2026-10-23)。明示指定でだけ走り、
/// 既定の実行の出力には現れない。gh スタブは `--jq` を適用しないので、
/// fixture は jq を通した後の形(run は `{id,name}`、annotation は本文の配列)。
#[test]
fn annotations_domain_is_opt_in_and_reads_warnings() {
    let fx = Fx::new();
    fx.overlay("annotations");

    // 既定の実行には含まれない(差分テストが見る bash 版の出力を変えない)。
    let default_run = parse(&fx.rust(&["--json"], &[]));
    assert!(default_run
        .iter()
        .all(|r| r.domain(Domain::Annotations).is_none()));

    let fs = parse(&fx.rust(&["--json", "annotations"], &[]));
    let ok = get(&fs, "all-ok", Domain::Annotations);
    assert_eq!(ok.verdict, Verdict::Drifted);
    assert_eq!(
        ok.missing,
        vec![
            "cache-restore-failed@Release/Publish".to_string(),
            "cache-save-failed@Release/Publish".to_string(),
            "node20-deprecated:actions/checkout@v4@CI/Lint".to_string(),
        ]
    );
    // warning のない run(空配列)は ok。
    assert_eq!(
        get(&fs, "all-drifted", Domain::Annotations).verdict,
        Verdict::Ok
    );
    // run の fixture がない(スタブは `[]`)リポジトリも ok、CI のないリポジトリは対象外。
    assert_eq!(
        get(&fs, "not-pj-prefixed", Domain::Annotations).verdict,
        Verdict::Ok
    );
    assert_eq!(
        get(&fs, "pj-ambiguous", Domain::Annotations).verdict,
        Verdict::NotApplicable
    );
    assert_eq!(
        get(&fs, "exempted", Domain::Annotations).verdict,
        Verdict::Exempt
    );
}

/// ADR-1005 D4: workflows ドメインの main での失敗の取得は、既定ブランチの完了 run を
/// 1 回の REST で読む(job は読まない)。スタブは `gh` が `--jq` で返す形(射影後)の JSON を
/// 返し、要求のパラメータ(`branch=` と `status=completed`)を検める。
#[test]
fn default_branch_failed_workflows_reads_the_default_branch_in_one_call() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-runs-stub");
    write_exec(
        &stub,
        r#"#!/usr/bin/env bash
args=" $* "
case "$2" in
  repos/tarotene/red/actions/runs)
    [[ "$args" == *" branch=trunk "* && "$args" == *" status=completed "* ]] || exit 1
    printf '["lint-extra.yml","darwin-build.yml"]' ;;
  repos/tarotene/green/actions/runs) printf '[]' ;;
  *) exit 1 ;;
esac
"#,
    );
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");
    assert_eq!(
        gh.fetch_default_branch_failed_workflows("red", "trunk"),
        vec!["lint-extra.yml".to_string(), "darwin-build.yml".to_string()],
        "既定ブランチ(trunk)の完了 run を読み、失敗の workflow のファイル名を返す"
    );
    assert!(
        gh.fetch_default_branch_failed_workflows("red", "other")
            .is_empty(),
        "別のブランチを要求すると、スタブが拒否して空に縮退する"
    );
    assert!(gh
        .fetch_default_branch_failed_workflows("green", "trunk")
        .is_empty());
    assert!(
        gh.fetch_default_branch_failed_workflows("unreachable", "trunk")
            .is_empty(),
        "取得失敗は空(drift と読まない)"
    );
}

/// gate-health ドメイン(ADR-1005 D5)。明示指定でだけ走り、既定の実行の出力には現れない。
/// スタブは `--jq` を適用しないので、fixture は jq を通した後の形。run は 5 本のうち 1 本が
/// 既定ブランチ宛てでない(積み重ねの中間段)ので読まれない。
#[test]
fn gate_health_domain_is_opt_in_and_reads_durations_and_reruns() {
    let fx = Fx::new();
    fx.overlay("gate-health");

    let default_run = parse(&fx.rust(&["--json"], &[]));
    assert!(default_run
        .iter()
        .all(|r| r.domain(Domain::GateHealth).is_none()));

    let fs = parse(&fx.rust(&["--json", "gate-health"], &[]));
    let ok = get(&fs, "all-ok", Domain::GateHealth);
    assert_eq!(ok.verdict, Verdict::Drifted);
    assert_eq!(
        ok.missing,
        vec![
            // Rust workspace は run 31(同じ SHA)で失敗と成功の両方。
            "gate-job-flaky:Rust-workspace".to_string(),
            // Build vega は 650・700・800・900 の p75(3 番目)= 800 > 600。
            "gate-job-slow:Build-vega".to_string(),
        ]
    );
    // 積み重ねの中間段(run 32、base が既定ブランチでない)は読まれない。
    // run の fixture がないリポジトリ(スタブは `[]`)は ok、ci.yml のないリポジトリは対象外。
    assert_eq!(
        get(&fs, "all-drifted", Domain::GateHealth).verdict,
        Verdict::Ok
    );
    assert_eq!(
        get(&fs, "pj-ambiguous", Domain::GateHealth).verdict,
        Verdict::NotApplicable
    );
    assert_eq!(
        get(&fs, "exempted", Domain::GateHealth).verdict,
        Verdict::Exempt
    );
}

/// gate-health の取得は、要求のパラメータ(`event=pull_request`・`status=completed`・
/// `filter=all`)を守り、既定ブランチ宛て以外の PR の run の job を読まない。
#[test]
fn gate_job_runs_request_all_attempts_of_default_branch_pull_requests() {
    let fx = Fx::new();
    let stub = fx.p("bin/gh-gate-stub");
    write_exec(
        &stub,
        r#"#!/usr/bin/env bash
args=" $* "
case "$2" in
  repos/tarotene/red/actions/workflows/ci.yml/runs)
    [[ "$args" == *" event=pull_request "* && "$args" == *" status=completed "* ]] || exit 1
    printf '[{"id":1,"head_sha":"aaa","base":"main"},{"id":2,"head_sha":"bbb","base":"feat"},{"id":3,"head_sha":"ccc","base":"main"}]' ;;
  repos/tarotene/red/actions/runs/1/jobs)
    [[ "$args" == *" filter=all "* ]] || exit 1
    printf '[{"name":"Rust workspace","conclusion":"success","seconds":300},{"name":"CI passed","conclusion":"","seconds":null}]' ;;
  repos/tarotene/red/actions/runs/2/jobs) printf '[{"name":"WRONG","conclusion":"success","seconds":1}]' ;;
  repos/tarotene/red/actions/runs/3/jobs)
    printf '[{"name":"Rust workspace","conclusion":"failure","seconds":50}]' ;;
  *) exit 1 ;;
esac
"#,
    );
    let gh = github_audit::Gh::new(stub.to_str().unwrap(), "tarotene");
    let jobs = gh.fetch_gate_job_runs("red", "main");
    let summary: Vec<(String, String, String, Option<i64>)> = jobs
        .iter()
        .map(|j| {
            (
                j.job.clone(),
                j.head_sha.clone(),
                j.conclusion.clone(),
                j.seconds,
            )
        })
        .collect();
    let t = |a: &str, b: &str, c: &str, d: Option<i64>| {
        (a.to_string(), b.to_string(), c.to_string(), d)
    };
    assert_eq!(
        summary,
        vec![
            t("Rust workspace", "aaa", "success", Some(300)),
            t("CI passed", "aaa", "", None),
            t("Rust workspace", "ccc", "failure", Some(50)),
        ],
        "既定ブランチ宛て(base=main)の run 1・3 だけを読み、積み重ね(run 2)は読まない"
    );
    assert!(gh.fetch_gate_job_runs("unreachable", "main").is_empty());
}
