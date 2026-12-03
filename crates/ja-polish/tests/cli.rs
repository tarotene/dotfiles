//! CLI の端から端まで。`llm` は環境変数 `JA_POLISH_LLM_BIN` で偽のスクリプトに差し替える
//! (本物のモデルは呼ばない)。状態・設定・スタイルガイドもすべて一時ディレクトリに向ける。

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("style.md"), "# 規約\nR1. 常体で書く\n").unwrap();
        Sandbox { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    /// 偽の `llm`: 標準入力を読み捨て、`body` を標準出力に出す(`fail` なら標準エラーに出して失敗)。
    fn fake_llm(&self, body: &str, fail: bool) {
        let script = if fail {
            format!("#!/bin/sh\ncat > /dev/null\necho '{body}' >&2\nexit 1\n")
        } else {
            format!(
                "#!/bin/sh\ncat > $0.stdin\nprintf '%s\\n' \"$@\" > $0.args\nprintf '%s\\n' '{body}'\n"
            )
        };
        let p = self.path("llm");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// 偽の `gh`: `gh <issue|pr> view …` に、`body` を標準出力で返す(引数は `gh.args` に残す)。
    fn fake_gh(&self, body: &str) {
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > $0.args\nprintf '%s' '{body}'\n");
        let p = self.path("gh");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ja-polish"));
        c.env_clear()
            // この一時ディレクトリを PATH の先頭に置く(`fake_gh` を置いたときだけ、偽の `gh` が使われる)。
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.dir.path().display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("HOME", self.dir.path())
            // `env_clear` は TMPDIR も消す。textlint の一時ディレクトリが /tmp(sandbox では読み取り専用)に
            // 向かわないよう、作業用のディレクトリを指す。
            .env("TMPDIR", self.dir.path())
            .env("XDG_STATE_HOME", self.path("state"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("JA_POLISH_LLM_BIN", self.path("llm"))
            .env("JA_POLISH_STYLE_FILE", self.path("style.md"))
            // ホストに textlint があっても、既存のテストが影響されないよう、存在しない実行ファイルを指す
            // (見つからないときは入力のまま。textlint を使うテストだけ `fake_textlint` で差し替える)。
            .env("JA_POLISH_TEXTLINT_BIN", self.path("no-such-textlint"));
        c
    }

    fn records(&self) -> String {
        std::fs::read_to_string(self.path("state/claude/ja-polish/records.jsonl"))
            .unwrap_or_default()
    }

    fn gate_events(&self) -> String {
        std::fs::read_to_string(self.path("state/claude/gate-events.jsonl")).unwrap_or_default()
    }
}

fn text(o: &Output) -> (String, String, Option<i32>) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
        o.status.code(),
    )
}

const GOOD: &str = "<para n=\"1\">文章を直す。</para>";
const SRC: &str = "文章を直すことができる。\n";

#[test]
fn file_mode_polishes_records_and_is_idempotent() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, err, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    assert!(out.contains("- 文章を直すことができる。"), "{out}");
    assert!(out.contains("+ 文章を直す。"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "文章を直す。\n");
    assert_eq!(sb.records().lines().count(), 1);
    assert!(sb.gate_events().contains("\"gate\":\"ja-polish\""));
    assert!(sb.gate_events().contains("\"decision\":\"pass\""));

    // 指示文は stdin ではなく引数で渡るので、依頼文の中身は偽の llm が残した stdin で見る。
    let sent = std::fs::read_to_string(sb.path("llm.stdin")).unwrap();
    assert!(
        sent.contains("<text>\n文章を直すことができる。\n</text>"),
        "{sent}"
    );

    // 2 回目: 記録があるので何もしない(LLM も呼ばない)。
    std::fs::remove_file(sb.path("llm.stdin")).unwrap();
    let (out, _, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0));
    assert!(out.contains("書き直す日本語の段落はありません"), "{out}");
    assert!(!sb.path("llm.stdin").exists(), "2 回目は llm を呼ばない");
}

