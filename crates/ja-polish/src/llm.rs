//! モデルへの依頼: `llm` コマンドの呼び出し、指示文と依頼文の組み立て、応答の読み取り。
//!
//! `llm`(Simon Willison の LLM CLI)は標準入力を受けて文字列を返すだけで、道具を渡さない
//! 限り、ファイルを読む・コマンドを走らせるといった動きがそもそもできない。文書の中に紛れた
//! 指示文に乗っ取られる余地を、設定でなく構造で消すために Gemini CLI でなくこちらを使う
//! (docs/agents/ja-polish.md)。

use process_control::{spawn_group, wait_with_timeout};
use regex::Regex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 依頼と応答の記録の置き場を指す環境変数(`ja-polish --trace <dir>` も同じ値を設定する)。
/// 立てたときだけ、`llm` を呼ぶたびに 1 ファイルを書く(既定は何も書かない)。
pub const TRACE_ENV: &str = "JA_POLISH_TRACE_DIR";

/// 依頼 1 回の記録(`TRACE_ENV` の置き場に 1 ファイル)。
struct Trace<'a> {
    req: &'a Request<'a>,
    /// `llm` の標準出力・標準エラー。
    stdout: &'a [u8],
    stderr: &'a [u8],
    /// `ok`・`failed`・`timeout`。
    outcome: &'static str,
    exit_code: Option<i32>,
}

/// 依頼と応答を、`dir` に 1 依頼 1 ファイル(JSON、所有者だけが読める)で書く。書けなくても依頼は止めない。
///
/// `llm` の終了コードは、ここでなく呼び出し元が見る(`tee` を挟むと終了コードが `tee` のものになり、失敗が
/// 成功に見えた、という 2026-11-12 の実測の再発を、組み込みの記録にして避ける)。指示文(文体規約の全文を含む)は
/// 書かず、長さと SHA-256 だけを残す。依頼文と応答には、文書の本文(コード・URL は伏せ字)が入る。
fn write_trace(dir: &Path, t: &Trace) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let rec = json!({
        "ts_unix": now.as_secs(),
        "model": t.req.model,
        "thinking_level": t.req.thinking_level,
        "timeout_secs": t.req.timeout.as_secs(),
        "outcome": t.outcome,
        "exit_code": t.exit_code,
        "system_chars": t.req.system.chars().count(),
        "system_sha256": Sha256::digest(t.req.system.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "user": t.req.user,
        "stdout": String::from_utf8_lossy(t.stdout),
        "stderr": String::from_utf8_lossy(t.stderr),
    });
    let name = format!(
        "{}-{}-{}.json",
        now.as_millis(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(name))
    {
        let _ = f.write_all(rec.to_string().as_bytes());
    }
}

/// 依頼の失敗の種類。再依頼してよいかを、理由の文字列でなく型で持つ(判定は [`classify_stderr`] の 1 か所)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 応答が時間内に返らなかった。同じモデルを待ち直しても同じになりやすいので、再依頼せず予備のモデルへ移る。
    Timeout,
    /// 混雑・利用上限(429・503・`high demand` など)。少し待てば通ることがあるので、間を置いて再依頼する。
    Busy,
    /// 無料枠の **1 日の** 上限(`requests per day limit exceeded`、クォータ ID の `PerDay`)。そのモデルは、次の再開
    /// (実測で `Please retry in 2h38m48s`)まで使えず、間を置いて再依頼しても通らないので、再依頼せず予備のモデルへ移る。
    /// 時間がたてば直る失敗なので、記録の `transient` には数える。
    DailyLimit,
    /// キーがない・`llm` がない・モデル名が違う、など。待っても直らないので、再依頼しない。
    Permanent,
}

/// 依頼の失敗。`reason` は人が読む短い理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmError {
    pub kind: FailureKind,
    pub reason: String,
}

impl LlmError {
    pub fn new(kind: FailureKind, reason: impl Into<String>) -> Self {
        LlmError {
            kind,
            reason: reason.into(),
        }
    }

    pub fn permanent(reason: impl Into<String>) -> Self {
        Self::new(FailureKind::Permanent, reason)
    }

