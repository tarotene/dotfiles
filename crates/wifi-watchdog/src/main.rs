//! wifi-watchdog の入口。判定は lib.rs、ここは外部コマンドの実行・常駐のループ・記録だけを持つ。
//!
//! - `wifi-watchdog watch [--mode observe|auto]` — 常駐する(systemd の user service)。
//! - `wifi-watchdog refresh` — GUI の Wi-Fi のオフ/オンと同じ操作を行い、前後を記録する。
//! - `wifi-watchdog check` — 1 回だけ測って、結果を JSON で標準出力に出す。
//!
//! 外部コマンドは PATH から探す: `nmcli`・`ip`・`ping`・`journalctl` はシステム層(apt)のもの、
//! `iw`・`notify-send` は home-manager のラッパーが PATH の先頭に足す(home/modules/wifi-watchdog.nix)。
//! `ping` は特権なしの ICMP が無効な機体でファイルケーパビリティに頼るので、service に
//! `NoNewPrivileges` を付けない(docs/wifi-roaming.md)。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use wifi_watchdog::{
    decide, parse_default_route, parse_ping, parse_station_dump, roam_event, Action, Judge,
    Limiter, Mode, Sample, Thresholds, Verdict,
};

/// ふだんの測定の間隔。
const PERIOD: Duration = Duration::from_secs(60);
/// ローミングの直後に、細かく測る期間と間隔。
const WATCH_WINDOW: Duration = Duration::from_secs(180);
const WATCH_PERIOD: Duration = Duration::from_secs(10);
/// ローミングの記録を見てから最初に測るまで(再接続と DHCP の更新を待つ)。
const SETTLE: Duration = Duration::from_secs(20);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("watch") => {
            let mode = match args.iter().position(|a| a == "--mode") {
                Some(i) => match args.get(i + 1).and_then(|m| Mode::parse(m)) {
                    Some(mode) => mode,
                    None => return usage(),
                },
                None => Mode::Observe,
            };
            watch(mode);
            ExitCode::SUCCESS
        }
        Some("refresh") => match refresh("manual") {
            Some(_) => ExitCode::SUCCESS,
            None => ExitCode::FAILURE,
        },
        Some("check") => match wifi_route() {
            Some((dev, gw)) => {
                println!("{}", sample_json(&measure(&dev, &gw)));
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("wifi-watchdog: 既定経路が Wi-Fi ではない");
                ExitCode::from(2)
            }
        },
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: wifi-watchdog watch [--mode observe|auto] | refresh | check");
    ExitCode::from(64)
}

fn watch(mode: Mode) {
    let start = Instant::now();
    let mut judge = Judge::new(Thresholds::default());
    let mut refresh_limit = Limiter::for_refresh();
    let mut notify_limit = Limiter::for_notify();
    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || follow_kernel_log(tx));

    let mut window_until: Option<Instant> = None;
    let mut next = Instant::now();
    record(json!({"kind": "start", "mode": format!("{mode:?}").to_lowercase()}));
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(line) => {
                let Some((dev, _)) = wifi_route() else {
                    continue;
                };
                if let Some(event) = roam_event(&line, &dev) {
                    record(json!({"kind": "roam", "event": format!("{event:?}"), "line": line}));
                    window_until = Some(Instant::now() + WATCH_WINDOW);
                    next = next.min(Instant::now() + SETTLE);
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        let in_window = window_until.is_some_and(|t| Instant::now() < t);
        next = Instant::now() + if in_window { WATCH_PERIOD } else { PERIOD };

        let Some((dev, gw)) = wifi_route() else {
            judge.reset();
            continue;
        };
        let sample = measure(&dev, &gw);
        let verdict = judge.judge(&sample);
        let mut line = sample_json(&sample);
        line["kind"] = json!("sample");
        line["verdict"] = json!(verdict_name(&verdict));
        record(line);

        let Verdict::Degraded { reason } = verdict else {
            continue;
        };
        let now = start.elapsed();
        let action = decide(mode, &refresh_limit, &notify_limit, now);
        record(json!({"kind": "degraded", "reason": reason, "action": format!("{action:?}")}));
        match action {
            Action::Refresh => {
                refresh_limit.record(now);
                notify_limit.record(now);
                refresh("auto");
                judge.reset();
                window_until = None;
            }
            Action::Notify => {
                notify_limit.record(now);
                let why = match mode {
                    Mode::Observe => "観察モードなので、自動では直しません",
                    Mode::Auto => "自動のつなぎ直しが上限に達したので、今回は直しません",
                };
                notify(
                    "Wi-Fi の品質が落ちています",
                    &format!("{reason}。Super+Shift+W でつなぎ直せます({why})"),
                );
            }
            Action::RecordOnly => {}
        }
    }
}

/// `journalctl -k -f` の行を流す。journalctl が終わったら、何も送らずに終わる
/// (常駐のループは定期の測定だけで続く)。
fn follow_kernel_log(tx: mpsc::Sender<String>) {
    let Ok(mut child) = Command::new("journalctl")
        .args(["-k", "-f", "-n", "0", "-o", "cat"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        return;
    };
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if line.contains("for new auth to ") || line.contains("timed out") {
            let _ = tx.send(line);
        }
    }
    let _ = child.wait();
}

