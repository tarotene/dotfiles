//! 全体の組み立て(bash 版の parse_domains / audit / write_ledger /
//! render_report / any_drift)。

use crate::config::Config;
use crate::domains::{
    annotations, charters, docs, gate_health, lifecycle, naming, releaser, renovate, routines,
    rulesets, settings, titles, workflows,
};
use crate::gh::FetchError;
use crate::jq;
use crate::model::{Domain, Finding, RepoFindings, RepoGql, RepoRest, Verdict};
use crate::vocab;
use jq_json_compat::jqfmt::J;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

/// bash: `parse_domains`。空なら全ドメイン。未知の名前はその名前を `Err` で返す。
pub fn parse_domains<S: AsRef<str>>(args: &[S]) -> Result<Vec<Domain>, String> {
    let mut out = Vec::new();
    for a in args {
        let a = a.as_ref();
        out.push(Domain::parse(a).ok_or_else(|| a.to_string())?);
    }
    Ok(if out.is_empty() {
        Domain::ALL.to_vec()
    } else {
        out
    })
}

/// app-snapshot.json(ADR-590 D3)から releaser App の install 先を読む。
/// 戻り値は (snapshot に releaser App があるか, install 先の `owner/repo`)。
/// ファイルがない・読めないのは静かなフォールバック(github-app-snapshot 未実行
/// や bws 未設定)— stderr に出すと `--json 2>&1` で読む呼び出し側を壊す。
pub fn read_releaser_snapshot(path: &Path, app_name: &str) -> (bool, Vec<String>) {
    if !path.is_file() {
        return (false, Vec::new());
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return (false, Vec::new());
    };
    let Ok(snap) = serde_json::from_str::<Value>(&text) else {
        return (false, Vec::new());
    };
    let apps: Vec<&Value> = snap.get("apps").map(jq::iter_values).unwrap_or_default();
    let matching: Vec<&&Value> = apps
        .iter()
        .filter(|a| a.get("name").and_then(Value::as_str) == Some(app_name))
        .collect();
    if matching.is_empty() {
        return (false, Vec::new());
    }
    let installs = matching
        .iter()
        .flat_map(|a| {
            a.get("installations")
                .map(jq::iter_values)
                .unwrap_or_default()
        })
        .flat_map(|i| {
            i.get("repositories")
                .map(jq::iter_values)
                .unwrap_or_default()
        })
        .filter_map(|r| r.as_str().map(str::to_string))
        .collect();
    (true, installs)
}

/// Only a complete observation can establish an empty installation set.
pub fn read_claude_snapshot(path: &Path) -> Result<Vec<String>, &'static str> {
    let text = std::fs::read_to_string(path).map_err(|_| "unobserved")?;
    let snap: Value = serde_json::from_str(&text).map_err(|_| "error")?;
    let Some(obs) = snap.get("claude_installation") else {
        return Err("unobserved");
    };
    match obs.get("status").and_then(Value::as_str) {
        Some("unobserved") => Err("unobserved"),
        Some("observed") => obs
            .get("repositories")
            .and_then(Value::as_array)
            .and_then(|v| v.iter().map(|r| r.as_str().map(str::to_owned)).collect())
            .ok_or("error"),
        _ => Err("error"),
    }
}

/// Derive the GitHub bot account from the observed owned App registration.
/// A missing/invalid snapshot retains the existing hosted App during migration.
pub fn renovate_actor(path: &Path) -> String {
    let app = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|doc| {
            doc.get("apps")?
                .as_array()?
                .iter()
                .find(|a| {
                    a.get("name").and_then(Value::as_str) == Some("renovate")
                        && a.get("complete").and_then(Value::as_bool) == Some(true)
                })
                .and_then(|a| a.get("slug").and_then(Value::as_str))
                .map(str::to_owned)
        });
    match app {
        Some(slug)
            if !slug.is_empty() && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') =>
        {
            format!("{slug}[bot]")
        }
        _ => "renovate[bot]".into(),
    }
}

pub fn read_renovate_installations(path: &Path, owner: &str) -> Option<Vec<String>> {
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let app = doc
        .get("apps")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some("renovate"))?;
    if app.get("complete").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let installs = app.get("installations")?.as_array()?;
    let mut repos = Vec::new();
    for installation in installs {
        let account = installation.get("account")?.as_str()?;
        if !account.eq_ignore_ascii_case(owner) {
            continue;
        }
        for repo in installation.get("repositories")?.as_array()? {
            repos.push(repo.as_str()?.to_owned());
        }
    }
    Some(repos)
}

