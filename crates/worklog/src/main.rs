//! worklog の CLI と SessionStart hook(docs/agents/worklog.md)。
//!
//! ```text
//! worklog add <kind> <text...> [--ref N] [--repo owner/repo]
//! worklog list [--since YYYY-MM-DD] [--until YYYY-MM-DD] [--repo owner/repo] [--kind k[,k]]
//! worklog mail open|check|sweep [--today YYYY-MM-DD] [--dry-run]|restore <鍵>|forget <鍵>
//! worklog add slot done|drop <鍵>
//! worklog slot closed [--json]|check
//! worklog offer begin|plan|record|recover|abort|show|list …   # docs/agents/slot-offer.md
//! worklog session-start [--agent claude|codex|copilot]   # SessionStart hook。vault を宣言していない機体では無音
//! ```
//!
//! `WORKLOG_NOW`(unix 秒)はテスト用に今の時刻を固定する。`WORKLOG_STATE_DIR` は終端の控えの置き場
//! (既定 `~/.local/state/claude/worklog`)。`WORKLOG_OFFER_DIR` は `offer` のジャーナルの置き場
//! (既定 `~/.local/state/claude/slot-offer`)。

use agent_session::entry::{parse_call, Spec};
use agent_session::{Agent, HookEvent, Reply};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};
use worklog::mail::{self, Actor, Ledger, Vocabulary};
use worklog::offer;
use worklog::slot::{self, SlotVocabulary};
use worklog::{
    add, build_context, format_date, jst_parts, list, parse_date, select_recent, Added, Kind,
    Reference, Vault, MAIL_CHANNELS, MAIL_SUMMARY_MAX_CHARS, SESSION_MAX_LINES, VAULT, WINDOW_DAYS,
};

fn usage() -> String {
    format!(
        "usage:\n  worklog add <kind> <text...> [--ref N] [--repo owner/repo]\n  \
         worklog list [--since YYYY-MM-DD] [--until YYYY-MM-DD] [--repo owner/repo] [--kind k[,k]]\n  \
         worklog mail open|check\n  worklog mail sweep [--today YYYY-MM-DD] [--dry-run]\n  \
         worklog mail restore <鍵>|forget <鍵>\n  \
         worklog mail snapshot <鍵> --body-file <ファイル>   (下書きの本文の写しを保存する)\n  \
         worklog mail diff <鍵> --sent-file <ファイル>   (写しと送った版の差。差がなければ何も出さない)\n  \
         worklog mail snapshot-forget <鍵>\n  \
         worklog add slot done|drop <鍵>   (出来事: {})\n  \
         worklog slot closed [--json]\n  worklog slot check\n  \
         worklog offer begin|plan|record|recover|abort|show|list   (引数なしの `worklog offer` で形を出す)\n  \
         worklog session-start [--agent claude|codex|copilot]\nkind: {} (list では memo も)\n\
         mail の本文: '<{}>: <要旨(結論だけ・{}字まで)> [<{}>:<スレッド>/<受信> [due:YYYY-MM-DD]]'\
         (媒体 none は '[none]'、move は to:<owner/repo#N|cal:YYYY-MM-DD|mail:<鍵>> が必要。\
         受信は gmail ならメッセージ ID、それ以外は YYYYMMDDTHHMM)",
        SlotVocabulary::get().event_names(),
        Kind::names(),
        Vocabulary::get().event_names(),
        MAIL_SUMMARY_MAX_CHARS,
        MAIL_CHANNELS.join("|")
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("add") => add_cmd(&args[1..]).map(|()| ExitCode::SUCCESS),
        Some("list") => list_cmd(&args[1..]).map(|()| ExitCode::SUCCESS),
        Some("mail") => mail_cmd(&args[1..]),
        Some("slot") => slot_cmd(&args[1..]),
        Some("offer") => offer_cmd(&args[1..]).map(|()| ExitCode::SUCCESS),
        Some("session-start") => session_arg(&args[1..])
            .map(session_start)
            .map(|()| ExitCode::SUCCESS),
        _ => Err(usage()),
    };
    match result {
        Ok(code) => code,
        Err(m) => {
            eprintln!("worklog: {m}");
            ExitCode::from(2)
        }
    }
}

