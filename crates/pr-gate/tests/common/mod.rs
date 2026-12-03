//! 統合テストの共通部品(旧 `pr-gate.sh --selftest` の実験環境の移植、#415)。
//!
//! 対象は、cargo がビルドした bin。
//!
//! 旧 selftest は 1 つのリポジトリを順に書き換えながら全ケースを流していた。ここでは
//! ケースごとに同じ初期状態のリポジトリを作り直し、そのケースが前提にしていた状態
//! (origin/HEAD・upstream 設定など)だけを明示的に再現する。

#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 旧 selftest の gh スタブ(そのまま)。環境変数で応答を切り替える:
///   PR_GATE_STUB_NO_PR=1            : gh pr list が [] を返す
///   PR_GATE_STUB_PR_NUM / _BASE / _HEAD_OID : gh pr list が返す PR の中身
///   PR_GATE_STUB_RULES_FILE         : gh api rules/branches の応答(未指定なら [])
///   PR_GATE_STUB_RULES_FAIL=1       : gh api rules/branches を非ゼロ終了させる
///   PR_GATE_STUB_CHECKS_FILE        : gh pr checks --json の応答(未指定なら [])
///   PR_GATE_STUB_CHECKS_SEQ         : 指定すると CHECKS_FILE の代わりに、呼ぶたびに
///     `<SEQ>.0` `<SEQ>.1` … を順に返す(最後の 1 つで止まる。進み具合は `<SEQ>.n`)
///   PR_GATE_STUB_CHECKS_FILE_<番号> : その PR 番号だけの gh pr checks --json の応答(CHECKS_FILE / SEQ より優先)
///   PR_GATE_STUB_CHECKS_RC          : gh pr checks --json の exit code(既定 0。pending の 8 を再現する)
///   PR_GATE_STUB_INFLIGHT           : 完了していない workflow run の数(`gh api …/actions/runs?head_sha=…`。既定 0)
///   PR_GATE_STUB_LOG                : 指定すると gh の全呼び出しの引数を 1 行ずつ追記する
///   PR_GATE_STUB_RULES_DEFAULT_FILE : gh api rules/branches/main の応答(RULES_FILE より優先)
///   PR_GATE_STUB_MERGEABLE          : gh pr view --json mergeable の応答(既定 MERGEABLE)
///   PR_GATE_STUB_DEFAULT_BRANCH     : gh repo view の既定ブランチ名(未指定なら空 = 取得失敗)
///   PR_GATE_STUB_PR_BODY            : gh pr list が返す PR 本文(既定は
///     "Closes #1" + "No-Visual: selftest 既定本文" の 2 行)
///   PR_GATE_STUB_CHAIN_FILE         : gh pr list --state open(--head 無し)の応答
///   PR_GATE_STUB_STACK_EXT_RC       : gh stack --version の exit code(既定 0)
///   PR_GATE_STUB_STACKS_FILE / _RC  : gh api repos/<nwo>/stacks の応答 / exit code
///   PR_GATE_STUB_DRAFT              : gh pr list が返す isDraft(既定 false)
///   PR_GATE_STUB_HANDOFF_STATE / _FAIL : gh issue view の応答 / 失敗
///   PR_GATE_STUB_ALL_STATE          : gh pr list --state all が返す state
///   PR_GATE_STUB_MERGED_HEAD_OID    : gh pr list --state merged が返す PR の headRefOid(未指定なら [])
pub const STUB_GH: &str = r#"#!/usr/bin/env bash
jqbin="$(command -v jq)"
[[ -n "${PR_GATE_STUB_LOG:-}" ]] && echo "$*" >> "$PR_GATE_STUB_LOG"
case "$1" in
  pr)
    case "$2" in
      list)
        if [[ "$*" == *"--state all"* ]]; then
          if [[ -n "${PR_GATE_STUB_ALL_STATE:-}" ]]; then
            "$jqbin" -n --arg s "${PR_GATE_STUB_ALL_STATE}" '[{state:$s}]'
          else
            echo '[]'
          fi
        elif [[ "$*" == *"--state merged"* ]]; then
          if [[ -n "${PR_GATE_STUB_MERGED_HEAD_OID:-}" ]]; then
            "$jqbin" -n --arg h "${PR_GATE_STUB_MERGED_HEAD_OID}" '[{headRefOid:$h}]'
          else
            echo '[]'
          fi
        elif [[ "$*" != *"--head "* ]]; then
          if [[ -n "${PR_GATE_STUB_CHAIN_FILE:-}" && -f "${PR_GATE_STUB_CHAIN_FILE:-}" ]]; then
            cat "${PR_GATE_STUB_CHAIN_FILE}"
          else
            "$jqbin" -n --arg num "${PR_GATE_STUB_PR_NUM:-37}" --arg base "${PR_GATE_STUB_BASE:-main}" \
              '[{number:($num|tonumber), headRefName:"selftest-branch-unused", baseRefName:$base}]'
          fi
        elif [[ "${PR_GATE_STUB_NO_PR:-0}" == "1" ]]; then
          echo '[]'
        else
          "$jqbin" -n --arg num "${PR_GATE_STUB_PR_NUM:-37}" \
            --arg base "${PR_GATE_STUB_BASE:-main}" \
            --arg head "${PR_GATE_STUB_HEAD_OID:-0000000000000000000000000000000000000000}" \
            --arg body "${PR_GATE_STUB_PR_BODY-Closes #1