/// bash: `audit`。`domains` の順に判定し、`gh repo list` の順にリポジトリを
/// 並べる。fail loud な取得(リポジトリ一覧・GraphQL バッチ)が失敗したら
/// `Err`(理由は stderr に出してある)。
pub fn audit(cfg: &Config, domains: &[Domain]) -> Result<Vec<RepoFindings>, FetchError> {
    let gh = cfg.gh();
    let repos = gh.list_repos_meta(&cfg.repo_limit, cfg.viewer_permission.as_deref())?;
    // 対象がない所有者(絞り込みの結果が空など)は、GraphQL を引かずに空で返す。
    if repos.is_empty() {
        return Ok(Vec::new());
    }
    let overrides = vocab::read_overrides(&cfg.overrides_file);

    let has = |d: Domain| domains.contains(&d);
    // ADR-0020 以降 rulesets も workflowsDir(CI の有無)と宣言テキスト
    // (ADR-503)のために GraphQL が必要。titles / releaser / routines /
    // workflows / docs / lifecycle も同じバッチを読む。
    let need_graphql = domains
        .iter()
        .any(|d| !matches!(d, Domain::Naming | Domain::Settings));

    let mut gql_batch: HashMap<String, RepoGql> = HashMap::new();
    if need_graphql {
        let names: Vec<String> = repos.iter().map(|m| m.name.clone()).collect();
        let actor = renovate_actor(&cfg.app_snapshot_file);
        gql_batch = gh.fetch_graphql_batch_with_renovate_actor(&names, &actor).inspect_err(|_| {
            eprintln!(
                "github-audit: aborting — charters/renovate/rulesets judgement requires GraphQL data that failed to fetch"
            );
        })?;
    }

    // 閉語彙は実行全体で 1 回だけ読む(リポジトリごとではない)。
    let vocab = naming::NamingVocab {
        species: vocab::read_closed_set(&cfg.descriptive_species_file, None),
        registry: vocab::read_closed_set(
            &cfg.codename_registry_file,
            Some(&cfg.codename_registry_local_file),
        ),
        site_domains: vocab::read_closed_set(
            &cfg.site_domains_file,
            Some(&cfg.site_domains_local_file),
        ),
        // ADR-0026: PRIVATE 版の .local.tsv はない。
        lifecycle_species: vocab::read_closed_set(&cfg.lifecycle_species_file, None),
    };
    let routines_sources = vocab::read_closed_set(
        &cfg.routines_auditor_sources_file,
        Some(&cfg.routines_auditor_sources_local_file),
    );

    // ADR-590 D3/D4、ADR-436 Amendment 2026-09-30: 実行全体で 1 回だけ読む。
    let (snapshot_present, installs) = if has(Domain::Releaser) {
        read_releaser_snapshot(&cfg.app_snapshot_file, &cfg.releaser_app_name)
    } else {
        (false, Vec::new())
    };
    let claude_installs = read_claude_snapshot(&cfg.app_snapshot_file);
    let renovate_installs = read_renovate_installations(&cfg.app_snapshot_file, &cfg.owner);

    let mut results = Vec::new();
    for meta in &repos {
        let repo = meta.name.as_str();
        let description = jq::sh_trim(meta.description.as_deref().unwrap_or("")).to_string();
        let created_at = jq::sh_trim(meta.created_at.as_deref().unwrap_or("")).to_string();
        let pushed_at = jq::sh_trim(meta.pushed_at.as_deref().unwrap_or("")).to_string();
        let is_archived = meta.is_archived == Some(true);
        let topics = meta.topics();
        let visibility = meta.visibility_str();
        // `plan-free-private` の宣言は「非公開」を含意する。公開リポジトリに残った
        // トピックは通常判定に戻し、stale は settings ドメインが報告する
        // (docs/agents/free-plan-declaration.md)。
        let plan_free_private = visibility == "PRIVATE"
            && topics
                .iter()
                .any(|t| t == crate::model::PLAN_FREE_PRIVATE_TOPIC);
        let lang = meta.language();
        let empty = RepoGql::default();
        let gql = gql_batch.get(repo).unwrap_or(&empty);

        let mut out: Vec<(Domain, Finding)> = Vec::new();
        for &d in domains {
            let entry = if vocab::is_exempt(&cfg.owner, repo, d, &overrides) {
                Finding::exempt()
            } else if is_archived && !matches!(d, Domain::Naming | Domain::Charters) {
                // #278: archived は動かないので、CI・ruleset・Renovate・settings・docs の
                // governance drift は直しても意味がない。naming は isArchived 自体が
                // lifecycle 候補の入力(ADR-0026)なので判定する。charters は、いざという
                // とき中に入ってサルベージできるよう、トップの README と名称を整える
                // ために判定する(ADR-833 の Amendment。要求する token は
                // `judge_charters_archived` の許可リストで絞る)。lifecycle(#275)は
                // 例外にしない — archived は既に triage 済みで、休眠候補として
                // 再び数えるのは雑音でしかない。
                Finding::not_applicable()
            } else {
                match d {
                    Domain::Rulesets => {
                        let has_workflows = gql.has_workflows();
                        let jobs = if has_workflows {
                            gh.fetch_latest_pr_head_job_names(repo)
                        } else {
                            Vec::new()
                        };
                        rulesets::judge_rulesets(
                            &gh,
                            repo,
                            has_workflows,
                            gql,
                            &jobs,
                            plan_free_private,
                        )
                    }
                    Domain::Charters if is_archived => {
                        charters::judge_charters_archived(&description, &topics, gql)
                    }
                    Domain::Charters => charters::judge_charters(&description, &topics, gql),
                    Domain::Naming => naming::judge_naming(
                        repo,
                        &topics,
                        &created_at,
                        &vocab,
                        &description,
                        is_archived,
                    ),
                    Domain::Settings => {
                        settings::judge_settings(meta, &gh.fetch_repo_settings(repo))
                    }
                    Domain::Renovate => {
                        let mut finding =
                            renovate::judge_renovate(gql, &cfg.renovate_policy_preset);
                        if finding.verdict != Verdict::NotApplicable
                            && renovate_installs.as_ref().is_some_and(|repos| {
                                !repos.iter().any(|name| {
                                    name.eq_ignore_ascii_case(&format!("{}/{repo}", cfg.owner))
                                })
                            })
                        {
                            finding.missing.push("renovate-app-not-installed".into());
                            finding.verdict = Verdict::Drifted;
                        }
                        finding
                    }
                    Domain::Titles => {
                        // pr-title.yml の caller がないリポジトリは REST を払わない。
                        let jobs = if gql.has_workflow_file("pr-title.yml") {
                            gh.fetch_latest_pr_title_job_names(repo)
                        } else {
                            Vec::new()
                        };
                        titles::judge_titles(&gh, repo, gql, &jobs, plan_free_private)
                    }
                    Domain::Lifecycle => {
                        let has_workflows = gql.has_workflows();
                        let ci = if has_workflows {
                            gh.fetch_latest_run_conclusion(repo)
                        } else {
                            String::new()
                        };
                        lifecycle::judge_lifecycle(
                            &pushed_at,
                            has_workflows,
                            gql,
                            &ci,
                            cfg.lifecycle_now.as_deref(),
                        )
                    }
                    Domain::Releaser => {
                        let refs = releaser::releaser_workflow_refs(gql);
                        let has_workflow = releaser::has_releaser_workflow(gql, &refs);
                        let secrets = if has_workflow {
                            gh.fetch_repo_secrets(repo)
                        } else {
                            Vec::new()
                        };
                        let full = format!("{}/{repo}", cfg.owner);
                        let installed = snapshot_present && installs.contains(&full);
                        // #673: 実在する release 系 workflow の最新の完了 run。
                        // どれか 1 つでも failure なら failure。
                        let mut release_conclusion = String::new();
                        if has_workflow {
                            for e in gql.workflow_entries() {
                                let Some(name) = e.name.as_deref() else {
                                    continue;
                                };
                                if !releaser::RELEASE_WORKFLOW_FILES.contains(&name) {
                                    continue;
                                }
                                if gh.fetch_latest_release_run_conclusion(repo, name) == "failure" {
                                    release_conclusion = "failure".into();
                                }
                            }
                        }
                        releaser::judge_releaser(&releaser::ReleaserInput {
                            has_workflow,
                            secrets,
                            snapshot_present,
                            installed,
                            refs,
                            release_conclusion,
                        })
                    }
                    Domain::Routines => routines::judge_routines_installation(
                        &cfg.owner,
                        repo,
                        gql,
                        &routines_sources,
                        visibility == "PRIVATE",
                        &claude_installs,
                    ),
                    Domain::Workflows => {
                        // 既定ブランチのないリポジトリ(空)と CI のないリポジトリは REST を払わない。
                        let branch = meta
                            .default_branch_ref
                            .as_ref()
                            .and_then(|n| n.name.as_deref())
                            .unwrap_or("");
                        let failed = if gql.has_workflows() && !branch.is_empty() {
                            gh.fetch_default_branch_failed_workflows(repo, branch)
                        } else {
                            Vec::new()
                        };
                        workflows::judge_workflows(
                            gql,
                            &cfg.workflows_canonical_quality_file,
                            &workflows::DefaultBranch {
                                name: branch,
                                failed_workflows: &failed,
                            },
                        )
                    }
                    Domain::Docs => {
                        // Pages の状態は REST にしかなく、PRIVATE だけが問題
                        // (ADR-640 D7)なので PRIVATE だけが余分な呼び出しを払う。
                        let rest = if visibility == "PRIVATE" {
                            gh.fetch_repo_settings(repo)
                        } else {
                            RepoRest::default()
                        };
                        docs::judge_docs(repo, &visibility, gql, &rest)
                    }
                    Domain::Annotations => {
                        // 既定ブランチのないリポジトリ(空)と CI のないリポジトリは REST を払わない。
                        let branch = meta
                            .default_branch_ref
                            .as_ref()
                            .and_then(|n| n.name.as_deref())
                            .unwrap_or("");
                        let jobs = if gql.has_workflows() && !branch.is_empty() {
                            gh.fetch_warning_annotations(repo, branch)
                        } else {
                            Vec::new()
                        };
                        annotations::judge_annotations(gql, &jobs)
                    }
                    Domain::GateHealth => {
                        // ci.yml のないリポジトリと既定ブランチのないリポジトリは REST を払わない。
                        let branch = meta
                            .default_branch_ref
                            .as_ref()
                            .and_then(|n| n.name.as_deref())
                            .unwrap_or("");
                        let jobs = if gql.has_workflow_file("ci.yml") && !branch.is_empty() {
                            gh.fetch_gate_job_runs(repo, branch)
                        } else {
                            Vec::new()
                        };
                        gate_health::judge_gate_health(gql, &jobs)
                    }
                }
            };
            // 同じドメインを 2 回指定されたら jq の `. + {($d): $e}` と同じく
            // 後勝ち・位置は最初のまま。
            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == d) {
                slot.1 = entry;
            } else {
                out.push((d, entry));
            }
        }
        results.push(RepoFindings {
            owner: cfg.owner.clone(),
            repo: repo.to_string(),
            language: lang,
            visibility,
            domains: out,
        });
    }
    Ok(results)
}

