//! `gh` の呼び出し(外部コマンド)。引数の並びは bash 版と同じにしてある
//! (テストの gh スタブは `$*` の部分一致で応答を選ぶ)。stderr は常に捨てる。

pub use github_command::exec::{gh, gh_ok};

/// `x="$(gh …)" || x=""; [[ -n "$x" ]] || x='[]'`。
fn or_empty_array(out: Option<String>) -> String {
    out.filter(|s| !s.is_empty())
        .unwrap_or_else(|| "[]".to_string())
}

/// 現在のブランチを head とする open PR(最大 1 件)の JSON 配列。
pub fn pr_for_branch(nwo: &str, branch: &str, fields: &str) -> String {
    or_empty_array(gh_ok(&[
        "pr", "list", "-R", nwo, "--head", branch, "--state", "open", "--limit", "1", "--json",
        fields,
    ]))
}

/// G_pr の merged/closed 検査(`--state all`)。gh 失敗は `None`(fail-open)。
pub fn pr_for_branch_any_state(nwo: &str, branch: &str) -> Option<String> {
    gh_ok(&[
        "pr", "list", "-R", nwo, "--head", branch, "--state", "all", "--limit", "1", "--json",
        "state",
    ])
    .map(|s| if s.is_empty() { "[]".to_string() } else { s })
}

/// G_unpushed 用: この head ブランチで merged になった PR の `headRefOid`(新しい順に最大 10 件)。
/// squash マージでは、PR の head の commit は default branch に別の SHA で入るので、ローカルに残った
/// 元の commit は、upstream との差では「未 push」に見える。PR の head と同じ SHA なら、push 済みである。
/// gh 失敗は `None`。
pub fn merged_head_oids(nwo: &str, branch: &str) -> Option<Vec<String>> {
    let json = gh_ok(&[
        "pr",
        "list",
        "-R",
        nwo,
        "--head",
        branch,
        "--state",
        "merged",
        "--limit",
        "10",
        "--json",
        "headRefOid",
    ])?;
    let value: serde_json::Value = serde_json::from_str(&json).ok()?;
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(|pr| pr.get("headRefOid")?.as_str().map(str::to_string))
            .collect(),
    )
}

/// G_stack 用: open PR の一覧(head/base のチェーンをたどる材料)。
pub fn open_prs(nwo: &str) -> Option<String> {
    github_command::exec::open_prs(nwo, "number,headRefName,baseRefName")
}

/// judge_handoff 用: Issue の state(`OPEN` 等)。取得できなければ `None`。
pub fn issue_state(num: &str, nwo: &str) -> Option<String> {
    gh_ok(&[
        "issue", "view", num, "-R", nwo, "--json", "state", "-q", ".state",
    ])
}

/// workflow run の conclusion(`success`・`failure`・`cancelled` など)。実行中・取得不能は `None`。
pub fn run_conclusion(nwo: &str, run_id: u64) -> Option<String> {
    let c = gh_ok(&[
        "api",
        &format!("repos/{nwo}/actions/runs/{run_id}"),
        "-q",
        ".conclusion // empty",
    ])?;
    let c = c.trim();
    (!c.is_empty()).then(|| c.to_string())
}

/// gh-stack 拡張が導入済みか。`--version` がバイナリの唯一の存在確認手段
/// (サブコマンド一覧に "installed" フラグはない)。
pub fn stack_extension_available() -> bool {
    matches!(gh(&["stack", "--version"]), Some((true, _)))
}

/// `repos/<nwo>/stacks` の生 JSON。取得不能(404・機能撤収・ネットワーク障害の
/// いずれか区別しない)なら `None`。
pub fn stacks(nwo: &str) -> Option<String> {
    github_command::exec::stacks(nwo)
}

/// ruleset の `rules/branches/<base>`(base の `/` は `%2F`)。gh 自体の失敗は `None`。
pub fn branch_rules(nwo: &str, base: &str) -> Option<String> {
    let enc = base.replace('/', "%2F");
    gh_ok(&["api", &format!("repos/{nwo}/rules/branches/{enc}")])
}

/// `gh pr checks --json` の応答(失敗・空は `[]`)。
///
/// pending のチェックがあると gh は exit 8 を返す(`gh pr checks --help` の
/// "Additional exit codes")。終了コードでなく、標準出力が配列として読めるかで採る。
pub fn reported_checks(pr_num: &str, nwo: &str) -> String {
    let out = gh(&[
        "pr",
        "checks",
        pr_num,
        "-R",
        nwo,
        "--json",
        "name,bucket,link,workflow",
    ])
    .map(|(_, s)| s)
    .filter(|s| s.trim_start().starts_with('['));
    or_empty_array(out)
}

/// PR の head の commit に対する、完了していない workflow run の数(`queued`・`in_progress`・`waiting`・`pending`)。
/// required のチェックがまだ報告されない理由が「workflow がまだ走っている・並んでいる」ことを見分けるのに使う
/// (F78: PR を作った直後は、別の workflow の報告だけが先に出て終わり、required を持つ workflow は起動待ちのことがある)。
/// 取得できなければ `None`。
pub fn in_flight_runs(pr_num: &str, nwo: &str) -> Option<usize> {
    let sha = gh_ok(&[
        "pr",
        "view",
        pr_num,
        "-R",
        nwo,
        "--json",
        "headRefOid",
        "-q",
        ".headRefOid",
    ])?;
    let sha = sha.trim();
    if sha.is_empty() {
        return None;
    }
    let out = gh_ok(&[
        "api",
        &format!("repos/{nwo}/actions/runs?head_sha={sha}&per_page=100"),
        "-q",
        r#"[.workflow_runs[] | select(.status != "completed")] | length"#,
    ])?;
    out.trim().parse().ok()
}

/// PR の base ブランチ名。取得できなければ `None`。
pub fn pr_base(pr_num: &str, nwo: &str) -> Option<String> {
    gh_ok(&[
        "pr",
        "view",
        pr_num,
        "-R",
        nwo,
        "--json",
        "baseRefName",
        "-q",
        ".baseRefName",
    ])
    .filter(|s| !s.is_empty())
}

/// PR の `mergeable`(`MERGEABLE` / `CONFLICTING` / `UNKNOWN`)。取得できなければ `None`。
pub fn pr_mergeable(pr_num: &str, nwo: &str) -> Option<String> {
    gh_ok(&[
        "pr",
        "view",
        pr_num,
        "-R",
        nwo,
        "--json",
        "mergeable",
        "-q",
        ".mergeable",
    ])
    .filter(|s| !s.is_empty())
}

/// 現在のブランチの PR 番号(`pr-checks-wait` で PR を省いたとき)。
pub fn current_pr_number(nwo: &str) -> Option<String> {
    gh_ok(&["pr", "view", "-R", nwo, "--json", "number", "-q", ".number"]).filter(|s| !s.is_empty())
}

/// リポジトリの既定ブランチ名。取得できなければ `None`。
pub fn default_branch(nwo: &str) -> Option<String> {
    gh_ok(&[
        "repo",
        "view",
        nwo,
        "--json",
        "defaultBranchRef",
        "-q",
        ".defaultBranchRef.name",
    ])
    .filter(|s| !s.is_empty())
}