No-Visual: selftest 既定本文}" \
            --argjson draft "${PR_GATE_STUB_DRAFT:-false}" \
            '[{number:($num|tonumber), baseRefName:$base, headRefOid:$head, body:$body, isDraft:$draft}]'
        fi
        ;;
      checks)
        if [[ "$*" == *"--watch"* ]]; then
          echo "stub: --watch は呼ばない設計" >&2
          exit 97
        fi
        pr_file_var="PR_GATE_STUB_CHECKS_FILE_$3"
        if [[ -n "${!pr_file_var:-}" && -f "${!pr_file_var}" ]]; then
          cat "${!pr_file_var}"
          exit "${PR_GATE_STUB_CHECKS_RC:-0}"
        fi
        if [[ -n "${PR_GATE_STUB_CHECKS_SEQ:-}" ]]; then
          S="${PR_GATE_STUB_CHECKS_SEQ}"
          k=0; while [[ -f "$S.$((k+1))" ]]; do k=$((k+1)); done
          n="$(cat "$S.n" 2>/dev/null || echo 0)"; (( n > k )) && n=$k
          echo $((n+1)) > "$S.n"
          cat "$S.$n"
        elif [[ -n "${PR_GATE_STUB_CHECKS_FILE:-}" && -f "${PR_GATE_STUB_CHECKS_FILE:-}" ]]; then
          cat "${PR_GATE_STUB_CHECKS_FILE}"
        else
          echo '[]'
        fi
        exit "${PR_GATE_STUB_CHECKS_RC:-0}"
        ;;
      view)
        case "$*" in
          *baseRefName*) printf '%s\n' "${PR_GATE_STUB_BASE:-main}" ;;
          *mergeable*) printf '%s\n' "${PR_GATE_STUB_MERGEABLE:-MERGEABLE}" ;;
          *headRefOid*) printf '%s\n' "${PR_GATE_STUB_HEAD_OID:-0000000000000000000000000000000000000000}" ;;
          *number*) printf '%s\n' "${PR_GATE_STUB_PR_NUM:-37}" ;;
          *) exit 1 ;;
        esac
        ;;
      *) exit 1 ;;
    esac
    ;;
  repo)
    case "$2" in
      view)
        [[ -n "${PR_GATE_STUB_DEFAULT_BRANCH:-}" ]] || exit 1
        printf '%s\n' "${PR_GATE_STUB_DEFAULT_BRANCH}"
        ;;
      *) exit 1 ;;
    esac
    ;;
  issue)
    case "$2" in
      view)
        if [[ "${PR_GATE_STUB_HANDOFF_FAIL:-0}" == "1" ]]; then
          exit 1
        fi
        printf '%s\n' "${PR_GATE_STUB_HANDOFF_STATE:-OPEN}"
        ;;
      *) exit 1 ;;
    esac
    ;;
  stack)
    case "$2" in
      --version) exit "${PR_GATE_STUB_STACK_EXT_RC:-0}" ;;
      *) exit 1 ;;
    esac
    ;;
  api)
    case "$*" in
      *rules/branches*)
        if [[ "${PR_GATE_STUB_RULES_FAIL:-0}" == "1" ]]; then
          exit 1
        fi
        if [[ "$*" == *"rules/branches/main"* && -n "${PR_GATE_STUB_RULES_DEFAULT_FILE:-}" && -f "${PR_GATE_STUB_RULES_DEFAULT_FILE:-}" ]]; then
          cat "${PR_GATE_STUB_RULES_DEFAULT_FILE}"
        elif [[ -n "${PR_GATE_STUB_RULES_FILE:-}" && -f "${PR_GATE_STUB_RULES_FILE:-}" ]]; then
          cat "${PR_GATE_STUB_RULES_FILE}"
        else
          echo '[]'
        fi
        ;;
      *actions/runs*)
        # 完了していない workflow run の数(`gh api repos/<nwo>/actions/runs?head_sha=…` の `-q` の結果)。
        printf '%s\n' "${PR_GATE_STUB_INFLIGHT:-0}"
        ;;
      *stacks*)
        if [[ "${PR_GATE_STUB_STACKS_RC:-0}" != "0" ]]; then
          exit "${PR_GATE_STUB_STACKS_RC}"
        fi
        if [[ -n "${PR_GATE_STUB_STACKS_FILE:-}" && -f "${PR_GATE_STUB_STACKS_FILE:-}" ]]; then
          cat "${PR_GATE_STUB_STACKS_FILE}"
        else
          echo '[]'
        fi
        ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