fn now_unix() -> u64 {
    std::env::var("WORKLOG_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        })
}

fn open_vault() -> Result<Vault, String> {
    let getenv = |k: &str| std::env::var(k).ok();
    let root = hub_resolve::resolve(&VAULT, &getenv).map_err(|m| m.trim_end().to_string())?;
    Vault::open(Path::new(&root))
}

/// 作業ディレクトリの GitHub の `owner/repo`。git の外・GitHub 以外の remote では `None`。
fn cwd_repo() -> Option<String> {
    git_repository::origin_nwo(&std::env::current_dir().ok()?)
}

/// `--flag value` の value を取る。
fn value<'a>(it: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<&'a str, String> {
    it.next()
        .map(String::as_str)
        .ok_or_else(|| format!("{flag} に値が必要"))
}

fn parse_repo(s: &str) -> Result<String, String> {
    match Reference::parse(s) {
        Some(Reference { repo, number: None }) => Ok(repo),
        _ => Err(format!("--repo は owner/repo の形: '{s}'")),
    }
}

/// 本文の語に、オプションの綴り(`--ref`・`--repo`・`--ref=…`・`--repo=…`)があれば、その語。
/// 本文の末尾に `--ref 849` と書くと、番号が付かず、本文の一部としてそのまま記録される(追記のみの決まりで、
/// 直すには訂正の行が必要。F74)。本文に書く言及は、`` `--ref` `` のようにバッククォートで囲む(語が `--ref` と一致しなくなる)。
fn option_spelling(text: &str) -> Option<&str> {
    text.split_whitespace().find(|w| {
        matches!(*w, "--ref" | "--repo") || w.starts_with("--ref=") || w.starts_with("--repo=")
    })
}

fn add_cmd(args: &[String]) -> Result<(), String> {
    let kind_s = args.first().ok_or_else(usage)?;
    let kind = Kind::parse(kind_s).ok_or_else(|| {
        format!(
            "kind が閉語彙の外: '{kind_s}'(使えるのは: {})",
            Kind::names()
        )
    })?;
    if kind == Kind::Slot {
        return add_slot_cmd(&args[1..]);
    }
    let (mut text, mut number, mut repo) = (Vec::new(), None, None);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ref" => {
                let v = value(&mut it, "--ref")?;
                // `NonZeroU64` で、0 を型で受け付けない。`--ref 0` は、存在しない `<repo>#0` を作業ログに付けた(F47)。
                number = Some(
                    v.trim_start_matches('#')
                        .parse::<std::num::NonZeroU64>()
                        .map_err(|_| format!("--ref は 1 以上の Issue・PR の番号: '{v}'"))?
                        .get(),
                );
            }
            "--repo" => repo = Some(parse_repo(value(&mut it, "--repo")?)?),
            other => {
                if let Some(w) = option_spelling(other) {
                    return Err(format!(
                        "本文に、オプションの綴り '{w}' が入っている。番号・リポジトリは、本文の外のオプション(`--ref N`・`--repo owner/repo`)で渡す。\
本文でオプションに言及するときは、`{w}` のようにバッククォートで囲む"
                    ));
                }
                text.push(other)
            }
        }
    }
    // mail の出典は本文の印で、リポジトリには結びつかない(作業ディレクトリから参照を付けない)。
    // 状態の検査(畳み込み・終端の控え)は mail::add_mail が担う。
    if kind == Kind::Mail {
        if repo.is_some() || number.is_some() {
            return Err("mail には owner/repo の参照を付けない(出典は本文の印)".into());
        }
        let vault = open_vault()?;
        let (days, time) = jst_parts(now_unix());
        let ledger = Ledger::from_env()?;
        let r = mail::add_mail(&vault, &ledger, days, &time, &text.join(" "), Actor::Agent)?;
        for old in &r.superseded {
            println!("同じスレッドの古い項目を移した: {old}");
        }
        match (r.duplicate, r.path) {
            (true, p) => println!(
                "既に記録済み: {}",
                p.map_or("同じ出来事は畳み込み済み".to_string(), |p| p
                    .display()
                    .to_string())
            ),
            (false, p) => println!(
                "追記した: {}",
                p.map_or(String::new(), |p| p.display().to_string())
            ),
        }
        if let Some((state, summary)) = &r.kept {
            println!(
                "注意: 書かなかった。この項目は {state} で、記録済みの要旨「{summary}」は更新されない(語彙に、開いている\
項目の要旨を直す出来事がない)。報告には、台帳の要旨でなく、今の状況を書く"
            );
        }
        return Ok(());
    }
    let repo = repo.or_else(cwd_repo);
    if number.is_some() && repo.is_none() {
        return Err(
            "--ref には owner/repo が必要。git の外では --repo owner/repo を渡す".to_string(),
        );
    }
    let reference = repo.map(|repo| Reference { repo, number });

    let vault = open_vault()?;
    let (days, time) = jst_parts(now_unix());
    match add(&vault, days, &time, kind, &text.join(" "), reference)? {
        Added::Appended(p) => println!("追記した: {}", p.display()),
        Added::Duplicate(p) => println!("既に記録済み: {}", p.display()),
    }
    Ok(())
}