    /// 混雑・時間切れのような、時間がたてば直り得る失敗か(記録の `transient` の印になる)。
    pub fn is_transient(&self) -> bool {
        self.kind != FailureKind::Permanent
    }
}

/// 送り先への 1 回の依頼。
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub model: &'a str,
    /// llm-gemini の `-o thinking_level`。`None` なら渡さない。
    pub thinking_level: Option<&'a str>,
    pub system: &'a str,
    pub user: &'a str,
    pub timeout: Duration,
}

/// 依頼の送り先。テストでは差し替える。段落の束を並列に送るので、`Sync` が必要。
pub trait Backend: Sync {
    fn complete(&self, req: &Request) -> Result<String, LlmError>;
}

/// `llm prompt -m <model> -s <system> [-o thinking_level <level>] --no-stream -n -d :memory:` に、
/// 標準入力で依頼文を渡す。
/// `-d :memory:` は、履歴のデータベースをファイルでなくメモリ上に置く。`llm prompt` は `-n` でも、
/// 判定より前に履歴のデータベース(既定は llm のユーザーディレクトリの `logs.db`)を必ず開くので、
/// そのディレクトリに書き込めない環境(Codex から実行したとき。2026-11-15)では
/// `sqlite3.OperationalError: unable to open database file` で失敗する(llm 0.32 の `cli.py:769-772`)。
/// 履歴は `-n` で残さないので、ファイルは不要。
/// 実行ファイルは環境変数 `JA_POLISH_LLM_BIN` で差し替えられる(既定は PATH の `llm`)。
pub struct LlmCli;

impl Backend for LlmCli {
    fn complete(&self, req: &Request) -> Result<String, LlmError> {
        let Request {
            model,
            thinking_level,
            system,
            user,
            timeout,
        } = *req;
        let bin = std::env::var("JA_POLISH_LLM_BIN").unwrap_or_else(|_| "llm".to_string());
        let mut cmd = Command::new(&bin);
        cmd.args([
            "prompt",
            "-m",
            model,
            "-s",
            system,
            "--no-stream",
            "-n",
            "-d",
            ":memory:",
        ]);
        if let Some(level) = thinking_level {
            cmd.args(["-o", "thinking_level", level]);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_group(&mut cmd).map_err(|e| {
            LlmError::permanent(if e.kind() == std::io::ErrorKind::NotFound {
                format!("{bin} が見つかりません")
            } else {
                format!("{bin} を起動できません: {e}")
            })
        })?;

        let mut stdin = child.stdin.take().expect("piped stdin");
        let data = user.as_bytes().to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
        let mut out_pipe = child.stdout.take().expect("piped stdout");
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out_pipe.read_to_end(&mut buf);
            buf
        });
        let mut err_pipe = child.stderr.take().expect("piped stderr");
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf);
            buf
        });

        let status = wait_with_timeout(&mut child, timeout);
        let out = reader.join().unwrap_or_default();
        let err = err_reader.join().unwrap_or_default();
        let _ = writer.join();

        if let Some(dir) = std::env::var_os(TRACE_ENV).filter(|d| !d.is_empty()) {
            let (outcome, exit_code) = match status {
                None => ("timeout", None),
                Some(st) if st.success() => ("ok", st.code()),
                Some(st) => ("failed", st.code()),
            };
            write_trace(
                Path::new(&dir),
                &Trace {
                    req,
                    stdout: &out,
                    stderr: &err,
                    outcome,
                    exit_code,
                },
            );
        }

        match status {
            None => Err(LlmError::new(
                FailureKind::Timeout,
                format!("{} 秒以内に応答がありません", timeout.as_secs()),
            )),
            Some(st) if st.success() => Ok(String::from_utf8_lossy(&out).into_owned()),
            Some(st) => Err(classify_stderr(&String::from_utf8_lossy(&err), st.code())),
        }
    }
}

/// 混雑・利用上限・通信の一時的な不調を表す語。`llm-gemini` は Google の応答の本文
/// (`This model is currently experiencing high demand`・`RESOURCE_EXHAUSTED`・`UNAVAILABLE`)と
/// HTTP の状態をそのまま標準エラーに出す。キーの未設定(`No key found`)や不明なモデル名は含まない。
fn busy_re() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(
            r"(?i)high demand|overloaded|resource_exhausted|unavailable|rate.?limit|quota|too many requests|temporar(?:y|ily)|timed? ?out|connect(ion)? ?(error|refused|reset)|\b(429|500|502|503|504)\b",
        )
        .expect("valid regex")
    })
}

