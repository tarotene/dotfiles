//! `bg-watch <出力ファイル> --label <名前> [--expect <秒>] [--interval <秒>]`
//!
//! 背景に出した処理の出力ファイルを読み、`--interval`(既定 60 秒)ごとに 1 行を標準出力へ出す。
//! 出力ファイルの末尾に完了の行が付いたら、完了の 1 行を出して終了コード 0 で終わる。
//! `Monitor` に渡して使う(標準出力の 1 行が 1 通知になる)。設計は docs/agents/bg-watch.md。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use bg_watch::{done_line, exit_code, history_line, history_median, last_line, outlook, progress};
use bg_watch::{tick_line, Tick, PREFIX};

/// 出力ファイルの末尾から読む長さ。最新の行・進み具合・完了の行は、この中にある。
const TAIL_BYTES: u64 = 8192;

/// 完了の行を見に行く間隔の上限。完了してから監視が終わるまでの遅れになる。
const POLL: Duration = Duration::from_secs(2);

const USAGE: &str =
    "usage: bg-watch <出力ファイル> --label <名前> [--expect <秒>] [--interval <秒>]";

struct Args {
    file: PathBuf,
    label: String,
    expect: Option<u64>,
    interval: u64,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut file = None;
    let mut label = None;
    let mut expect = None;
    let mut interval = 60;
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} に値がありません"));
        let secs = |name: &str, v: String| {
            v.parse::<u64>()
                .map_err(|_| format!("{name} は秒の整数で指定します: {v}"))
        };
        match a.as_str() {
            "--label" => label = Some(value("--label")?),
            "--expect" => expect = Some(secs("--expect", value("--expect")?)?),
            "--interval" => interval = secs("--interval", value("--interval")?)?.max(1),
            _ if a.starts_with("--") => return Err(format!("知らない引数です: {a}")),
            _ if file.is_none() => file = Some(PathBuf::from(a)),
            _ => return Err(format!("出力ファイルは 1 つだけ指定します: {a}")),
        }
    }
    let file = file.ok_or("出力ファイルの指定がありません")?;
    let label = label.unwrap_or_else(|| {
        file.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    Ok(Args {
        file,
        label,
        expect,
        interval,
    })
}

/// 出力ファイルの長さと、末尾の文字列。
fn read_tail(path: &Path) -> std::io::Result<(u64, String)> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok((len, String::from_utf8_lossy(&buf).into_owned()))
}

/// 処理が始まってからの秒数。出力ファイルの作成時刻から数え、読めなければ 0(監視の開始から数える)。
fn already_elapsed(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.created())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map_or(0, |d| d.as_secs())
}

fn history_path() -> Option<PathBuf> {
    Some(
        process_env::Xdg::State
            .resolve()?
            .join("claude/bg-watch/durations.jsonl"),
    )
}

/// 正常に終わった処理の所要時間を、履歴に 1 行足す。書けなくても監視は失敗にしない。
fn record(label: &str, secs: u64) {
    let Some(path) = history_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{}", history_line(civil_time::now_unix(), label, secs));
    }
}

fn emit(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            emit(&format!("{PREFIX} {e}\n{USAGE}"));
            return ExitCode::from(2);
        }
    };
    if let Err(e) = read_tail(&args.file) {
        emit(&format!(
            "{PREFIX} {}: 出力ファイルを読めません({}): {e}",
            args.label,
            args.file.display()
        ));
        return ExitCode::from(2);
    }
    let history = history_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|h| history_median(&h, &args.label));

    let offset = already_elapsed(&args.file);
    let started = Instant::now();
    let elapsed = || offset + started.elapsed().as_secs();
    let poll = POLL.min(Duration::from_secs(args.interval));
    let mut next_tick = args.interval;
    let mut last_len = 0;
    let mut last_change = Instant::now();

    loop {
        std::thread::sleep(poll);
        // 読めなかった回は、次の回に読み直す(書き込みの途中・一時的な失敗で監視を止めない)。
        let Ok((len, tail)) = read_tail(&args.file) else {
            continue;
        };
        if len != last_len {
            last_len = len;
            last_change = Instant::now();
        }
        if let Some(code) = exit_code(&tail) {
            let secs = elapsed();
            emit(&done_line(&args.label, code, secs));
            if code == 0 {
                record(&args.label, secs);
            }
            return ExitCode::SUCCESS;
        }
        if started.elapsed().as_secs() < next_tick {
            continue;
        }
        next_tick += args.interval;
        let progress = progress(&tail);
        emit(&tick_line(&Tick {
            label: &args.label,
            elapsed: elapsed(),
            progress,
            outlook: outlook(elapsed(), progress, args.expect, history),
            now_unix: civil_time::now_unix(),
            silent_secs: last_change.elapsed().as_secs(),
            last_line: last_line(&tail),
        }));
    }
}
