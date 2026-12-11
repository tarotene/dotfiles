//! wifi-watchdog — ローミングの失敗のあとに Wi-Fi の品質が落ちたまま戻らない状態を、症状
//! (電波の強さに見合わない送信レート、ゲートウェイへの ping の損失)で検知し、観察モードでは
//! 通知と記録だけを、自動モードでは GUI と同じ Wi-Fi のオフ/オンを行う。
//!
//! 設計と根拠は docs/wifi-roaming.md。このファイルは、外部コマンドの出力の解釈と判定だけを
//! 持つ純粋関数の集まりで、コマンドの実行と常駐のループは `main.rs` が持つ。

use std::time::Duration;

/// 劣化と判定するしきい値。既定値は 2026-11〜12 の arcturus の journal から決めた
/// (docs/wifi-roaming.md「しきい値」)。観察モードの記録で見直す。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// この値以上の電波(dBm)なのに送信レートが低いときだけ、レートの低さを劣化とみなす。
    /// 電波が弱いならレートが低いのは正常なので、そのときは数えない。
    pub min_signal_dbm: i32,
    /// 送信レートがこれ未満(Mbit/s)なら「低い」。
    pub low_tx_mbps: f64,
    /// 「低い」が何回続いたら劣化とするか。接続直後のレートの立ち上がりで誤検知しないため。
    pub consecutive: u32,
    /// ping の損失率(%)がこれ以上なら、1 回で劣化とする。
    pub max_loss_pct: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            min_signal_dbm: -65,
            low_tx_mbps: 120.0,
            consecutive: 3,
            max_loss_pct: 20.0,
        }
    }
}

/// 1 回の測定。値が読めなかった項目は `None`。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub bssid: Option<String>,
    pub signal_avg_dbm: Option<i32>,
    pub tx_mbps: Option<f64>,
    pub rx_mbps: Option<f64>,
    pub loss_pct: Option<f64>,
    pub rtt_avg_ms: Option<f64>,
}

/// `iw dev <if> station dump` の出力を読む。接続中の AP は 1 つなので、最初の局だけを見る。
pub fn parse_station_dump(text: &str, sample: &mut Sample) {
    let mut seen_station = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Station ") {
            if seen_station {
                break;
            }
            seen_station = true;
            sample.bssid = rest.split_whitespace().next().map(str::to_string);
            continue;
        }
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "signal avg" => sample.signal_avg_dbm = first_number(value).map(|v| v as i32),
            "tx bitrate" => sample.tx_mbps = first_number(value),
            "rx bitrate" => sample.rx_mbps = first_number(value),
            _ => {}
        }
    }
}

/// `ping -c N` の要約行(`10 packets transmitted, 9 received, 10% packet loss, …` と
/// `rtt min/avg/max/mdev = a/b/c/d ms`)を読む。
pub fn parse_ping(text: &str, sample: &mut Sample) {
    for line in text.lines() {
        if line.contains("packet loss") {
            sample.loss_pct = line
                .split(',')
                .find(|part| part.contains("packet loss"))
                .and_then(|part| first_number(part.trim()));
        } else if let Some((_, values)) = line.split_once(" = ") {
            if line.starts_with("rtt") || line.starts_with("round-trip") {
                sample.rtt_avg_ms = values.split('/').nth(1).and_then(|v| v.trim().parse().ok());
            }
        }
    }
}

/// 既定経路(`ip -j route show default`)の中で、metric が最小のものの (dev, gateway)。
pub fn parse_default_route(json: &str) -> Option<(String, String)> {
    let routes: serde_json::Value = serde_json::from_str(json).ok()?;
    routes
        .as_array()?
        .iter()
        .filter_map(|r| {
            let dev = r.get("dev")?.as_str()?.to_string();
            let gateway = r.get("gateway")?.as_str()?.to_string();
            let metric = r.get("metric").and_then(|m| m.as_u64()).unwrap_or(0);
            Some((metric, dev, gateway))
        })
        .min_by_key(|(metric, _, _)| *metric)
        .map(|(_, dev, gateway)| (dev, gateway))
}