/// GUI と同じ操作(NetworkManager の Wi-Fi の無線をオフ → オン)。前後の測定を記録し、通知する。
fn refresh(trigger: &str) -> Option<()> {
    let before = wifi_route().map(|(dev, _)| station(&dev));
    if !nmcli(&["radio", "wifi", "off"]) {
        notify(
            "Wi-Fi のつなぎ直しに失敗しました",
            "nmcli radio wifi off が失敗しました",
        );
        return None;
    }
    thread::sleep(Duration::from_secs(2));
    if !nmcli(&["radio", "wifi", "on"]) {
        notify(
            "Wi-Fi のつなぎ直しに失敗しました",
            "nmcli radio wifi on が失敗しました。手動で Wi-Fi をオンにしてください",
        );
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(40);
    let route = loop {
        if let Some(route) = wifi_route() {
            break Some(route);
        }
        if Instant::now() > deadline {
            break None;
        }
        thread::sleep(Duration::from_secs(1));
    };
    let after = route.map(|(dev, gw)| {
        // 再接続の直後はレートが立ち上がっていないので、少し待ってから測る。
        thread::sleep(Duration::from_secs(5));
        measure(&dev, &gw)
    });
    record(json!({
        "kind": "refresh",
        "trigger": trigger,
        "before": before.as_ref().map(sample_json),
        "after": after.as_ref().map(sample_json),
    }));
    let summary = format!(
        "前: {} / 後: {}",
        describe(before.as_ref()),
        describe(after.as_ref())
    );
    println!("{summary}");
    notify("Wi-Fi をつなぎ直しました", &summary);
    after.map(|_| ())
}

fn describe(s: Option<&Sample>) -> String {
    match s {
        Some(s) => format!(
            "{} dBm・{} Mbit/s",
            s.signal_avg_dbm.map_or("?".to_string(), |v| v.to_string()),
            s.tx_mbps.map_or("?".to_string(), |v| format!("{v:.1}"))
        ),
        None => "未接続".to_string(),
    }
}

/// 既定経路が Wi-Fi のときだけ、その (デバイス, ゲートウェイ)。
fn wifi_route() -> Option<(String, String)> {
    let json = output("ip", &["-j", "route", "show", "default"])?;
    let (dev, gw) = parse_default_route(&json)?;
    is_wireless(&dev).then_some((dev, gw))
}

fn is_wireless(dev: &str) -> bool {
    Path::new("/sys/class/net")
        .join(dev)
        .join("wireless")
        .exists()
}

/// ping で少し通信を流してから(送信レートは通信がないと下がるため)、局の状態を読む。
fn measure(dev: &str, gw: &str) -> Sample {
    let mut sample = Sample::default();
    if let Some(text) = output(
        "ping",
        &["-q", "-n", "-c", "10", "-i", "0.2", "-W", "1", gw],
    ) {
        parse_ping(&text, &mut sample);
    }
    let st = station(dev);
    sample.bssid = st.bssid;
    sample.signal_avg_dbm = st.signal_avg_dbm;
    sample.tx_mbps = st.tx_mbps;
    sample.rx_mbps = st.rx_mbps;
    sample
}

fn station(dev: &str) -> Sample {
    let mut sample = Sample::default();
    if let Some(text) = output("iw", &["dev", dev, "station", "dump"]) {
        parse_station_dump(&text, &mut sample);
    }
    sample
}

fn sample_json(s: &Sample) -> Value {
    json!({
        "bssid": s.bssid,
        "signal_avg_dbm": s.signal_avg_dbm,
        "tx_mbps": s.tx_mbps,
        "rx_mbps": s.rx_mbps,
        "loss_pct": s.loss_pct,
        "rtt_avg_ms": s.rtt_avg_ms,
    })
}

fn verdict_name(v: &Verdict) -> String {
    match v {
        Verdict::Healthy => "healthy".into(),
        Verdict::Suspect { count } => format!("suspect-{count}"),
        Verdict::Degraded { .. } => "degraded".into(),
        Verdict::NotJudged => "not-judged".into(),
    }
}

/// 標準出力を返す(`ping` は損失があると終了コードが 1 になるが、出力は使う)。
fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()
}

fn nmcli(args: &[&str]) -> bool {
    Command::new("nmcli")
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

fn notify(summary: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["--app-name=wifi-watchdog", summary, body])
        .stderr(Stdio::null())
        .status();
}

/// 記録の置き場: `$XDG_STATE_HOME/wifi-watchdog/samples.jsonl`。SSID・BSSID は手元だけに置く
/// (このリポジトリには書かない。ADR-0034)。journal にも同じ行を出す(service の標準出力)。
fn state_file() -> Option<PathBuf> {
    let base = process_env::Xdg::State.resolve()?;
    Some(base.join("wifi-watchdog").join("samples.jsonl"))
}

fn record(mut value: Value) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    value["ts"] = json!(ts);
    let line = value.to_string();
    println!("{line}");
    let Some(path) = state_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{line}");
    }
}