/// 無料枠の **1 日の** 上限を表す語。実測(2026-11-15、`docs/agents/ja-polish.md`「モデルの選択」)の標準エラーは
/// `Quota exceeded for metric: …generate_content_free_tier_requests, limit: 20, model: …, description: Generate content
/// requests per day limit exceeded on Free Tier. … Please retry in 2h38m48s`。Google のクォータ ID(`quotaId`)の
/// `GenerateRequestsPerDayPerProjectPerModel-FreeTier` も `PerDay` を含む。毎分の上限(`PerMinute`)は含まない。
fn daily_limit_re() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r"(?i)per[ _-]?day").expect("valid regex"))
}

/// 標準エラー出力から、失敗の種類と理由を決める。種類の判定は標準エラーの先頭 2000 字だけを見る
/// (Python のトレースバックの深い所にたまたま入った語で、恒久的な失敗を一時的と読まないため)。
/// 1 日の上限は、混雑と同じ語(`quota`・`429`)も含むので、先に見分ける。
pub fn classify_stderr(stderr: &str, code: Option<i32>) -> LlmError {
    let head: String = stderr.chars().take(2000).collect();
    let kind = if daily_limit_re().is_match(&head) && busy_re().is_match(&head) {
        FailureKind::DailyLimit
    } else if busy_re().is_match(&head) {
        FailureKind::Busy
    } else {
        FailureKind::Permanent
    };
    LlmError::new(kind, failure_reason(stderr, code))
}

/// 標準エラー出力の、理由を表す 1 行(長ければ切る)。通常は先頭の意味のある行。Python の
/// トレースバック(`Traceback (most recent call last):` で始まる)のときは、先頭が `File "…", line N`
/// の行になって理由が読めないので、例外を表す最後の行を使う。
fn failure_reason(stderr: &str, code: Option<i32>) -> String {
    let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = if stderr.lines().any(|l| l.trim().starts_with("Traceback")) {
        lines.next_back().unwrap_or("")
    } else {
        lines.next().unwrap_or("")
    };
    let line: String = line.chars().take(120).collect();
    match (line.is_empty(), code) {
        (true, Some(c)) => format!("llm が終了コード {c} で失敗しました"),
        (true, None) => "llm が異常終了しました".to_string(),
        (false, _) => format!("llm が失敗しました: {line}"),
    }
}

/// 書き直す段落 1 つ分の依頼。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// 直前の段落(伏せ字は `⟦…⟧`)。なければ空。
    pub before: String,
    /// 書き直す本文(伏せ字つき)。
    pub text: String,
    /// 直後の段落。なければ空。
    pub after: String,
}