/// `llm prompt` は `-n` でも、履歴のデータベース(既定は llm のユーザーディレクトリの `logs.db`)を
/// 必ず開く。そのディレクトリに書き込めない環境(Codex から実行したとき。2026-11-15)では
/// `sqlite3.OperationalError: unable to open database file` で失敗するので、`-d :memory:` を渡して
/// ファイルに依存させない。引数が除外されると、この検査が失敗する。
#[test]
fn llm_is_called_with_an_in_memory_log_database() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();
    let (out, err, code) = text(&sb.cmd().arg("--dry-run").arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}{err}");

    let args: Vec<String> = std::fs::read_to_string(sb.path("llm.args"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert!(
        args.windows(2).any(|w| w[0] == "-d" && w[1] == ":memory:"),
        "{args:?}"
    );
    assert!(args.iter().any(|a| a == "-n"), "{args:?}");
}

#[test]
fn stdin_mode_prints_text_and_reports_on_stderr() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let mut child = sb
        .cmd()
        .arg("--stdin")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(SRC.as_bytes())
        .unwrap();
    let (out, err, code) = text(&child.wait_with_output().unwrap());
    assert_eq!(code, Some(0));
    assert_eq!(out, "文章を直す。\n");
    assert!(err.contains("書き直し 1"), "{err}");
}

#[test]
fn dry_run_changes_nothing_and_records_nothing() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();
    let (out, _, code) = text(&sb.cmd().arg("--dry-run").arg(&file).output().unwrap());
    assert_eq!(code, Some(0));
    assert!(out.contains("+ 文章を直す。"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), SRC);
    assert!(sb.records().is_empty());
    assert!(sb.gate_events().is_empty());
}

#[test]
fn llm_failure_passes_through_records_skip_and_logs_fail_open() {
    let sb = Sandbox::new();
    sb.fake_llm(
        "Error: No key found - add one with `llm keys set gemini`",
        true,
    );
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, _, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "素通しは失敗にしない");
    assert!(out.contains("素通し 1"), "{out}");
    assert!(out.contains("No key found"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), SRC, "元のまま");
    assert!(sb.records().contains("\"state\":\"skipped\""));
    assert!(
        !sb.records().contains("transient"),
        "キーの未設定は一時的な失敗ではない: {}",
        sb.records()
    );
    assert!(sb.gate_events().contains("\"decision\":\"fail-open\""));
}