"#;

pub const RULES_2: &str = r#"[{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"job-a"},{"context":"job-b"}]}}]"#;
pub const CHECKS_2PASS: &str = r#"[{"name":"job-a","bucket":"pass","link":"https://x/runs/1/job/11","workflow":"CI"},{"name":"job-b","bucket":"pass","link":"https://x/runs/1/job/12","workflow":"CI"}]"#;
pub const CHECKS_1OF2: &str =
    r#"[{"name":"job-a","bucket":"pass","link":"https://x/runs/1/job/11","workflow":"CI"}]"#;
pub const CHECKS_PARTIAL_PENDING: &str = r#"[{"name":"job-a","bucket":"pass","link":"https://x/runs/1/job/11","workflow":"CI"},{"name":"job-b","bucket":"pending","link":"https://x/runs/1/job/12","workflow":"CI"}]"#;
pub const CHECKS_PARTIAL_FAIL: &str = r#"[{"name":"job-a","bucket":"pass","link":"https://x/runs/1/job/11","workflow":"CI"},{"name":"job-b","bucket":"fail","link":"https://x/runs/1/job/12","workflow":"CI"}]"#;
pub const CHECKS_QUIESCE_PASS: &str = r#"[{"name":"Shell script validation","bucket":"pass","link":"https://x/runs/2/job/21","workflow":"CI"}]"#;
pub const CHECKS_QUIESCE_FAIL: &str = r#"[{"name":"Shell script validation","bucket":"fail","link":"https://x/runs/2/job/21","workflow":"CI"}]"#;
pub const CHECKS_REQ_PASS_OTHER_PENDING: &str = r#"[{"name":"job-a","bucket":"pass","link":"https://x/runs/1/job/11","workflow":"CI"},{"name":"job-b","bucket":"pass","link":"https://x/runs/1/job/12","workflow":"CI"},{"name":"altair","bucket":"pending","link":"https://x/runs/3/job/31","workflow":"Darwin"}]"#;
pub const CHECKS_OTHER_FAIL_REQ_PENDING: &str = r#"[{"name":"job-a","bucket":"pending","link":"https://x/runs/1/job/11","workflow":"CI"},{"name":"job-b","bucket":"pending","link":"https://x/runs/1/job/12","workflow":"CI"},{"name":"lint","bucket":"fail","link":"https://x/runs/4/job/41","workflow":"Lint"}]"#;
pub const ZERO_OID: &str = "0000000000000000000000000000000000000000";

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    /// stdout + stderr(旧 selftest の `"$out$(cat "$dir/err")"`)。
    pub fn all(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
    /// SessionStart の additionalContext(取れなければ空)。
    pub fn ctx(&self) -> String {
        serde_ctx(&self.stdout)
    }
}