/// カーネルのログ 1 行が、ローミング(またはその失敗)を表すか。
pub fn roam_event(line: &str, iface: &str) -> Option<RoamEvent> {
    if !line.contains(iface) {
        return None;
    }
    if line.contains("authentication with ") && line.ends_with("timed out") {
        Some(RoamEvent::AuthTimedOut)
    } else if line.contains("for new auth to ") {
        Some(RoamEvent::Roamed)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoamEvent {
    /// mac80211 がローミング先への認証を 3 回試して諦めた。品質の劣化の前触れ
    /// (docs/wifi-roaming.md「実測」)。
    AuthTimedOut,
    /// ローミング先への認証を始めた(この時点で、今の接続はもう切れている)。
    Roamed,
}

/// 判定の結果。
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Healthy,
    /// 送信レートが低いが、まだ `consecutive` 回に達していない。
    Suspect {
        count: u32,
    },
    Degraded {
        reason: String,
    },
    /// 電波が弱いなど、レートの低さを判定に使わない状態。
    NotJudged,
}

/// 連続回数を持つ判定器。
#[derive(Debug, Default)]
pub struct Judge {
    pub thresholds: Thresholds,
    low_streak: u32,
}

impl Judge {
    pub fn new(thresholds: Thresholds) -> Self {
        Self {
            thresholds,
            low_streak: 0,
        }
    }

    pub fn reset(&mut self) {
        self.low_streak = 0;
    }

    pub fn judge(&mut self, s: &Sample) -> Verdict {
        let t = self.thresholds;
        if let Some(loss) = s.loss_pct {
            if loss >= t.max_loss_pct {
                self.low_streak = 0;
                return Verdict::Degraded {
                    reason: format!("ゲートウェイへの ping の損失 {loss:.0}%"),
                };
            }
        }
        let (Some(signal), Some(tx)) = (s.signal_avg_dbm, s.tx_mbps) else {
            self.low_streak = 0;
            return Verdict::NotJudged;
        };
        if signal < t.min_signal_dbm {
            self.low_streak = 0;
            return Verdict::NotJudged;
        }
        if tx >= t.low_tx_mbps {
            self.low_streak = 0;
            return Verdict::Healthy;
        }
        self.low_streak += 1;
        if self.low_streak >= t.consecutive {
            self.low_streak = 0;
            Verdict::Degraded {
                reason: format!(
                    "電波 {signal} dBm なのに送信レート {tx:.1} Mbit/s が {} 回続いた",
                    t.consecutive
                ),
            }
        } else {
            Verdict::Suspect {
                count: self.low_streak,
            }
        }
    }
}

/// 動作モード。閉じた語彙なので列挙型で持つ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 通知と記録だけ。通信は切らない。
    Observe,
    /// 劣化を検知したら Wi-Fi のオフ/オンを行い、事後に通知する。
    Auto,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "observe" => Some(Self::Observe),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// 劣化に対して取る行動。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Notify,
    Refresh,
    /// 通知の間隔の内側なので、記録だけする。
    RecordOnly,
}

/// 実行の間隔の上限。`now` は単調な経過時間(起動からの秒数など)で渡す。
#[derive(Debug)]
pub struct Limiter {
    pub min_gap: Duration,
    pub window: Duration,
    pub max_in_window: usize,
    history: Vec<Duration>,
}

impl Limiter {
    pub fn new(min_gap: Duration, window: Duration, max_in_window: usize) -> Self {
        Self {
            min_gap,
            window,
            max_in_window,
            history: Vec::new(),
        }
    }

    /// 自動モードの既定: 10 分に 1 回、1 時間に 3 回まで。
    pub fn for_refresh() -> Self {
        Self::new(Duration::from_secs(600), Duration::from_secs(3600), 3)
    }