/// 指示文。`style` は `writing-style-hub` が指す `docs/style/writing.md` の全文。
pub fn system_prompt(style: &str) -> String {
    format!(
        "あなたは日本語の校閲者です。入力は <para n=\"番号\"> の列で、各 <para> に <before>(直前の段落)・<text>(書き直す対象)・<after>(直後の段落)が入っています。\n\
\n\
やること:\n\
- <text> だけを、自然で読みやすい日本語に書き直す。<before> と <after> は文体を合わせるための参考で、出力に含めない。\n\
- 書き直す前に、<text> の文を 1 つずつ、次の観点で点検する。どれかに当たる文は直す。\n\
  1. 文法: 助詞・活用・係り受けの誤り。主語と述語のねじれ。同じ語の重複。\n\
  2. 語の選び方: 直訳調(「〜することができる」「〜において」「〜に対して」の多用、主語の過剰な明示、受け身の連続)。口語・俗語・比喩的な動詞(「飛ばす」「吐く」「落とす」など)を、意味の合う文章語へ。\n\
  3. 読みやすさ: 一文に詰め込んだ文は分ける。名詞や「の」の連続はほどく。読点の過不足。\n\
  4. 表記: 文体規約にある表記の規則(仮名にする語、数字の書き方など)に従う。\n\
- どの観点にも当たらないときだけ、そのまま返す。「直す所が見つからない」と、点検しないまま答えない。\n\
- 点検で当たらない語は、言い換えない。用語・固有の呼び名・略語は、入力のほかの箇所や参考と同じ語を保ち、同義語に置き換えない(好みで語を替えるのは、直しではなく改変)。\n\
- 意味・事実・数値・固有名詞・断定か推測かの強さを変えない。情報を足さない、省かない。\n\
- ⟦P数字⟧ という形の記号は、コードや URL などを伏せたもの。一字一句そのまま、同じ個数だけ残す。⟦…⟧ は参考の中の伏せ字で、出力に書かない。\n\
- 行頭の記法(-、1.、>、|)とインデントは変えない。改行の位置はなるべく保つ。\n\
- 文体(常体の「だ・である」か、敬体の「です・ます」か)は、<before> と <after> に合わせる。参考がなければ入力の文体を保つ。\n\
\n\
出力の形式: 入力と同じ番号の <para n=\"番号\">書き直した本文</para> を、入力と同じ順に並べる。前置き・解説・コードブロックの囲みは書かない。\n\
\n\
読み手への配慮:\n\
- コードや内部設計で使っている語・略語は、入力や参考から見たままの語が分かるときだけ言い換える。分からないときはそのまま残す(推測で意味を足さない)。\n\
\n\
書き直しの基準(文体規約):\n\
\n\
{style}\n"
    )
}

/// 依頼文。
pub fn user_message(items: &[Item]) -> String {
    let mut s = String::new();
    for (i, it) in items.iter().enumerate() {
        s.push_str(&format!("<para n=\"{}\">\n", i + 1));
        if !it.before.is_empty() {
            s.push_str(&format!("<before>\n{}\n</before>\n", it.before));
        }
        s.push_str(&format!("<text>\n{}\n</text>\n", it.text));
        if !it.after.is_empty() {
            s.push_str(&format!("<after>\n{}\n</after>\n", it.after));
        }
        s.push_str("</para>\n");
    }
    s
}

fn para_re() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(r#"(?s)<para n="([0-9]+)">\r?\n?(.*?)\r?\n?</para>"#).expect("valid regex")
    })
}

/// `<para>` の内容全体が `<text>…</text>` の囲みなら、囲みを外した本文を返す。依頼文は `<text>` で本文を
/// 囲んで送るので、応答の書式(`<para>` だけ)を守らずに、依頼の囲みごと返すモデルがある
/// (予備のモデルで起きたと見られる。2026-11-13・11-14 に、全段落が「応答に依頼の書式が混ざっています」で
/// 素通しになった)。`<before>`・`<after>`(参考の段落)が混ざる応答は、本文を取り違えうるので外さない。
fn unwrap_text(s: &str) -> &str {
    let t = s.trim_matches(['\n', '\r']);
    match t
        .strip_prefix("<text>")
        .and_then(|r| r.strip_suffix("</text>"))
    {
        Some(inner)
            if !["<text>", "</text>", "<before>", "<after>"]
                .iter()
                .any(|tag| inner.contains(tag)) =>
        {
            inner.trim_matches(['\n', '\r'])
        }
        _ => s,
    }
}