/// 所有者を順に [`audit`] して連結する(`--all-owners`)。各所有者は、`cfg.owner` を差し替え、
/// `viewerPermission` の絞りがなければ `ADMIN` にして(他人のリポジトリを数えない)判定する。
/// どれかの所有者の取得が失敗したら、全体を `Err` にする(一部だけの結果を出さない)。
pub fn audit_owners(
    cfg: &Config,
    owners: &[String],
    domains: &[Domain],
) -> Result<Vec<RepoFindings>, FetchError> {
    let mut all = Vec::new();
    for owner in owners {
        let mut c = cfg.clone();
        c.owner = owner.clone();
        if c.viewer_permission.is_none() {
            c.viewer_permission = Some("ADMIN".to_string());
        }
        all.extend(audit(&c, domains)?);
    }
    Ok(all)
}

/// bash: `write_ledger`。`<state_dir>/ledger.json` に `{generated_at, repos}`
/// を書く(jq の既定整形)。一時ファイル(mktemp と同じ 0600)から rename する。
pub fn write_ledger(state_dir: &Path, findings: &[RepoFindings]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(state_dir)?;
    let generated_at = process_control::date("%Y-%m-%dT%H:%M:%S%:z");
    let doc = J::obj(vec![
        ("generated_at", J::str(generated_at)),
        (
            "repos",
            J::Arr(findings.iter().map(RepoFindings::to_j).collect()),
        ),
    ]);
    let tmp = state_dir.join(format!("ledger.json.{}", std::process::id()));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(doc.pretty().as_bytes())?;
        f.write_all(b"\n")?;
    }
    std::fs::rename(&tmp, state_dir.join("ledger.json"))
}