impl Sandbox {
    /// 設定ファイル(`ja-polish.toml`)を置く。待ちは 0 にして、テストを待たせない。
    fn config(&self, extra: &str) {
        let p = self.path("config/dotfiles/ja-polish.toml");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, format!("retry_base_ms = 0\n{extra}")).unwrap();
    }

    /// 偽の `llm`: 最初の `busy_calls` 回は混雑のエラーで失敗し、その後は `body` を返す。
    /// 呼ばれるたびに、`-m` のモデル名と `-o thinking_level` の値(なければ `none`)を
    /// `llm.args` に 1 行で残す(指示文は複数行なので、引数の全体は残さない)。
    fn flaky_llm(&self, busy_calls: u32, body: &str) {
        let script = format!(
            "#!/bin/sh\ncat > /dev/null\nmodel=; level=none; prev=\nfor a in \"$@\"; do\n  [ \"$prev\" = \"-m\" ] && model=\"$a\"\n  [ \"$prev\" = \"thinking_level\" ] && level=\"$a\"\n  prev=\"$a\"\ndone\necho \"$model $level\" >> $0.args\nn=$(cat $0.count 2>/dev/null || echo 0)\nn=$((n+1))\necho $n > $0.count\nif [ \"$n\" -le {busy_calls} ]; then\n  echo 'Error: This model is currently experiencing high demand.' >&2\n  exit 1\nfi\nprintf '%s\\n' '{body}'\n"
        );
        let p = self.path("llm");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn llm_args(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("llm.args"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

impl Sandbox {
    /// 偽の `textlint`: 入力ファイル(4 つ目の引数)の「することができる」を「できる」に直す。
    fn fake_textlint(&self) -> PathBuf {
        let p = self.path("textlint");
        std::fs::write(
            &p,
            "#!/bin/sh\nsed -i 's/することができる/できる/' \"$4\"\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }
}

const REDUNDANT: &str = "文書を検証することができる。\n";

#[test]
fn textlint_pre_fix_survives_a_failing_llm_and_is_shown_in_the_report() {
    let sb = Sandbox::new();
    sb.fake_llm("Error: No key found - add one", true);
    let tl = sb.fake_textlint();
    let file = sb.path("doc.md");
    std::fs::write(&file, REDUNDANT).unwrap();

    let (out, _, code) = text(
        &sb.cmd()
            .env("JA_POLISH_TEXTLINT_BIN", &tl)
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0));
    assert!(out.contains("素通し 1"), "{out}");
    assert!(out.contains("textlint の直しだけ入った"), "{out}");
    assert!(out.contains("+ 文書を検証できる。"), "{out}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "文書を検証できる。\n",
        "モデルが通せなくても、前段の直しは入る"
    );
    // 記録の鍵は、直したあとの本文。関所は、直したあとの文書を通したものとみなす。
    let (out, _, code) = text(&sb.cmd().arg("--check").arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}");
}

#[test]
fn textlint_runs_before_and_after_the_llm_with_the_pre_fixed_text_sent() {
    let sb = Sandbox::new();
    // モデルは、冗長な言い回しを持ち込んで返す。後段の textlint が直す。
    sb.fake_llm("<para n=\"1\">文書を確認することができる。</para>", false);
    let tl = sb.fake_textlint();
    let file = sb.path("doc.md");
    std::fs::write(&file, REDUNDANT).unwrap();

    let (out, err, code) = text(
        &sb.cmd()
            .env("JA_POLISH_TEXTLINT_BIN", &tl)
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    let sent = std::fs::read_to_string(sb.path("llm.stdin")).unwrap();
    assert!(
        sent.contains("<text>\n文書を検証できる。\n</text>"),
        "前段で直した本文を送る: {sent}"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "文書を確認できる。\n",
        "後段が、モデルの持ち込んだ冗長表現を直す"
    );
}

#[test]
fn textlint_false_in_the_config_turns_the_fixer_off() {
    let sb = Sandbox::new();
    sb.config("textlint = false\n");
    sb.fake_llm("Error: No key found - add one", true);
    let tl = sb.fake_textlint();
    let file = sb.path("doc.md");
    std::fs::write(&file, REDUNDANT).unwrap();
    let (out, _, _) = text(
        &sb.cmd()
            .env("JA_POLISH_TEXTLINT_BIN", &tl)
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert!(out.contains("素通し 1"), "{out}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        REDUNDANT,
        "設定で切れば、直さない"
    );
}

#[test]
fn busy_is_retried_and_the_thinking_level_is_passed_to_llm() {
    let sb = Sandbox::new();
    sb.config("thinking_level = \"minimal\"\nfallback_model = \"\"\n");
    sb.flaky_llm(1, GOOD);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, err, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "文章を直す。\n");
    let args = sb.llm_args();
    assert_eq!(
        args,
        vec!["gemini-3.8-flash minimal", "gemini-3.8-flash minimal"],
        "混雑で 1 回失敗し、同じモデルへの再依頼で通った"
    );
    assert!(sb.gate_events().contains("\"decision\":\"pass\""));
}

#[test]
fn busy_forever_falls_back_then_records_a_transient_skip() {
    let sb = Sandbox::new();
    sb.config("fallback_model = \"fb-model\"\nthinking_level = \"low\"\n");
    sb.flaky_llm(99, GOOD);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, _, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "素通しは失敗にしない");
    assert!(out.contains("素通し 1"), "{out}");
    assert!(out.contains("予備の fb-model も失敗"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), SRC, "元のまま");
    let args = sb.llm_args();
    assert_eq!(
        args,
        vec![
            "gemini-3.8-flash low",
            "gemini-3.8-flash low",
            "gemini-3.8-flash low",
            "fb-model none"
        ],
        "主を 3 回、予備を 1 回(予備には思考量を渡さない)"
    );
    assert!(
        sb.records().contains("\"transient\":true"),
        "{}",
        sb.records()
    );
    assert!(sb.gate_events().contains("\"decision\":\"fail-open\""));
}

#[test]
fn a_passed_through_paragraph_is_polished_on_the_next_run_while_the_gate_counts_it_as_passed() {
    let sb = Sandbox::new();
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    // 1 回目: キーがなくて素通し。
    sb.fake_llm("Error: No key found - add one", true);
    let (out, _, _) = text(&sb.cmd().arg(&file).output().unwrap());
    assert!(out.contains("素通し 1"), "{out}");

    // 関所の見方(`--check`): 素通しも通した。動けない間に何も出せなくならないための設計。
    let (out, _, code) = text(&sb.cmd().arg("--check").arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("未通過の日本語の段落はありません"), "{out}");

    // 2 回目: 直ったので、同じ文面が書き直される(以前は「書き直す段落はありません」で、直らなかった)。
    sb.fake_llm(GOOD, false);
    let (out, err, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "文章を直す。\n");

    // 3 回目: 書き直した記録があるので、もう送らない。
    std::fs::remove_file(sb.path("llm.stdin")).unwrap();
    let (out, _, _) = text(&sb.cmd().arg(&file).output().unwrap());
    assert!(out.contains("書き直す日本語の段落はありません"), "{out}");
    assert!(!sb.path("llm.stdin").exists());
}

#[test]
fn missing_style_guide_refuses_to_send_and_passes_through() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();
    let (out, _, code) = text(
        &sb.cmd()
            .env("JA_POLISH_STYLE_FILE", sb.path("nope.md"))
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0));
    assert!(out.contains("素通し 1") && out.contains("nope.md"), "{out}");
    assert!(!sb.path("llm.stdin").exists(), "基準なしでは送らない");
}

#[test]
fn check_lists_unrecorded_paragraphs_and_clears_after_polishing() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("doc.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, _, code) = text(&sb.cmd().args(["--check"]).arg(&file).output().unwrap());
    assert_eq!(code, Some(1));
    assert!(out.contains("未通過") && out.contains("段落 1"), "{out}");

    sb.cmd().arg(&file).output().unwrap();
    let (out, _, code) = text(&sb.cmd().args(["--check"]).arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}");
}

#[test]
fn only_changed_paragraphs_are_polished_when_a_baseline_exists() {
    let sb = Sandbox::new();
    let root = sb.path("repo");
    std::fs::create_dir(&root).unwrap();
    let git = |args: &[&str]| {
        let st = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    git(&["config", "commit.gpgsign", "false"]);
    let file = root.join("doc.md");
    std::fs::write(&file, "承認済みの翻訳調な段落です。\n").unwrap();
    git(&["add", "doc.md"]);
    git(&["commit", "-q", "-m", "base"]);
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    std::fs::write(
        &file,
        "承認済みの翻訳調な段落です。\n\n文章を直すことができる。\n",
    )
    .unwrap();

    sb.fake_llm(GOOD, false);
    let (out, err, code) = text(&sb.cmd().arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "承認済みの翻訳調な段落です。\n\n文章を直す。\n",
        "基点にある段落は触らない"
    );
    let sent = std::fs::read_to_string(sb.path("llm.stdin")).unwrap();
    assert!(
        sent.contains("<before>\n承認済みの翻訳調な段落です。\n</before>"),
        "前の段落は参考として渡す: {sent}"
    );
    assert!(!sent.contains("<text>\n承認済み"), "{sent}");
}

impl Sandbox {
    /// 偽の `llm`: 標準入力を `llm.stdin` に、引数を `llm.args` に残し、`body` を標準出力に出す。
    fn fake_llm_keeping_args(&self, body: &str) {
        let script = format!(
            "#!/bin/sh\ncat > $0.stdin\nprintf '%s\\n' \"$@\" > $0.args\nprintf '%s\\n' '{body}'\n"
        );
        let p = self.path("llm");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn with_messages(&self, body: &str) {
        std::fs::write(self.path("messages.toml"), body).unwrap();
    }

    fn message_cmd(&self) -> Command {
        let mut c = self.cmd();
        c.env("JA_POLISH_MESSAGES_FILE", self.path("messages.toml"));
        c
    }
}

#[test]
fn message_mode_sends_the_phrasebank_with_the_style_and_marks_the_records() {
    let sb = Sandbox::new();
    sb.with_messages("# 例文集\n[ja.move.closing]\nlabel = \"結び\"\n# 目印: PHRASEBANK-MARK\n");
    sb.fake_llm_keeping_args(GOOD);
    let file = sb.path("mail.md");
    std::fs::write(&file, SRC).unwrap();

    let (out, err, code) = text(
        &sb.message_cmd()
            .arg("--message")
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    let args = std::fs::read_to_string(sb.path("llm.args")).unwrap();
    assert!(
        args.contains("R1. 常体で書く") && args.contains("PHRASEBANK-MARK"),
        "文体規約と例文集の両方を基準にする: {args}"
    );
    assert!(args.contains("例文どおりの言い回し"), "{args}");
    assert!(
        sb.records().contains("\"message\":true"),
        "{}",
        sb.records()
    );
}

#[test]
fn a_document_pass_does_not_count_as_a_message_pass() {
    let sb = Sandbox::new();
    sb.with_messages("# 例文集\n");
    sb.fake_llm_keeping_args(GOOD);
    let file = sb.path("mail.md");
    std::fs::write(&file, SRC).unwrap();

    // 文書の基準で通す。文書の `--check` は通るが、メッセージの `--check` は未通過のまま。
    sb.cmd().arg(&file).output().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "文章を直す。\n");
    let (out, _, code) = text(&sb.cmd().arg("--check").arg(&file).output().unwrap());
    assert_eq!(code, Some(0), "{out}");
    let (out, _, code) = text(
        &sb.message_cmd()
            .args(["--check", "--message"])
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(1), "{out}");

    // メッセージの基準で、同じ段落をもう一度通す。通したあとは、メッセージの `--check` も通る。
    std::fs::remove_file(sb.path("llm.stdin")).unwrap();
    let (out, err, code) = text(
        &sb.message_cmd()
            .arg("--message")
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(sb.path("llm.stdin").exists(), "もう一度送る: {out}");
    let (out, _, code) = text(
        &sb.message_cmd()
            .args(["--check", "--message"])
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}");
}

#[test]
fn missing_phrasebank_refuses_to_send_in_message_mode() {
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("mail.md");
    std::fs::write(&file, SRC).unwrap();
    let (out, _, code) = text(
        &sb.cmd()
            .env("JA_POLISH_MESSAGES_FILE", sb.path("nope.toml"))
            .arg("--message")
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0));
    assert!(
        out.contains("素通し 1") && out.contains("nope.toml"),
        "{out}"
    );
    assert!(!sb.path("llm.stdin").exists(), "例文集なしでは送らない");
}

#[test]
fn bad_usage_exits_2() {
    let sb = Sandbox::new();
    let o = sb.cmd().output().unwrap();
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn issue_baseline_keeps_the_items_already_in_the_body_untouched() {
    // F64・F65・F76: 既存の Issue の本文に項目を足すとき、いまの本文を基点にすると、足した項目だけが対象になる
    // (基点なしでは、箇条書き全体が 1 段落で、触っていない項目まで書き直して用語を変えた)。
    let sb = Sandbox::new();
    sb.fake_llm("<para n=\"1\">- 新しい項目を直す。</para>", false);
    sb.fake_gh("- 一つ目の項目で、直すことができる。\n- 二つ目の項目です。\n");
    let file = sb.path("body.md");
    std::fs::write(
        &file,
        "- 一つ目の項目で、直すことができる。\n- 二つ目の項目です。\n- 新しい項目を直すことができる。\n",
    )
    .unwrap();

    let (out, err, code) = text(
        &sb.cmd()
            .args(["--issue", "o/r#12"])
            .arg(&file)
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("書き直し 1 / 変更なし 0 / 素通し 0"), "{out}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "- 一つ目の項目で、直すことができる。\n- 二つ目の項目です。\n- 新しい項目を直す。\n",
        "既存の項目は、そのまま残る"
    );
    let args = std::fs::read_to_string(sb.path("gh.args")).unwrap();
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        ["issue", "view", "12", "--json", "body", "--jq", ".body", "-R", "o/r"]
    );
}

#[test]
fn issue_baseline_reports_when_the_body_cannot_be_fetched() {
    // 本人が基点を求めたのに、黙って基点なしにしない(全項目を書き直すことになる)。
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    let file = sb.path("body.md");
    std::fs::write(&file, SRC).unwrap();
    std::fs::write(sb.path("gh"), "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(sb.path("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let (out, err, code) = text(&sb.cmd().args(["--pr", "#3"]).arg(&file).output().unwrap());
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("本文を取得できません"), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), SRC, "書き換えない");
    // 組み合わせの誤り・対象の形の誤りは、使い方の誤り(2)。
    for args in [
        vec!["--issue", "x", "--pr", "1"],
        vec!["--issue", "1", "--no-baseline"],
        vec!["--issue"],
    ] {
        let o = sb.cmd().args(&args).arg(&file).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn carry_gives_a_renumbered_paragraph_the_record_of_the_original() {
    // F80・F90: 改番で数字だけが変わった段落は、元の段落の記録を引き継ぐ。語が変わった段落は引き継がない。
    let sb = Sandbox::new();
    sb.fake_llm(GOOD, false);
    std::fs::create_dir_all(sb.path("config/dotfiles")).unwrap();
    std::fs::write(sb.path("config/dotfiles/ja-polish.toml"), "model = \"m\"\n").unwrap();
    let repo = sb.path("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let st = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    git(&["config", "commit.gpgsign", "false"]);
    let old = "ADR-0000 を参照して直す。\n\nこの段落は語も変わります。\n";
    std::fs::write(repo.join("0000-x.md"), old).unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    // 改番のあと: 1 つ目は数字だけ、2 つ目は語も変わった。
    std::fs::write(
        repo.join("1729-x.md"),
        "ADR-1729 を参照して直す。\n\nこの段落は語を変えました。\n",
    )
    .unwrap();
    // 元の 2 段落を、書き直しの記録に載せる(`ja-polish` を通したのと同じ)。
    let records_path = sb.path("state/claude/ja-polish/records.jsonl");
    ja_polish::records::append(
        &records_path,
        &[
            ja_polish::records::Entry::polished(
                ja_polish::blocks::hash("ADR-0000 を参照して直す。"),
                "m",
            ),
            ja_polish::records::Entry::polished(
                ja_polish::blocks::hash("この段落は語も変わります。"),
                "m",
            ),
        ],
    )
    .unwrap();
    let before = sb.records().lines().count();
    let (out, err, code) = text(
        &sb.cmd()
            .current_dir(&repo)
            .args(["carry", "--from", "HEAD:0000-x.md", "1729-x.md"])
            .output()
            .unwrap(),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("引き継いだ段落 1"), "{out}");
    let records = sb.records();
    assert_eq!(records.lines().count(), before + 1, "{records}");
    assert!(
        records.lines().last().unwrap().contains("\"carried\":true"),
        "{records}"
    );
    // 何もしない形: 設定のない機体、使い方の誤り。
    let o = sb.cmd().args(["carry", "--from"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
}