fn serde_ctx(stdout: &str) -> String {
    // jq -r '.hookSpecificOutput.additionalContext'
    serde_json::from_str::<serde_json::Value>(stdout)
        .ok()
        .and_then(|v| {
            v.pointer("/hookSpecificOutput/additionalContext")
                .and_then(|c| c.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// 親の PATH から実行ファイルの絶対パスを引く(子の PATH を差し替えるため)。
pub fn which(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} not on PATH"))
}

pub fn write_exec(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// 1 ケース分の隔離環境: github remote 付きの git repo(base → c1 → c2、
/// origin/main = base、FETCH_HEAD は新しい)と gh スタブ。
pub struct Fx {
    pub tmp: tempfile::TempDir,
    pub repo: PathBuf,
    pub real_head: String,
    /// 対象を呼ぶときの PATH(既定は stub + 親の PATH)。
    pub path: String,
}

impl Fx {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        write_exec(&bin.join("gh"), STUB_GH);
        std::fs::create_dir_all(tmp.path().join("home")).unwrap();
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let mut fx = Fx {
            tmp,
            repo,
            real_head: String::new(),
            path,
        };
        fx.git(&["init", "-q"]);
        fx.commit("base");
        fx.git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/example/example.git",
        ]);
        let base = fx.rev("HEAD");
        fx.git(&["update-ref", "refs/remotes/origin/main", &base]);
        // fetch(ネットワーク I/O)は対象外。FETCH_HEAD を作って TTL 判定
        // (「新しければ fetch しない」)だけを検査する。
        std::fs::write(fx.repo.join(".git/FETCH_HEAD"), "").unwrap();
        fx.commit("c1");
        fx.commit("c2");
        fx.real_head = fx.rev("HEAD");
        std::fs::write(fx.allowlist(), "example/example\n").unwrap();
        fx
    }

    pub fn dir(&self) -> &Path {
        self.tmp.path()
    }
    pub fn allowlist(&self) -> PathBuf {
        self.dir().join("allowlist")
    }

    fn git_env(c: &mut Command) {
        c.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
    }

    /// `git -C <dir> …`(失敗は panic)。stdout(末尾改行除去)を返す。
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        Self::git_env(&mut c);
        let out = c.stdin(Stdio::null()).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }
    pub fn git(&self, args: &[&str]) -> String {
        let repo = self.repo.clone();
        self.git_in(&repo, args)
    }
    pub fn commit(&self, msg: &str) {
        self.git(&[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-q",
            "-m",
            msg,
        ]);
    }
    pub fn rev(&self, r: &str) -> String {
        self.git(&["rev-parse", r])
    }
    pub fn branch(&self) -> String {
        self.git(&["branch", "--show-current"])
    }
    pub fn write(&self, name: &str, body: &str) -> String {
        let p = self.dir().join(name);
        std::fs::write(&p, body).unwrap();
        p.display().to_string()
    }

    /// 現在のブランチの upstream を origin/gate-test-upstream(= `at`)に張る。
    pub fn set_upstream(&self, at: &str) {
        self.git(&["update-ref", "refs/remotes/origin/gate-test-upstream", at]);
        let b = self.branch();
        self.git(&["config", &format!("branch.{b}.remote"), "origin"]);
        self.git(&[
            "config",
            &format!("branch.{b}.merge"),
            "refs/heads/gate-test-upstream",
        ]);
    }

    /// origin/HEAD を origin/<name>(= `at`、None なら既存の ref のまま)に向ける。
    pub fn set_origin_head(&self, name: &str, at: Option<&str>) {
        if let Some(at) = at {
            self.git(&["update-ref", &format!("refs/remotes/origin/{name}"), at]);
        }
        self.git(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            &format!("refs/remotes/origin/{name}"),
        ]);
    }

    /// 対象を呼ぶ。`sub` は "stop" / "session-start"。
    /// 古い観測形で返す: Stop の block は、標準出力の JSON(`decision: "block"`、終了コード 0)で出るが、
    /// このテストの約 110 の assert は、終了コード 2 と標準エラー(理由 + 改行)で書かれている。
    /// 輸送そのものは `run_in_raw` と、`stop_block_travels_as_json_on_stdout` が確かめる。
    pub fn run_in(&self, project: &Path, sub: &str, stdin: &str, envs: &[(&str, &str)]) -> Run {
        let raw = self.run_in_raw(project, sub, stdin, envs);
        if sub != "stop" || raw.code != 0 {
            return raw;
        }
        let block = serde_json::from_str::<serde_json::Value>(&raw.stdout)
            .ok()
            .filter(|v| v["decision"] == "block")
            .and_then(|v| v["reason"].as_str().map(str::to_string));
        match block {
            Some(reason) => Run {
                code: 2,
                stdout: String::new(),
                stderr: format!("{}{reason}\n", raw.stderr),
            },
            None => raw,
        }
    }

    /// 読み替えない、プロセスの出力そのもの。
    pub fn run_in_raw(&self, project: &Path, sub: &str, stdin: &str, envs: &[(&str, &str)]) -> Run {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pr-gate"));
        c.arg(sub).env_clear();
        for k in ["LANG", "LC_ALL", "LC_CTYPE", "TMPDIR"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c.env("HOME", self.dir().join("home"))
            .env("PATH", &self.path)
            .env("PR_GATE_DIR", self.dir().join("state"))
            .env("PR_GATE_ALLOWLIST", self.allowlist())
            .env("PR_GATE_CHECK_APPEAR_TIMEOUT", "0")
            .env("PR_GATE_QUIESCE", "0")
            .env("PR_GATE_CI_TIMEOUT", "0")
            .env("PR_GATE_POLL_INTERVAL", "0.05")
            .env("CLAUDE_PROJECT_DIR", project)
            // G_prior の `git fetch origin <base>` をネットワークに出さない。
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TERMINAL_PROMPT", "0");
        Self::git_env(&mut c);
        for (k, v) in envs {
            c.env(k, v);
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).ok();
        let o = child.wait_with_output().unwrap();
        Run {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    /// `pr-checks-wait` を呼ぶ(stub の gh + 隔離した HOME)。
    pub fn run_wait(&self, args: &[&str], envs: &[(&str, &str)]) -> Run {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pr-checks-wait"));
        c.args(args).env_clear().current_dir(&self.repo);
        for k in ["LANG", "LC_ALL", "LC_CTYPE", "TMPDIR"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c.env("HOME", self.dir().join("home"))
            .env("PATH", &self.path)
            .env("PR_GATE_CHECK_APPEAR_TIMEOUT", "0")
            .env("PR_GATE_QUIESCE", "0")
            .env("PR_GATE_POLL_INTERVAL", "0.05")
            .env("GIT_TERMINAL_PROMPT", "0");
        Self::git_env(&mut c);
        for (k, v) in envs {
            c.env(k, v);
        }
        let o = c.stdin(Stdio::null()).output().unwrap();
        Run {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    pub fn hookinput(&self, sid: &str) -> String {
        format!(
            r#"{{"cwd":"{}","session_id":"{sid}"}}"#,
            self.repo.display()
        )
    }

    pub fn stop(&self, sid: &str, envs: &[(&str, &str)]) -> Run {
        self.run_in(&self.repo, "stop", &self.hookinput(sid), envs)
    }
    /// 読み替えない `stop`。
    pub fn stop_raw(&self, sid: &str, envs: &[(&str, &str)]) -> Run {
        self.run_in_raw(&self.repo, "stop", &self.hookinput(sid), envs)
    }
    pub fn session_start(&self, sid: &str, envs: &[(&str, &str)]) -> Run {
        self.run_in(&self.repo, "session-start", &self.hookinput(sid), envs)
    }

    /// 旧 selftest の `glink`: push 済み + 全 required pass(「あとは終わるだけ」)
    /// の状態で本文だけを差し替えて stop を流す。
    pub fn glink(&self, sid: &str, body: &str) -> Run {
        let rules = self.write("rules-2.json", RULES_2);
        let checks = self.write("checks-2pass.json", CHECKS_2PASS);
        self.stop(
            sid,
            &[
                ("PR_GATE_STUB_HEAD_OID", &self.real_head),
                ("PR_GATE_STUB_RULES_FILE", &rules),
                ("PR_GATE_STUB_CHECKS_FILE", &checks),
                ("PR_GATE_STUB_PR_BODY", body),
            ],
        )
    }
}

impl Default for Fx {
    fn default() -> Self {
        Self::new()
    }
}
