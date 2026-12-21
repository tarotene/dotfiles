// daily-desk-reminder の hook 本体(SessionStart)。縮退はすべて exit 0
// (SessionStart は exit 2 でもブロックできない)。詳細は lib.rs と
// docs/agents/my-desk.md。
//
// `--today` を付けると、hook としては動かず、机の日付(ハブが宣言した区切りの時刻で数えた JST の日付)を
// 1 行出力して終わる。机の手順が、実施済みの印の名前を、この hook と同じ値から作るためのもの。

use agent_session::{Agent, HookEvent, Reply};
use daily_desk_reminder::{
    build_context, day_start_min, desk_date, interval_days, is_due, latest_date, state_dir,
    DEFAULT_DAY_START_MIN, INTERVAL_CONF,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// 机のハブ。未設定なら `Ok(None)`、ハブはあるのに手順が解決できないなら `Err`(理由の 1 行)。
fn resolve_hub() -> Result<Option<String>, String> {
    let getenv = |k: &str| std::env::var(k).ok();
    match hub_resolve::resolve_desk(&getenv) {
        Ok(hub) => Ok(Some(hub)),
        Err(hub_resolve::DeskError::Unset(_)) => Ok(None),
        Err(hub_resolve::DeskError::Broken(msg)) => Err(msg.trim_end().to_string()),
    }
}

/// ハブの宣言(`desk.toml`)の中身。ファイルが無ければ `None`。
fn read_conf(hub: &str) -> (std::path::PathBuf, Option<String>) {
    let path = std::path::Path::new(hub).join(INTERVAL_CONF);
    let text = std::fs::read_to_string(&path).ok();
    (path, text)
}

/// 日の区切り(分)。壊れた宣言は暦日として扱い、1 行だけ知らせる。`already` と同じ理由
/// (TOML として読めない、を間隔の側がもう知らせた)なら、重ねて出さない。
fn day_start(conf_path: &std::path::Path, conf: Option<&str>, already: Option<&str>) -> u32 {
    let (start, warning) = day_start_min(conf);
    if let Some(why) = warning.filter(|w| Some(w.as_str()) != already) {
        eprintln!(
            "[daily-desk-reminder] {}: {why}(区切りを 00:00 として扱う)",
            conf_path.display()
        );
    }
    start
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `--today`: 机の日付を 1 行出す。ハブが未設定・壊れているときは暦日(区切りの宣言を読めないため)。
fn print_today() {
    let start = match resolve_hub() {
        Ok(Some(hub)) => {
            let (path, conf) = read_conf(&hub);
            day_start(&path, conf.as_deref(), None)
        }
        Ok(None) => DEFAULT_DAY_START_MIN,
        Err(msg) => {
            eprintln!("[daily-desk-reminder] {msg}(区切りを 00:00 として扱う)");
            DEFAULT_DAY_START_MIN
        }
    };
    println!("{}", desk_date(now_unix(), start));
}

fn main() {
    if std::env::args().skip(1).any(|a| a == "--today") {
        print_today();
        return;
    }

    // 標準入力は使わないが、読み切って hook の作法に合わせる。
    let _ = agent_session::input::read_stdin();

    // 机の正本を持つリポジトリ(この機体の `desk-hub`)が
    // 未設定の機体では、何もしない。
    let hub = match resolve_hub() {
        Ok(Some(hub)) => hub,
        Ok(None) => return,
        // ハブはあるのに手順が解決できない: 無音だと壊れた設定を隠すので 1 行だけ出す。
        Err(msg) => {
            eprintln!("[daily-desk-reminder] {msg}");
            return;
        }
    };
    // 催促の間隔と日の区切りは、ハブが宣言する。宣言のファイルが無い机は毎日・暦日。
    // 壊れた宣言は毎日・暦日として扱い、1 行だけ知らせる。
    let (conf_path, conf) = read_conf(&hub);
    let (interval, warning) = interval_days(conf.as_deref());
    if let Some(why) = &warning {
        eprintln!(
            "[daily-desk-reminder] {}: {why}(間隔を 1 日として扱う)",
            conf_path.display()
        );
    }
    let start = day_start(&conf_path, conf.as_deref(), warning.as_deref());
    let Some(dir) = state_dir(
        std::env::var_os("DESK_STATE_DIR"),
        process_env::Xdg::State.resolve(),
    ) else {
        return;
    };
    let today = desk_date(now_unix(), start);
    if dir.join(&today).exists() {
        return;
    }
    let names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let last = latest_date(names.iter().map(String::as_str));
    if !is_due(&today, last.as_deref(), interval) {
        return;
    }
    print!(
        "{}",
        Reply::context(build_context(&today, last.as_deref(), start))
            .render(Agent::Claude, HookEvent::SessionStart)
    );
}