/// bash: `render_report`。not-applicable を除く 1 判定 1 行(`LC_ALL=C sort`)
/// と、合計・verdict ごとの件数。
pub fn render_report(findings: &[RepoFindings]) -> String {
    let mut lines: Vec<String> = Vec::new();
    // 所有者が 2 つ以上のときだけ `owner/repo` と書く(1 つのときは従来どおりの出力)。
    let multi_owner = findings
        .iter()
        .map(|r| r.owner.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        > 1;
    for r in findings {
        for (d, f) in &r.domains {
            if f.verdict == Verdict::NotApplicable {
                continue;
            }
            let mut line = format!(
                "{}\tdomain={} verdict={} repo={}",
                f.verdict.as_str(),
                d.as_str(),
                f.verdict.as_str(),
                if multi_owner {
                    format!("{}/{}", r.owner, r.repo)
                } else {
                    r.repo.clone()
                }
            );
            if !f.missing.is_empty() {
                line.push_str(" missing=");
                line.push_str(&f.missing.join(","));
            }
            if let Some(rl) = f.review_layer() {
                line.push_str(" review_layer=");
                line.push_str(rl.as_str());
            }
            lines.push(line);
        }
    }
    lines.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let mut out = String::new();
    for l in &lines {
        // cut -f2-
        out.push_str(l.split_once('\t').map_or(l.as_str(), |(_, rest)| rest));
        out.push('\n');
    }
    let total: usize = findings.iter().map(|r| r.domains.len()).sum();
    out.push_str(&format!(
        "total: {total} finding(s) across {} repo(s)\n",
        findings.len()
    ));
    for v in Verdict::REPORT_ORDER {
        let count = findings
            .iter()
            .flat_map(|r| r.domains.iter())
            .filter(|(_, f)| f.verdict == v)
            .count();
        out.push_str(&format!("  {}={count}\n", v.as_str()));
    }
    out
}

/// drift があるか(bash 版 `any_drift` は「drift がなければ exit 0」で、
/// 真偽が逆なので注意)。dormancy-candidate(lifecycle の候補一覧、#261)と
/// advisory(releaser の過剰付与等、ADR-436 Amendment)は数えない — 「間違って
/// いる」状態ではなく、実行を失敗させる理由にならない。
pub fn any_drift(findings: &[RepoFindings]) -> bool {
    findings
        .iter()
        .flat_map(|r| r.domains.iter())
        .any(|(_, f)| {
            !matches!(
                f.verdict,
                Verdict::Ok
                    | Verdict::Exempt
                    | Verdict::NotApplicable
                    | Verdict::DormancyCandidate
                    | Verdict::Advisory
            )
        })
}

#[cfg(test)]
mod renovate_snapshot_tests {
    use super::*;
    #[test]
    fn observes_owned_actor_and_only_personal_installation() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("snapshot.json");
        assert_eq!(renovate_actor(&path), "renovate[bot]");
        assert!(read_renovate_installations(&path, "owner").is_none());
        std::fs::write(&path, r#"{"apps":[{"name":"renovate","slug":"my-renovate","complete":true,"installations":[{"account":"owner","repositories":["owner/a"]},{"account":"other-org","repositories":["other-org/secret"]}]}]}"#).unwrap();
        assert_eq!(renovate_actor(&path), "my-renovate[bot]");
        assert_eq!(
            read_renovate_installations(&path, "owner"),
            Some(vec!["owner/a".into()])
        );
        let query = crate::gh::build_graphql_query_for_actor(
            "owner",
            &["a".into()],
            &renovate_actor(&path),
        );
        assert!(query.contains("createdBy: \"my-renovate[bot]\""));
        assert!(!query.contains("createdBy: \"renovate[bot]\""));
        std::fs::write(
            &path,
            r#"{"apps":[{"name":"renovate","slug":"bad\"quote","installations":null}]}"#,
        )
        .unwrap();
        assert_eq!(renovate_actor(&path), "renovate[bot]");
        assert!(read_renovate_installations(&path, "owner").is_none());
    }
}