/// `add slot <出来事> <鍵>`。本文は正規の形に組み立てて `slot::add_slot` に渡す(状態の検査はそこ)。
fn add_slot_cmd(args: &[String]) -> Result<(), String> {
    if let Some(flag) = args.iter().find(|a| a.starts_with("--")) {
        return Err(format!(
            "slot に {flag} は付けない(時間枠・Issue・参照は予定データが持つ)。形は `worklog add slot <出来事> <鍵>`"
        ));
    }
    let [event, key] = args else {
        return Err(format!(
            "slot は `<出来事> <鍵>` の 2 つが必要(出来事: {})",
            SlotVocabulary::get().event_names()
        ));
    };
    let line = slot::parse_slot(&format!("{event}: {key}"))?;
    let vault = open_vault()?;
    let (days, time) = jst_parts(now_unix());
    let r = slot::add_slot(&vault, days, &time, &slot::format_slot(&line))?;
    if r.duplicate {
        println!("既に記録済み: {}", r.path.display());
    } else {
        println!("追記した: {}", r.path.display());
    }
    Ok(())
}

/// `slot closed|check`。`check` は食い違いがあれば exit 1。
fn slot_cmd(args: &[String]) -> Result<ExitCode, String> {
    let sub = args.first().map(String::as_str).ok_or_else(usage)?;
    if !matches!(sub, "closed" | "check") {
        return Err(usage());
    }
    let mut json = false;
    for a in &args[1..] {
        match (sub, a.as_str()) {
            ("closed", "--json") => json = true,
            _ => return Err(usage()),
        }
    }
    let vault = open_vault()?;
    let (until, _) = jst_parts(now_unix());
    let (_, folded) = slot::load(&vault, until)?;
    match sub {
        "closed" => {
            if json {
                let a: Vec<_> = folded.closed.iter().map(|c| c.to_json()).collect();
                println!("{}", serde_json::Value::Array(a));
            } else {
                for c in &folded.closed {
                    println!("{}", c.tsv());
                }
            }
        }
        "check" => {
            for d in &folded.discrepancies {
                println!("食い違い\t{}\t{}", d.key, d.message);
            }
            if !folded.discrepancies.is_empty() {
                return Ok(ExitCode::from(1));
            }
        }
        _ => return Err(usage()),
    }
    Ok(ExitCode::SUCCESS)
}

/// `offer begin|plan|record|recover|abort|show|list`。カレンダーと送信には触れない(計画を出すだけ)。
fn offer_cmd(args: &[String]) -> Result<(), String> {
    let store = offer::Store::from_env()?;
    let out = offer::cli(args, &store)?;
    if !out.is_empty() {
        println!("{out}");
    }
    Ok(())
}