/// 応答から `<para n="K">…</para>` を取り出す。番号(1 始まり)→ 本文。同じ番号が複数あれば
/// 最初のもの。前置きやコードブロックの囲みがあっても読める。`<para>` の中の `<text>` の囲みは外す
/// (非公開の `unwrap_text`)。
pub fn parse_response(resp: &str) -> HashMap<usize, String> {
    let mut map = HashMap::new();
    for c in para_re().captures_iter(resp) {
        if let Ok(n) = c[1].parse::<usize>() {
            map.entry(n)
                .or_insert_with(|| unwrap_text(&c[2]).to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_message_numbers_from_one_and_omits_empty_context() {
        let m = user_message(&[
            Item {
                before: String::new(),
                text: "本文A".into(),
                after: "次".into(),
            },
            Item {
                before: "前".into(),
                text: "本文B".into(),
                after: String::new(),
            },
        ]);
        assert!(
            m.contains("<para n=\"1\">\n<text>\n本文A\n</text>\n<after>\n次\n</after>\n</para>")
        );
        assert!(
            m.contains("<para n=\"2\">\n<before>\n前\n</before>\n<text>\n本文B\n</text>\n</para>")
        );
    }

    #[test]
    fn parse_response_reads_through_noise() {
        let resp = "了解しました。\n```xml\n<para n=\"1\">\n一つ目。\n二行目。\n</para>\n<para n=\"2\">二つ目</para>\n```\n";
        let map = parse_response(resp);
        assert_eq!(map.len(), 2);
        assert_eq!(map[&1], "一つ目。\n二行目。");
        assert_eq!(map[&2], "二つ目");
        assert!(parse_response("何も無い").is_empty());
    }

    #[test]
    fn parse_response_unwraps_a_text_tag_around_the_whole_content() {
        let resp = "<para n=\"1\">\n<text>\n一つ目。\n二行目。\n</text>\n</para>\n<para n=\"2\"><text>二つ目</text></para>";
        let map = parse_response(resp);
        assert_eq!(map[&1], "一つ目。\n二行目。");
        assert_eq!(map[&2], "二つ目");
    }

    #[test]
    fn parse_response_keeps_a_text_tag_it_cannot_unwrap_safely() {
        // 参考の段落(<before>・<after>)が混ざる、または囲みが入れ子・途中にあるものは、外さない
        // (本文を取り違え得る)。照合(verify)が書式の混入として除外する。
        for src in [
            "<para n=\"1\">\n<before>\n前\n</before>\n<text>\n本文\n</text>\n</para>",
            "<para n=\"1\">\n<text>\n<text>\n本文\n</text>\n</text>\n</para>",
            "<para n=\"1\">前置き\n<text>\n本文\n</text>\n</para>",
        ] {
            let body = &parse_response(src)[&1];
            assert!(body.contains("<text>"), "{body}");
        }
    }

    #[test]
    fn write_trace_writes_one_private_json_per_request_without_the_system_prompt() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let trace_dir = dir.path().join("nested").join("trace");
        let req = Request {
            model: "m1",
            thinking_level: Some("low"),
            system: "秘密の文体規約の全文",
            user: "依頼文の本文",
            timeout: Duration::from_secs(45),
        };
        for outcome in ["ok", "failed"] {
            write_trace(
                &trace_dir,
                &Trace {
                    req: &req,
                    stdout: "応答".as_bytes(),
                    stderr: b"Error: quota",
                    outcome,
                    exit_code: Some(1),
                },
            );
        }
        let mut files: Vec<_> = std::fs::read_dir(&trace_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 2, "1 依頼 1 ファイル(名前が重ならない)");
        files.sort();
        let meta = std::fs::metadata(&files[0]).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let text = std::fs::read_to_string(&files[0]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["model"], "m1");
        assert_eq!(v["thinking_level"], "low");
        assert_eq!(v["user"], "依頼文の本文");
        assert_eq!(v["stdout"], "応答");
        assert_eq!(v["stderr"], "Error: quota");
        assert_eq!(v["exit_code"], 1);
        assert_eq!(v["system_chars"], 10);
        assert!(!text.contains("秘密の文体規約"), "指示文は書かない");
        assert_eq!(v["system_sha256"].as_str().unwrap().len(), 64);
    }

    #[test]
    fn system_prompt_embeds_the_style_guide() {
        let p = system_prompt("# 規約\nR1. 常体で書く");
        assert!(p.contains("R1. 常体で書く"));
        assert!(p.contains("⟦P数字⟧"));
    }

    #[test]
    fn system_prompt_asks_for_a_checklist_pass_and_forbids_synonym_swaps() {
        let p = system_prompt("# 規約");
        // 「直す必要の無い段落は、そのまま返す」の一言では、軽量なモデルが何も直さずに返す(2026-11-27、D17)。
        // 観点の点検を先に求め、どれにも当たらないときだけ、そのまま返させる。
        for aspect in ["文法", "語の選び方", "読みやすさ", "表記"] {
            assert!(p.contains(aspect), "観点 {aspect} がない");
        }
        assert!(
            p.contains("どの観点にも当たらないときだけ、そのまま返す"),
            "{p}"
        );
        // 観点を強めると、同義語への置き換え(機体→マシンなど。bench の WATCHED_SWAPS)が増えうるので、禁じる。
        assert!(p.contains("同義語に置き換えない"), "{p}");
        // 意味を守る規則と、伏せ字の規則は残す。
        assert!(p.contains("意味・事実・数値・固有名詞"));
        assert!(p.contains("一字一句そのまま"));
    }

    #[test]
    fn classify_separates_busy_from_permanent_failures() {
        let busy = [
            "Error: This model is currently experiencing high demand. Spikes in demand are usually temporary.",
            "Error: 429 RESOURCE_EXHAUSTED: quota exceeded",
            "Error: 503 UNAVAILABLE",
            "httpx.ConnectError: [Errno -3] Temporary failure in name resolution",
            "httpx.ReadTimeout: timed out",
        ];
        for s in busy {
            let e = classify_stderr(s, Some(1));
            assert_eq!(e.kind, FailureKind::Busy, "{s}");
            assert!(e.is_transient());
        }
        let permanent = [
            "Error: No key found - add one using 'llm keys set gemini' or set the LLM_GEMINI_KEY environment variable",
            "Error: 'gemini-9' is not a known model",
            "Error: Unknown option: thinking_level",
        ];
        for s in permanent {
            let e = classify_stderr(s, Some(1));
            assert_eq!(e.kind, FailureKind::Permanent, "{s}");
            assert!(!e.is_transient());
        }
    }

    #[test]
    fn classify_separates_the_daily_limit_from_other_quota_errors() {
        // 実測(2026-11-15)の標準エラー。毎分の上限や、ただの混雑は、これまでどおり Busy。
        let daily = [
            "Error: You exceeded your current quota. Quota exceeded for metric: generativelanguage.googleapis.com/generate_content_free_tier_requests, limit: 20, model: gemini-3.6-flash, description: Generate content requests per day limit exceeded on Free Tier. Please retry in 2h38m48s",
            "Error: 429 RESOURCE_EXHAUSTED quotaId: GenerateRequestsPerDayPerProjectPerModel-FreeTier",
        ];
        for s in daily {
            let e = classify_stderr(s, Some(1));
            assert_eq!(e.kind, FailureKind::DailyLimit, "{s}");
            assert!(
                e.is_transient(),
                "1 日の上限も、時間がたてば直る失敗に数える"
            );
        }
        let per_minute =
            "Error: 429 RESOURCE_EXHAUSTED quotaId: GenerateRequestsPerMinutePerProjectPerModel-FreeTier";
        assert_eq!(classify_stderr(per_minute, Some(1)).kind, FailureKind::Busy);
        // 上限の語がない失敗(キーの未設定など)に、`per day` が文脈で出ても、Permanent のまま。
        let key = "Error: No key found - set it. (rate: 3 per day of use is typical)";
        assert_eq!(classify_stderr(key, Some(1)).kind, FailureKind::Permanent);
    }

    #[test]
    fn classify_ignores_words_deep_in_a_traceback() {
        let deep = format!(
            "Error: bad option\n{}\n  timed out in unrelated frame",
            "x".repeat(2500)
        );
        assert_eq!(classify_stderr(&deep, Some(1)).kind, FailureKind::Permanent);
    }

    #[test]
    fn failure_reason_prefers_first_stderr_line() {
        assert_eq!(
            failure_reason(
                "\n  Error: No key found - add one with `llm keys set gemini`\nmore",
                Some(1)
            ),
            "llm が失敗しました: Error: No key found - add one with `llm keys set gemini`"
        );
        assert_eq!(
            failure_reason("", Some(2)),
            "llm が終了コード 2 で失敗しました"
        );
    }

    #[test]
    fn failure_reason_uses_the_exception_line_of_a_traceback() {
        let tb = "Traceback (most recent call last):\n  File \"/nix/store/x/bin/.llm-wrapped\", line 9, in <module>\n    sys.exit(cli())\nPermissionError: [Errno 13] Permission denied: '/x/keys.json'\n";
        assert_eq!(
            failure_reason(tb, Some(1)),
            "llm が失敗しました: PermissionError: [Errno 13] Permission denied: '/x/keys.json'"
        );
    }
}