    /// 通知の既定: 10 分に 1 回まで。
    pub fn for_notify() -> Self {
        Self::new(Duration::from_secs(600), Duration::from_secs(600), 1)
    }

    pub fn allows(&self, now: Duration) -> bool {
        let recent = self
            .history
            .iter()
            .filter(|t| now.saturating_sub(**t) < self.window)
            .count();
        let gap_ok = self
            .history
            .last()
            .is_none_or(|last| now.saturating_sub(*last) >= self.min_gap);
        gap_ok && recent < self.max_in_window
    }

    pub fn record(&mut self, now: Duration) {
        self.history.push(now);
        let window = self.window;
        self.history.retain(|t| now.saturating_sub(*t) < window);
    }
}

/// 劣化を検知したときの行動を決める。上限を超えた自動の実行は、`Refresh` を返さない。
pub fn decide(mode: Mode, refresh: &Limiter, notify: &Limiter, now: Duration) -> Action {
    match mode {
        Mode::Auto if refresh.allows(now) => Action::Refresh,
        _ if notify.allows(now) => Action::Notify,
        _ => Action::RecordOnly,
    }
}

fn first_number(s: &str) -> Option<f64> {
    let token: String = s
        .chars()
        .skip_while(|c| !(c.is_ascii_digit() || *c == '-'))
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    token.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATION: &str = "Station 02:00:00:00:00:01 (on wlan0)\n\
        \tinactive time:\t12 ms\n\
        \ttx retries:\t0\n\
        \tsignal:  \t-45 [-47, -45] dBm\n\
        \tsignal avg:\t-45 dBm\n\
        \ttx bitrate:\t58.5 MBit/s VHT-MCS 6 80MHz VHT-NSS 1\n\
        \trx bitrate:\t286.7 MBit/s HE-MCS 11 HE-NSS 2 HE-GI 0 HE-DCM 0\n";

    fn sample(signal: i32, tx: f64) -> Sample {
        Sample {
            signal_avg_dbm: Some(signal),
            tx_mbps: Some(tx),
            loss_pct: Some(0.0),
            ..Sample::default()
        }
    }

    #[test]
    fn reads_station_dump() {
        let mut s = Sample::default();
        parse_station_dump(STATION, &mut s);
        assert_eq!(s.bssid.as_deref(), Some("02:00:00:00:00:01"));
        assert_eq!(s.signal_avg_dbm, Some(-45));
        assert_eq!(s.tx_mbps, Some(58.5));
        assert_eq!(s.rx_mbps, Some(286.7));
    }

    #[test]
    fn reads_ping_summary() {
        let mut s = Sample::default();
        parse_ping(
            "--- 192.0.2.1 ping statistics ---\n\
             10 packets transmitted, 7 received, 30% packet loss, time 1803ms\n\
             rtt min/avg/max/mdev = 2.104/3.412/9.800/1.200 ms\n",
            &mut s,
        );
        assert_eq!(s.loss_pct, Some(30.0));
        assert_eq!(s.rtt_avg_ms, Some(3.412));
    }

    #[test]
    fn picks_lowest_metric_default_route() {
        let json = r#"[{"dst":"default","gateway":"192.0.2.1","dev":"wlan0","metric":600},
                       {"dst":"default","gateway":"198.51.100.1","dev":"eth0","metric":100}]"#;
        assert_eq!(
            parse_default_route(json),
            Some(("eth0".to_string(), "198.51.100.1".to_string()))
        );
        assert_eq!(parse_default_route("[]"), None);
    }

    #[test]
    fn recognises_roam_lines() {
        let to = "kernel: wlan0: authentication with 02:00:00:00:00:02 timed out";
        let roam =
            "kernel: wlan0: disconnect from AP 02:00:00:00:00:01 for new auth to 02:00:00:00:00:02";
        assert_eq!(roam_event(to, "wlan0"), Some(RoamEvent::AuthTimedOut));
        assert_eq!(roam_event(roam, "wlan0"), Some(RoamEvent::Roamed));
        assert_eq!(roam_event(to, "wlan1"), None);
        assert_eq!(roam_event("kernel: wlan0: associated", "wlan0"), None);
    }

    // 2026-12-09 14:38 の実測: タイムアウトのあと、-45 dBm で 58.5 Mbit/s。
    #[test]
    fn strong_signal_low_rate_three_times_is_degraded() {
        let mut j = Judge::new(Thresholds::default());
        assert_eq!(j.judge(&sample(-45, 58.5)), Verdict::Suspect { count: 1 });
        assert_eq!(j.judge(&sample(-45, 58.5)), Verdict::Suspect { count: 2 });
        assert!(matches!(
            j.judge(&sample(-45, 58.5)),
            Verdict::Degraded { .. }
        ));
    }

    // オフ/オンのあと、同じ AP で -44 dBm・286.7 Mbit/s。
    #[test]
    fn a_good_sample_resets_the_streak() {
        let mut j = Judge::new(Thresholds::default());
        j.judge(&sample(-45, 58.5));
        j.judge(&sample(-45, 58.5));
        assert_eq!(j.judge(&sample(-44, 286.7)), Verdict::Healthy);
        assert_eq!(j.judge(&sample(-45, 58.5)), Verdict::Suspect { count: 1 });
    }

    #[test]
    fn weak_signal_low_rate_is_not_judged() {
        let mut j = Judge::new(Thresholds::default());
        for _ in 0..5 {
            assert_eq!(j.judge(&sample(-83, 29.2)), Verdict::NotJudged);
        }
    }

    #[test]
    fn heavy_loss_is_degraded_at_once() {
        let mut j = Judge::new(Thresholds::default());
        let mut s = sample(-50, 286.7);
        s.loss_pct = Some(40.0);
        assert!(matches!(j.judge(&s), Verdict::Degraded { .. }));
    }

    #[test]
    fn missing_values_are_not_judged() {
        let mut j = Judge::new(Thresholds::default());
        assert_eq!(j.judge(&Sample::default()), Verdict::NotJudged);
    }

    #[test]
    fn observe_never_refreshes() {
        let r = Limiter::for_refresh();
        let n = Limiter::for_notify();
        assert_eq!(
            decide(Mode::Observe, &r, &n, Duration::from_secs(0)),
            Action::Notify
        );
    }

    #[test]
    fn auto_is_capped_then_falls_back_to_notify() {
        let mut r = Limiter::for_refresh();
        let n = Limiter::for_notify();
        let mins = |m: u64| Duration::from_secs(m * 60);
        for m in [0, 10, 20] {
            assert_eq!(decide(Mode::Auto, &r, &n, mins(m)), Action::Refresh);
            r.record(mins(m));
        }
        // 1 時間に 3 回を使い切った。
        assert_eq!(decide(Mode::Auto, &r, &n, mins(30)), Action::Notify);
        // 最初の実行(0 分)が 1 時間の窓を出たので、また実行できる。
        assert_eq!(decide(Mode::Auto, &r, &n, mins(65)), Action::Refresh);
        r.record(mins(65));
        // 直前の実行から 10 分たっていない。
        assert_eq!(decide(Mode::Auto, &r, &n, mins(70)), Action::Notify);
    }

    #[test]
    fn notify_is_spaced() {
        let r = Limiter::for_refresh();
        let mut n = Limiter::for_notify();
        n.record(Duration::from_secs(0));
        assert_eq!(
            decide(Mode::Observe, &r, &n, Duration::from_secs(60)),
            Action::RecordOnly
        );
        assert_eq!(
            decide(Mode::Observe, &r, &n, Duration::from_secs(600)),
            Action::Notify
        );
    }

    #[test]
    fn mode_vocabulary_is_closed() {
        assert_eq!(Mode::parse("observe"), Some(Mode::Observe));
        assert_eq!(Mode::parse("auto"), Some(Mode::Auto));
        assert_eq!(Mode::parse("on"), None);
    }
}