/// `mail open|check|sweep|restore|forget`。`check` は食い違いがあれば exit 1。
fn mail_cmd(args: &[String]) -> Result<ExitCode, String> {
    let sub = args.first().map(String::as_str).ok_or_else(usage)?;
    let rest = &args[1..];
    // 下書きの写しは、ノートを読まない。vault がない機体でも使える。
    if matches!(sub, "snapshot" | "diff" | "snapshot-forget") {
        return draft_cmd(sub, rest);
    }
    let vault = open_vault()?;
    let (today, time) = jst_parts(now_unix());
    let ledger = Ledger::from_env()?;
    match sub {
        "open" if rest.is_empty() => {
            let (_, folded) = mail::load(&vault, today)?;
            let entries = ledger.entries()?;
            let vanished = mail::deleted_terminals(&folded, &entries);
            let skip: BTreeSet<&str> = vanished.iter().map(|(k, _, _)| k.as_str()).collect();
            let v = Vocabulary::get();
            for i in folded.items.values().filter(|i| !v.is_terminal(&i.state)) {
                if skip.contains(i.key.as_str()) {
                    continue;
                }
                println!(
                    "{}\t{}\t{}日\t{}\t{}",
                    i.state,
                    i.key,
                    today - i.last_day,
                    i.due.map_or("-".to_string(), format_date),
                    i.summary
                );
            }
            for (key, was, now) in &vanished {
                println!("終端の行が消えた\t{key}\t控え: {was} / 今: {now}\t-\t`worklog mail restore` か `forget`");
            }
            Ok(ExitCode::SUCCESS)
        }
        "check" if rest.is_empty() => {
            let (_, folded) = mail::load(&vault, today)?;
            let vanished = mail::deleted_terminals(&folded, &ledger.entries()?);
            for d in &folded.discrepancies {
                println!("食い違い\t{}\t{}", d.key, d.message);
            }
            for (key, was, now) in &vanished {
                println!("食い違い\t{key}\t終端の行が消えた(控え: {was} / 今: {now})");
            }
            let n = folded.discrepancies.len() + vanished.len();
            Ok(if n == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
        "sweep" => {
            let (mut dry_run, mut day) = (false, today);
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--dry-run" => dry_run = true,
                    "--today" => {
                        let s = value(&mut it, "--today")?;
                        day = parse_date(s).ok_or_else(|| format!("--today が日付でない: {s}"))?;
                    }
                    _ => return Err(usage()),
                }
            }
            for a in mail::sweep(&vault, &ledger, day, &time, dry_run)? {
                println!("{}\t{}\t{}", a.event, a.key, a.text);
            }
            // 行は書かず、本人の手が必要そうな項目だけ知らせる(decide のあと、反映も move もないまま日をまたいだ未了)。
            for f in mail::flags(&vault, &ledger, day)? {
                println!("flag\t{}\t{}", f.key, f.message);
            }
            Ok(ExitCode::SUCCESS)
        }
        "restore" | "forget" if rest.len() == 1 => {
            let key = rest[0].as_str();
            let entries = ledger.entries()?;
            let entry = entries
                .get(key)
                .ok_or_else(|| format!("終端の控えにない鍵: {key}"))?;
            if sub == "forget" {
                ledger.forget(key)?;
                println!("控えから捨てた: {key}");
            } else {
                mail::add_mail(&vault, &ledger, today, &time, &entry.text, Actor::Machine)?;
                println!("終端の行を書き戻した: {key}");
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage()),
    }
}

/// `mail snapshot|diff|snapshot-forget`: 下書きの本文の写し(Git の外)を保存し、送った版との差を出す。
/// 鍵は、受けたメッセージの鍵(下書きのものでない。`docs/agents/mail-lifecycle.md`)。
fn draft_cmd(sub: &str, rest: &[String]) -> Result<ExitCode, String> {
    let ledger = Ledger::from_env()?;
    let key = rest.first().map(String::as_str).ok_or_else(usage)?;
    let mut it = rest[1..].iter();
    let mut file = None;
    while let Some(a) = it.next() {
        match (sub, a.as_str()) {
            ("snapshot", "--body-file") | ("diff", "--sent-file") => {
                file = Some(value(&mut it, a)?.to_string());
            }
            _ => return Err(usage()),
        }
    }
    let read =
        |path: &str| std::fs::read_to_string(path).map_err(|e| format!("{path} を読めない: {e}"));
    match sub {
        "snapshot" => {
            let body = read(&file.ok_or_else(usage)?)?;
            let path = ledger.save_draft(key, &body)?;
            println!("下書きの写しを保存した: {}", path.display());
        }
        "diff" => {
            let sent = read(&file.ok_or_else(usage)?)?;
            let draft = ledger
                .draft(key)?
                .ok_or_else(|| format!("下書きの写しがない鍵: {key}"))?;
            for line in mail::draft_diff(&draft, &sent) {
                println!("{line}");
            }
        }
        _ => {
            if !rest[1..].is_empty() {
                return Err(usage());
            }
            let gone = ledger.forget_draft(key)?;
            println!(
                "{}: {key}",
                if gone {
                    "下書きの写しを捨てた"
                } else {
                    "下書きの写しはなかった"
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn list_cmd(args: &[String]) -> Result<(), String> {
    let (mut since, mut until, mut repo, mut kinds) = (None, None, None, None::<Vec<String>>);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--since" => since = Some(value(&mut it, "--since")?),
            "--until" => until = Some(value(&mut it, "--until")?),
            "--repo" => repo = Some(parse_repo(value(&mut it, "--repo")?)?),
            "--kind" => {
                let names: Vec<String> = value(&mut it, "--kind")?
                    .split(',')
                    .map(str::to_string)
                    .collect();
                if let Some(bad) = names
                    .iter()
                    .find(|n| *n != "memo" && Kind::parse(n).is_none())
                {
                    return Err(format!(
                        "kind が閉語彙の外: '{bad}'(使えるのは: {}|memo)",
                        Kind::names()
                    ));
                }
                kinds = Some(names);
            }
            _ => return Err(usage()),
        }
    }
    let date =
        |s: &str, flag: &str| parse_date(s).ok_or_else(|| format!("{flag} が日付でない: {s}"));
    let until = match until {
        Some(s) => date(s, "--until")?,
        None => jst_parts(now_unix()).0,
    };
    let since = match since {
        Some(s) => date(s, "--since")?,
        None => until - (WINDOW_DAYS - 1),
    };
    let rows = list(&open_vault()?, since, until)?;
    for r in rows.iter().filter(|r| {
        repo.as_ref()
            .is_none_or(|x| r.entry.reference.as_ref().is_some_and(|y| &y.repo == x))
            && kinds
                .as_ref()
                .is_none_or(|k| k.iter().any(|n| n == r.entry.kind_label()))
    }) {
        println!("{}", r.tsv());
    }
    Ok(())
}

/// `session-start` の引数。`--agent` の解析は `agent_session::entry::parse_call` が持ち、出力の形
/// (Claude Code と Codex は入れ子、Copilot CLI は最上位の `additionalContext` だけ)は
/// `Reply::render` が持つ。
const SESSION_SPEC: Spec = Spec {
    name: "worklog",
    agents: &[Agent::Claude, Agent::Codex, Agent::Copilot],
    event: Some(HookEvent::SessionStart),
};

/// `session-start [--agent claude|codex|copilot]`。既定は `claude`。誤りは、他の部分と同じく
/// 使い方の誤り(終了コード 2)として返す。
fn session_arg(args: &[String]) -> Result<Agent, String> {
    let call = parse_call(&SESSION_SPEC, args)?;
    match call.rest.first() {
        Some(other) => Err(format!("session-start に未知の引数: '{other}'")),
        None => Ok(call.agent),
    }
}

/// SessionStart hook。常に exit 0。vault を宣言していない機体では何も出さない。
fn session_start(agent: Agent) {
    let getenv = |k: &str| std::env::var(k).ok();
    let declared = getenv(VAULT.env_var).is_some_and(|v| !v.is_empty())
        || hub_resolve::marker_path(&VAULT, &getenv).is_file();
    // 標準入力は読み切る(hook の作法)。cwd はそこから取る。
    let input = agent_session::input::read_stdin();
    if !declared {
        return;
    }
    let vault = match open_vault() {
        Ok(v) => v,
        // 宣言はあるのに使えない: 無音だと壊れた設定を隠すので 1 行だけ出す。
        Err(m) => {
            eprintln!("[worklog] {}", m.lines().next().unwrap_or(&m));
            return;
        }
    };
    let cwd: Option<PathBuf> = input
        .and_then(|i| i.project_dir())
        .or_else(|| std::env::current_dir().ok());
    let repo = cwd.and_then(|c| git_repository::origin_nwo(&c));
    let today = jst_parts(now_unix()).0;
    let rows = list(&vault, today - (WINDOW_DAYS - 1), today).unwrap_or_else(|m| {
        eprintln!("[worklog] {m}");
        Vec::new()
    });
    let recent = repo
        .as_deref()
        .map(|r| select_recent(&rows, r, SESSION_MAX_LINES))
        .unwrap_or_default();
    print!(
        "{}",
        Reply::context(build_context(repo.as_deref(), &recent))
            .render(agent, HookEvent::SessionStart)
    );
}
