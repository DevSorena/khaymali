//! Autopilot (`src/autopilot.rs`): moves a dead tunnel to a carrier that works.
//!
//! A *carrier* is one way to reach the Exit: plain `HOST:PORT` (tcp, optionally camouflaged),
//! `udp://`, `ktunnel://` or `auto://`. Give the Entry one `--exit` per carrier the Exit really
//! listens on, then add `--autopilot`. When nothing has worked for `down_min` minutes it:
//!   1. checks the limits (cooldown, runs per 24 h, quiet hours),
//!   2. path-tests every allowed carrier (a real dial + Noise handshake) or, with
//!      `--ap-no-path-test`, walks them in order,
//!   3. moves the tunnel to the fastest one that got through (`Exits::force`) and waits up to
//!      45 s for a real link on it; if none appears the previous choice is restored and that
//!      carrier is tried last for the next 6 hours; at most 3 carriers per run.
//! Every run is written to a small history file and sent to the alert channels.
//!
//! A tunnel that has never been seen up since start is left alone (you may still be setting it
//! up), and traffic still flowing counts as "up" even when new dials fail (traffic beats ping).

use crate::alerts::Alerts;
use crate::health::Exits;
use crate::stats;
use crate::util::now_unix;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const VERIFY_WINDOW: Duration = Duration::from_secs(45);
pub const PENALTY_SECS: u64 = 6 * 3600;
pub const MAX_TRIES_PER_RUN: usize = 8;
/// Hard wall-clock budget per autopilot run; prevents 8 x 45s verification from taking minutes.
pub const RUN_DEADLINE_SECS: u64 = 90;
const HISTORY_CAP: usize = 100;
/// A carrier that connected after a switch but dropped again within this window is "flapping":
/// the switch is not counted as a success and the carrier is penalised.
pub const PROBATION_SECS: u64 = 600;
/// The cooldown doubles after every consecutive failed run, at most `2^MAX_BACKOFF_SHIFT` times.
const MAX_BACKOFF_SHIFT: u32 = 4;
/// Longest backed-off cooldown in minutes (an operator-configured base above this is kept as is).
const MAX_COOLDOWN_MIN: u64 = 360;
/// Win/fail counters of one carrier are halved when their sum passes this, so old history fades.
const OUTCOME_DECAY_AT: u32 = 60;
/// Upper bound for the consecutive-failed-runs counter (also bounds a corrupt state file).
const MAX_FAIL_STREAK: u32 = 32;
/// Time-of-day blocks of 6 local hours (night / morning / afternoon / evening). Filtering often
/// differs by time of day, so carrier wins and failures are also counted per block.
const BLOCK_HOURS: u8 = 6;
/// Block counters halve once their sum passes this (history fades faster than the global one).
const BLOCK_DECAY_AT: u32 = 30;
/// An hour needs at least this many recorded outages before the autopilot acts early in it.
const EARLY_SWITCH_MIN_OUTAGES: u32 = 3;
/// Upper bound of the verify window learned from a carrier's own recovery times.
const MAX_VERIFY_SECS: u64 = 120;
/// While a cooldown is pending, every carrier is probed (once) this often; the first one that
/// answers cancels the rest of the cooldown. Catches the short internet windows of a hostile
/// network that the exponential backoff (up to 6 h) would otherwise sleep through.
pub const CANARY_EVERY_SECS: u64 = 60;
/// With `PEYVAND_AUTOPILOT_SPARE=1`, every carrier is probed this often while the tunnel is up,
/// so a failover can start from a carrier that was verified moments ago.
pub const SPARE_CHECK_SECS: u64 = 300;
/// A spare verification stays valid for this long.
const SPARE_FRESH_SECS: u64 = 900;
/// Ranking bonus for a recently verified spare.
const SPARE_BONUS: i64 = 1500;
/// Self-healed outages remembered (newest last).
const MAX_HEALS: usize = 32;
/// v0.39: a tunnel that stays `Strangled` (up, but throttled) this long may be moved with
/// `PEYVAND_AUTOPILOT_BROWNOUT=act`. The default is to report only.
pub const BROWNOUT_ACT_SECS: u64 = 180;
/// v0.39: minimum age of the last switch before a *voluntary* switch (brownout, burn-clock).
pub const VOLUNTARY_DWELL_SECS: u64 = 600;
/// v0.39: pause between two voluntary switch attempts, successful or not.
pub const VOLUNTARY_RETRY_SECS: u64 = 900;
/// v0.39: a carrier that failed recently is charged this many milliseconds in the learned
/// path-test ranking, so it only wins when it is much faster than a clean carrier.
pub const PENALISED_COST_MS: i64 = 2_000;
/// v0.39: learned quality (`candidate_quality`) counts as `quality / QUALITY_MS_DIVISOR` ms of
/// path-test RTT credit, at most `MAX_QUALITY_CREDIT_MS` either way.
pub const QUALITY_MS_DIVISOR: i64 = 12;
pub const MAX_QUALITY_CREDIT_MS: i64 = 500;
/// Short self-healed outages needed before the wait time is learned from them.
const LEARNED_WAIT_MIN_SAMPLES: usize = 8;
/// While surviving on DNS (`badsaba`), probe fast carriers in the background this often.
pub const DNS_UPGRADE_CHECK_SECS: u64 = 120;
/// Consecutive healthy fast-carrier background probes required before leaving DNS survival (anti-flap).
pub const DNS_UPGRADE_CONFIRM_HITS: u8 = 2;
/// Minimum verify window for slow DNS-shaped survival carriers.
pub const DNS_MIN_VERIFY_SECS: u64 = 60;
/// Cold-start seed written by `peyvand pair-test` so Autopilot starts with proven carriers.
pub const PAIR_SEED_PATH: &str = "/var/lib/peyvand/pair-seed.state";

#[derive(Clone, Debug)]
pub struct Limits {
    pub down_min: u64,
    pub cooldown_min: u64,
    pub per_day: u32,
    pub path_test: bool,
    /// Quiet hours `(from, to)` in server time (0-23); `from > to` wraps midnight.
    pub quiet: Option<(u8, u8)>,
    /// Allowed carriers: any of `tcp`, `udp`, `ktunnel`, `auto`. Empty = all.
    pub allowed: Vec<String>,
    /// Minutes east of UTC used for quiet hours (`PEYVAND_TZ_OFFSET_MIN`, e.g. 210 for Iran).
    pub tz_offset_min: i64,
    /// Only watch and alert (down / up); never switch carriers.
    pub monitor_only: bool,
    /// How long a moved tunnel has to show a real link before it is rolled back.
    pub verify: Duration,
    /// How often the monitor looks at the tunnel.
    pub tick: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { down_min: 5, cooldown_min: 30, per_day: 6, path_test: true, quiet: None, allowed: vec![], tz_offset_min: 0, monitor_only: false, verify: VERIFY_WINDOW, tick: Duration::from_secs(10) }
    }
}

/// Additional anti-flapping quality sentinel for a still-up tunnel.
/// It supplements outage, brownout, CUSUM and Vanguard checks; it never removes
/// any existing guard. A sustained quality regression needs three consecutive bad
/// samples, and recovery needs three consecutive healthy samples.
#[derive(Clone, Debug, Default)]
pub struct QualityDropDetector {
    pub bad_streak: u32,
    pub good_streak: u32,
    pub baseline_rtt_ms: Option<f64>,
    pub baseline_jitter_ms: Option<f64>,
    pub baseline_goodput_kbps: Option<f64>,
    pub event_latched: bool,
}

impl QualityDropDetector {
    pub fn reset(&mut self) { *self = Self::default(); }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualitySample {
    pub reachable: bool,
    pub loss_pct: f64,
    pub rtt_ms: f64,
    pub jitter_ms: f64,
    pub goodput_kbps: f64,
    pub streams_active: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityEvent { Healthy, Suspect, Drop, Recovering, Recovered }

pub const QUALITY_DROP_CONFIRMATIONS: u32 = 3;
pub const QUALITY_RECOVERY_CONFIRMATIONS: u32 = 3;
pub const QUALITY_DROP_LOSS_PCT: f64 = 12.0;
pub const QUALITY_DROP_RTT_FACTOR: f64 = 1.75;
pub const QUALITY_DROP_RTT_MARGIN_MS: f64 = 30.0;
pub const QUALITY_DROP_JITTER_FACTOR: f64 = 2.0;
pub const QUALITY_DROP_JITTER_MARGIN_MS: f64 = 20.0;
pub const QUALITY_DROP_GOODPUT_FACTOR: f64 = 0.45;

impl QualityDropDetector {
    pub fn new() -> Self { Self::default() }
    fn finite(v: f64, fallback: f64) -> f64 { if v.is_finite() && v >= 0.0 { v } else { fallback } }

    pub fn observe(&mut self, s: QualitySample) -> QualityEvent {
        let rtt = Self::finite(s.rtt_ms, 2000.0);
        let jitter = Self::finite(s.jitter_ms, 500.0);
        let goodput = Self::finite(s.goodput_kbps, 0.0);
        let loss = Self::finite(s.loss_pct, 100.0).clamp(0.0, 100.0);
        if !s.reachable {
            self.bad_streak = 0; self.good_streak = 0; return QualityEvent::Recovering;
        }
        let baseline_rtt = self.baseline_rtt_ms.unwrap_or(rtt);
        let baseline_jitter = self.baseline_jitter_ms.unwrap_or(jitter);
        let baseline_goodput = self.baseline_goodput_kbps.unwrap_or(goodput);
        let rtt_drop = rtt >= (baseline_rtt * QUALITY_DROP_RTT_FACTOR + QUALITY_DROP_RTT_MARGIN_MS).max(50.0);
        let jitter_drop = jitter >= (baseline_jitter * QUALITY_DROP_JITTER_FACTOR + QUALITY_DROP_JITTER_MARGIN_MS).max(30.0);
        let loss_drop = loss >= QUALITY_DROP_LOSS_PCT;
        let goodput_drop = baseline_goodput > 10.0 && s.streams_active > 0 && goodput < baseline_goodput * QUALITY_DROP_GOODPUT_FACTOR;
        if loss_drop || rtt_drop || jitter_drop || goodput_drop {
            self.bad_streak = self.bad_streak.saturating_add(1); self.good_streak = 0;
            if self.bad_streak == QUALITY_DROP_CONFIRMATIONS && !self.event_latched {
                self.event_latched = true; return QualityEvent::Drop;
            }
            return QualityEvent::Suspect;
        }
        self.bad_streak = 0; self.good_streak = self.good_streak.saturating_add(1);
        let alpha = 0.08_f64;
        self.baseline_rtt_ms = Some(baseline_rtt * (1.0 - alpha) + rtt * alpha);
        self.baseline_jitter_ms = Some(baseline_jitter * (1.0 - alpha) + jitter * alpha);
        if goodput > 0.0 {
            let base = if baseline_goodput > 0.0 { baseline_goodput } else { goodput };
            self.baseline_goodput_kbps = Some(base * (1.0 - alpha) + goodput * alpha);
        }
        if self.good_streak >= QUALITY_RECOVERY_CONFIRMATIONS {
            let was = self.event_latched; self.event_latched = false;
            if was { return QualityEvent::Recovered; }
        }
        if self.event_latched { QualityEvent::Recovering } else { QualityEvent::Healthy }
    }
}

pub fn carrier_of(addr: &str) -> &'static str {
    if addr.starts_with("sbsx://") {
        "sbsx"
    } else if addr.starts_with("zalzal://") {
        "zalzal"
    } else if addr.starts_with("shabnam://") {
        "shabnam"
    } else if addr.starts_with("sangar://") {
        "sangar"
    } else if addr.starts_with("sadaf://") {
        "sadaf"
    } else if addr.starts_with("nafas://") {
        "nafas"
    } else if addr.starts_with("tufan://") {
        "tufan"
    } else if addr.starts_with("peygham://") {
        "peygham"
    } else if addr.starts_with("gost://") {
        "gost"
    } else if addr.starts_with("peyvand-gost-relay-tls://") {
        "peyvand-gost-relay-tls"
    } else if addr.starts_with("peyvand-gost-relay-wss://") {
        "peyvand-gost-relay-wss"
    } else if addr.starts_with("peyvand-gost-relay-quic://") {
        "peyvand-gost-relay-quic"
    } else if addr.starts_with("peyvand-gost-relay-grpc://") {
        "peyvand-gost-relay-grpc"
    } else if addr.starts_with("peyvand-gost-relay-h2://") {
        "peyvand-gost-relay-h2"
    } else if addr.starts_with("peyvand-gost-relay-kcp://") {
        "peyvand-gost-relay-kcp"
    } else if addr.starts_with("peyvand-gost-relay-obfs://") {
        "peyvand-gost-relay-obfs"
    } else if addr.starts_with("frp-quic://") {
        "frp-quic"
    } else if addr.starts_with("frp-wss-cdn://") {
        "frp-wss-cdn"
    } else if addr.starts_with("frp-kcp-turbo://") {
        "frp-kcp-turbo"
    } else if addr.starts_with("frp-tcpmux-sni://") {
        "frp-tcpmux-sni"
    } else if addr.starts_with("frp-xtcp://") {
        "frp-xtcp"
    } else if addr.starts_with("frp-sudp://") {
        "frp-sudp"
    } else if addr.starts_with("frp-stealth-tls://") {
        "frp-stealth-tls"
    } else if addr.starts_with("fnt://") {
        "fnt"
    } else if addr.starts_with("phantom://") {
        "phantom"
    } else if addr.starts_with("ghost://") {
        "ghost"
    } else if addr.starts_with("masque://") {
        "masque"
    } else if addr.starts_with("media://") {
        "media"
    } else if addr.starts_with("siphon://") {
        "siphon"
    } else if addr.starts_with("chrono://") {
        "chrono"
    } else if addr.starts_with("udp://") {
        "udp"
    } else if addr.starts_with("ktunnel://") {
        "ktunnel"
    } else if addr.starts_with("wss://") {
        "wss"
    } else if addr.starts_with("ws://") {
        "ws"
    } else if addr.starts_with("ssh://") {
        "ssh"
    } else if addr.starts_with("spoof://") {
        "spoof"
    } else if addr.starts_with("baran://") {
        "baran"
    } else if addr.starts_with("kavir://") {
        "kavir"
    } else if addr.starts_with("sarab://") {
        "sarab"
    } else if addr.starts_with("badsaba://") {
        "badsaba"
    } else if addr.starts_with("simorgh://") {
        "simorgh"
    } else if addr.starts_with("fhss://") {
        "fhss"
    } else if addr.starts_with("chirp://") {
        "chirp"
    } else if addr.starts_with("ark://") {
        "ark"
    } else if addr.starts_with("beacon://") {
        "beacon"
    } else if addr.starts_with("wave://") {
        "wave"
    } else if addr.starts_with("auto://") {
        "auto"
    } else {
        "tcp"
    }
}

/// Protocol transport family used by cross-family diversity ranking and shadow racing.
pub fn transport_family(carrier: &str) -> &'static str {
    match carrier {
        "udp" | "sbsx" | "fnt" | "baran" | "kavir" => "dgram",
        "zalzal" => "entangled-rlnc",
        "fhss" | "chirp" | "wave" => "radio-wave",
        "ark" | "beacon" => "blackout-dtn",
        "ws" | "wss" => "http-ws",
        "ssh" => "ssh",
        "spoof" | "sarab" | "shabnam" => "asymmetric",
        "sangar" => "baton-tls",
        "sadaf" => "srtp-media",
        "nafas" => "quic-h3",
        "tufan" => "multi-bond",
        "peygham" => "h2-doh",
        "gost" => "gost-relay-tls",
        "peyvand-gost-relay-tls" => "gost-tls",
        "peyvand-gost-relay-wss" => "gost-wss",
        "peyvand-gost-relay-quic" => "gost-quic",
        "peyvand-gost-relay-grpc" => "gost-grpc",
        "peyvand-gost-relay-h2" => "gost-h2",
        "peyvand-gost-relay-kcp" => "gost-kcp",
        "peyvand-gost-relay-obfs" => "gost-obfs",
        "frp-quic" => "frp-quic",
        "frp-wss-cdn" => "frp-wss",
        "frp-kcp-turbo" => "frp-kcp",
        "frp-tcpmux-sni" => "frp-mux-sni",
        "frp-xtcp" => "frp-xtcp",
        "frp-sudp" => "frp-sudp",
        "frp-stealth-tls" => "frp-stealth-tls",
        // DNS-shaped last resort: deliberately its own family so cross-family diversity ranking
        // and shadow racing always treat it as an independent fallback path.
        "badsaba" => "dns-covert",
        "simorgh" => "swarm",
        _ => "tcp-stream",
    }
}

/// True for low-bandwidth DNS-based wartime/blackout survival carriers.
pub fn is_dns_survival_carrier(carrier: &str) -> bool {
    matches!(carrier, "badsaba" | "beacon" | "siphon")
}

/// Extended diagnosis separating normal selective blocks from wartime DNS-only survival.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurvivalDiagnosis {
    AllReachable,
    Selective,
    DnsSurvivalOnly,
    TotalBlackout,
}

impl SurvivalDiagnosis {
    pub fn describe(self) -> &'static str {
        match self {
            Self::AllReachable => "all carriers reachable",
            Self::Selective => "selective block: some fast carriers still pass",
            Self::DnsSurvivalOnly => "wartime/blackout: only DNS survival carrier (badsaba) passed",
            Self::TotalBlackout => "total blackout: even DNS survival carriers are blocked",
        }
    }
}

pub fn diagnose_survival(results: &[(String, Option<Duration>)]) -> SurvivalDiagnosis {
    let ok_all: Vec<&String> = results.iter().filter(|(_, r)| r.is_some()).map(|(a, _)| a).collect();
    if ok_all.is_empty() {
        return SurvivalDiagnosis::TotalBlackout;
    }
    if ok_all.len() == results.len() {
        return SurvivalDiagnosis::AllReachable;
    }
    let any_fast = ok_all.iter().any(|a| !is_dns_survival_carrier(carrier_of(a)));
    if any_fast {
        SurvivalDiagnosis::Selective
    } else {
        SurvivalDiagnosis::DnsSurvivalOnly
    }
}

pub fn should_send_blackout_heartbeat(fail_streak: u32, last_probe_ts: u64, now: u64) -> bool {
    fail_streak >= 2 && now.saturating_sub(last_probe_ts) >= 360
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanaryVerdict {
    Promote,
    Defer,
    Reject,
}

pub fn evaluate_canary(ok: bool, rtt_ms: f64, loss_pct: f64) -> CanaryVerdict {
    if !ok {
        return CanaryVerdict::Reject;
    }
    let rtt = if rtt_ms.is_finite() && rtt_ms >= 0.0 { rtt_ms } else { 9_999.0 };
    let loss = if loss_pct.is_finite() { loss_pct.clamp(0.0, 100.0) } else { 100.0 };
    if rtt <= 1_800.0 && loss <= 35.0 {
        CanaryVerdict::Promote
    } else if rtt <= 3_500.0 && loss <= 65.0 {
        CanaryVerdict::Defer
    } else {
        CanaryVerdict::Reject
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub ts: u64,
    pub kind: String,
    pub detail: String,
}

#[derive(Default, Clone, Debug)]
pub struct State {
    pub events: VecDeque<Event>,
    pub runs: Vec<u64>,
    pub failed: HashMap<String, u64>,
    /// Learned historical recovery wins per carrier (`sbsx`, `wss`, `udp`, ...) persisted across restarts.
    pub carrier_wins: HashMap<String, u32>,
    /// Carriers that did not come up (or flapped) after being chosen; pairs with `carrier_wins`.
    pub carrier_fails: HashMap<String, u32>,
    /// Failed runs in a row (path test blackout or nothing connected); drives the cooldown backoff.
    pub fail_streak: u32,
    /// Smoothed milliseconds a carrier needed to show a real link after being forced.
    pub ttr_ms: HashMap<String, u64>,
    /// How often the tunnel went down in each local hour of the day (0-23).
    pub down_hours: [u32; 24],
    /// How often a canary found the network answering again, per local hour (persisted).
    pub window_hours: [u32; 24],
    /// Wins / failures per `"{block}:{carrier}"` (block = local hour / 6), persisted.
    pub block_wins: HashMap<String, u32>,
    pub block_fails: HashMap<String, u32>,
    /// Not persisted: 0..1 rewards the tunnel's own bandit learned per carrier, filled in by the
    /// runner just before ranking so both learners vote together.
    pub hints: HashMap<String, f64>,
    /// Not persisted: set by the canary when a carrier answers again during a cooldown. `decide`
    /// then skips the cooldown (never the daily limit, quiet hours or the down timer).
    pub bypass_cooldown: bool,
    /// Seconds each outage lasted that healed on its own, without a switch (newest last, persisted).
    pub heals: Vec<u64>,
    /// Not persisted: address -> unix time its carrier last answered a spare probe.
    pub spare: HashMap<String, u64>,
    /// Fine-grained local-hour carrier affinity (`A|hour|carrier|wins`, persisted).
    pub hourly_wins: HashMap<(u8, String), u32>,
}

fn esc(s: &str) -> String {
    s.replace(['|', '\n', '\r'], " ")
}

impl State {
    pub fn push(&mut self, kind: &str, detail: &str) {
        if self.events.len() >= HISTORY_CAP {
            self.events.pop_front();
        }
        self.events.push_back(Event { ts: now_unix(), kind: kind.into(), detail: esc(detail) });
    }

    /// Laplace-smoothed success rate of a carrier in the autopilot history (0.5 = nothing known).
    /// A carrier that keeps failing loses rank even if it won earlier.
    pub fn carrier_rate(&self, carrier: &str) -> f64 {
        let w = self.carrier_wins.get(carrier).copied().unwrap_or(0) as f64;
        let f = self.carrier_fails.get(carrier).copied().unwrap_or(0) as f64;
        (w + 1.0) / (w + f + 2.0)
    }

    fn fade(&mut self, carrier: &str) {
        let w = self.carrier_wins.get(carrier).copied().unwrap_or(0);
        let f = self.carrier_fails.get(carrier).copied().unwrap_or(0);
        if w.saturating_add(f) > OUTCOME_DECAY_AT {
            self.carrier_wins.insert(carrier.to_string(), w / 2);
            self.carrier_fails.insert(carrier.to_string(), f / 2);
        }
    }

    /// A canary found the network answering again during local hour `hour`.
    pub fn record_window(&mut self, hour: u8) {
        if let Some(n) = self.window_hours.get_mut(hour as usize) {
            *n = n.saturating_add(1).min(10_000);
        }
    }

    /// Remembers an outage that healed on its own after `secs`.
    pub fn record_heal(&mut self, secs: u64) {
        self.heals.push(secs.min(86_400));
        if self.heals.len() > MAX_HEALS {
            self.heals.remove(0);
        }
    }

    /// Time-of-day block (0..=3) of a local hour.
    pub fn block_of(hour: u8) -> u8 {
        (hour.min(23)) / BLOCK_HOURS
    }

    fn block_key(hour: u8, carrier: &str) -> String {
        format!("{}:{}", Self::block_of(hour), carrier)
    }

    /// Records the outcome of a forced carrier in the time-of-day table.
    pub fn record_block(&mut self, carrier: &str, ok: bool, hour: u8) {
        let key = Self::block_key(hour, carrier);
        let table = if ok { &mut self.block_wins } else { &mut self.block_fails };
        let n = table.entry(key.clone()).or_insert(0);
        *n = n.saturating_add(1);
        let w = self.block_wins.get(&key).copied().unwrap_or(0);
        let f = self.block_fails.get(&key).copied().unwrap_or(0);
        if w.saturating_add(f) > BLOCK_DECAY_AT {
            self.block_wins.insert(key.clone(), w / 2);
            self.block_fails.insert(key, f / 2);
        }
    }

    /// Laplace-smoothed success rate of a carrier in this local hour's block (0.5 = nothing known).
    pub fn block_rate(&self, carrier: &str, hour: u8) -> f64 {
        let key = Self::block_key(hour, carrier);
        let w = self.block_wins.get(&key).copied().unwrap_or(0) as f64;
        let f = self.block_fails.get(&key).copied().unwrap_or(0) as f64;
        (w + 1.0) / (w + f + 2.0)
    }

    /// Verify window for a carrier: the configured one, stretched to 3x the time this carrier
    /// usually needs to come up (capped at 120 s). A slow-but-working carrier (FEC, SSH) used
    /// to be rolled back after a fixed 45 s even though it always needs longer.
    pub fn verify_for(&self, base: Duration, carrier: &str) -> Duration {
        let floor = if is_dns_survival_carrier(carrier) && base >= Duration::from_secs(10) {
            base.max(Duration::from_secs(DNS_MIN_VERIFY_SECS))
        } else {
            base
        };
        match self.ttr_ms.get(carrier) {
            Some(ms) => {
                let learned = Duration::from_millis(ms.saturating_mul(3).min(MAX_VERIFY_SECS * 1000));
                floor.max(learned)
            }
            None => floor,
        }
    }

    /// Cold-start seeding from `peyvand pair-test` matrix output (`SEED|carrier|wins|fails|rtt_ms`).
    /// Only seeds carriers that have no live autopilot history yet.
    pub fn apply_pair_seed(&mut self, path: &str) -> usize {
        let Ok(text) = std::fs::read_to_string(path) else { return 0 };
        let mut applied = 0usize;
        for line in text.lines() {
            let p: Vec<&str> = line.trim().split('|').collect();
            if p.len() == 5 && p[0] == "SEED" {
                let carrier = p[1];
                if self.carrier_wins.contains_key(carrier) || self.carrier_fails.contains_key(carrier) {
                    continue;
                }
                if let (Ok(w), Ok(f), Ok(rtt_ms)) = (p[2].parse::<u32>(), p[3].parse::<u32>(), p[4].parse::<u64>()) {
                    if w > 0 {
                        self.carrier_wins.insert(carrier.to_string(), w.min(10));
                    }
                    if f > 0 {
                        self.carrier_fails.insert(carrier.to_string(), f.min(10));
                    }
                    if rtt_ms > 0 {
                        self.ttr_ms.insert(carrier.to_string(), rtt_ms.clamp(50, 60_000));
                    }
                    applied += 1;
                }
            }
        }
        applied
    }

    /// A carrier showed a real link `came_up_in` after it was forced.
    pub fn record_win(&mut self, carrier: &str, came_up_in: Duration) {
        let w = self.carrier_wins.entry(carrier.to_string()).or_insert(0);
        *w = w.saturating_add(1);
        let ms = (came_up_in.as_millis().min(600_000)) as u64;
        let t = self.ttr_ms.entry(carrier.to_string()).or_insert(ms);
        *t = t.saturating_mul(7).saturating_add(ms.saturating_mul(3)) / 10;
        self.fade(carrier);
    }

    /// A carrier did not come up, or dropped again during probation.
    pub fn record_fail(&mut self, carrier: &str) {
        let f = self.carrier_fails.entry(carrier.to_string()).or_insert(0);
        *f = f.saturating_add(1);
        self.fade(carrier);
    }

    /// One more failed run in a row (grows the cooldown).
    pub fn bump_streak(&mut self) {
        self.fail_streak = self.fail_streak.saturating_add(1).min(MAX_FAIL_STREAK);
    }

    pub fn record_down_hour(&mut self, hour: u8) {
        if let Some(slot) = self.down_hours.get_mut(hour as usize) {
            *slot = slot.saturating_add(1);
        }
    }

    /// The `n` local hours with the most recorded outages, most frequent first.
    pub fn top_down_hours(&self, n: usize) -> Vec<(u8, u32)> {
        let mut v: Vec<(u8, u32)> = self
            .down_hours
            .iter()
            .enumerate()
            .filter(|(_, c)| **c > 0)
            .map(|(h, c)| (h as u8, *c))
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.truncate(n);
        v
    }

    pub fn record_hourly_win(&mut self, hour: u8, carrier: &str) {
        if hour < 24 && !carrier.is_empty() {
            let e = self.hourly_wins.entry((hour, carrier.to_string())).or_insert(0);
            *e = e.saturating_add(1).min(500);
        }
    }

    pub fn hourly_affinity_bonus(&self, hour: u8, carrier: &str) -> i64 {
        let wins = self.hourly_wins.get(&(hour, carrier.to_string())).copied().unwrap_or(0);
        if wins == 0 {
            return 0;
        }
        let hour_total: u32 = self
            .hourly_wins
            .iter()
            .filter(|((h, _), _)| *h == hour)
            .map(|(_, c)| *c)
            .sum();
        if hour_total == 0 {
            return 0;
        }
        let share = wins as f64 / hour_total as f64;
        let confidence = (wins as f64 / 4.0).min(1.0);
        (share * confidence * 750.0).round() as i64
    }

    pub fn apply_oracle_penalties(
        &mut self,
        oracle: &crate::fleet_oracle::FleetPathOracle,
        addrs: &[String],
        quorum: usize,
        min_severity: f64,
        now: u64,
    ) -> usize {
        let mut count = 0usize;
        for a in addrs {
            let c = carrier_of(a);
            if oracle.is_carrier_under_attack(c, quorum, min_severity, now) {
                self.failed.insert(a.clone(), now);
                count += 1;
            }
        }
        count
    }

    /// Drops penalties that have expired (they no longer change the order).
    pub fn prune_failed(&mut self, now: u64) {
        self.failed.retain(|_, t| now.saturating_sub(*t) < PENALTY_SECS);
    }

    pub fn to_text(&self) -> String {
        let mut o = String::new();
        for e in &self.events {
            o.push_str(&format!("E|{}|{}|{}\n", e.ts, e.kind, e.detail));
        }
        for r in &self.runs {
            o.push_str(&format!("R|{r}\n"));
        }
        let mut f: Vec<_> = self.failed.iter().collect();
        f.sort();
        for (a, t) in f {
            o.push_str(&format!("F|{}|{t}\n", esc(a)));
        }
        let mut w: Vec<_> = self.carrier_wins.iter().collect();
        w.sort();
        for (c, cnt) in w {
            o.push_str(&format!("W|{}|{cnt}\n", esc(c)));
        }
        if self.fail_streak > 0 {
            o.push_str(&format!("C|{}\n", self.fail_streak));
        }
        let mut x: Vec<_> = self.carrier_fails.iter().collect();
        x.sort();
        for (c, n) in x {
            o.push_str(&format!("X|{}|{n}\n", esc(c)));
        }
        let mut t: Vec<_> = self.ttr_ms.iter().collect();
        t.sort();
        for (c, ms) in t {
            o.push_str(&format!("T|{}|{ms}\n", esc(c)));
        }
        for (h, n) in self.down_hours.iter().enumerate() {
            if *n > 0 {
                o.push_str(&format!("H|{h}|{n}\n"));
            }
        }
        for (h, n) in self.window_hours.iter().enumerate() {
            if *n > 0 {
                o.push_str(&format!("K|{h}|{n}\n"));
            }
        }
        for h in &self.heals {
            o.push_str(&format!("W|{h}\n"));
        }
        let mut bw: Vec<_> = self.block_wins.iter().collect();
        bw.sort();
        for (k, n) in bw {
            o.push_str(&format!("BW|{}|{n}\n", esc(k)));
        }
        let mut bf: Vec<_> = self.block_fails.iter().collect();
        bf.sort();
        for (k, n) in bf {
            o.push_str(&format!("BF|{}|{n}\n", esc(k)));
        }
        let mut aff: Vec<_> = self.hourly_wins.iter().collect();
        aff.sort();
        for ((h, c), n) in aff {
            if *n > 0 {
                o.push_str(&format!("A|{h}|{}|{n}\n", esc(c)));
            }
        }
        o
    }

    pub fn from_text(s: &str) -> State {
        let mut st = State::default();
        for l in s.lines() {
            let p: Vec<&str> = l.splitn(4, '|').collect();
            match p.as_slice() {
                ["E", ts, k, d] => {
                    if let Ok(ts) = ts.parse() {
                        st.events.push_back(Event { ts, kind: (*k).into(), detail: (*d).into() });
                    }
                }
                ["R", ts] => {
                    if let Ok(t) = ts.parse() {
                        st.runs.push(t)
                    }
                }
                ["F", a, t] => {
                    if let Ok(t) = t.parse() {
                        st.failed.insert((*a).into(), t);
                    }
                }
                ["W", c, cnt] => {
                    if let Ok(cnt) = cnt.parse() {
                        st.carrier_wins.insert((*c).into(), cnt);
                    }
                }
                ["C", n] => {
                    if let Ok(n) = n.parse::<u32>() {
                        st.fail_streak = n.min(MAX_FAIL_STREAK);
                    }
                }
                ["X", c, n] => {
                    if let Ok(n) = n.parse::<u32>() {
                        st.carrier_fails.insert((*c).into(), n);
                    }
                }
                ["T", c, ms] => {
                    if let Ok(ms) = ms.parse::<u64>() {
                        st.ttr_ms.insert((*c).into(), ms);
                    }
                }
                ["W", n] => {
                    if let Ok(n) = n.parse::<u64>() {
                        st.record_heal(n);
                    }
                }
                ["BW", k, n] => {
                    if let Ok(n) = n.parse::<u32>() {
                        if st.block_wins.len() < 64 {
                            st.block_wins.insert((*k).into(), n.min(1000));
                        }
                    }
                }
                ["BF", k, n] => {
                    if let Ok(n) = n.parse::<u32>() {
                        if st.block_fails.len() < 64 {
                            st.block_fails.insert((*k).into(), n.min(1000));
                        }
                    }
                }
                ["K", h, n] => {
                    if let (Ok(h), Ok(n)) = (h.parse::<usize>(), n.parse::<u32>()) {
                        if h < 24 {
                            st.window_hours[h] = n.min(10_000);
                        }
                    }
                }
                ["H", h, n] => {
                    if let (Ok(h), Ok(n)) = (h.parse::<usize>(), n.parse::<u32>()) {
                        if h < 24 {
                            st.down_hours[h] = n;
                        }
                    }
                }
                ["A", h, c, n] => {
                    if let (Ok(h), Ok(n)) = (h.parse::<u8>(), n.parse::<u32>()) {
                        if h < 24 && n > 0 {
                            st.hourly_wins.insert((h, (*c).into()), n);
                        }
                    }
                }
                _ => {}
            }
        }
        while st.events.len() > HISTORY_CAP {
            st.events.pop_front();
        }
        st
    }

    pub fn load(path: &str) -> State {
        std::fs::read_to_string(path).map(|s| State::from_text(&s)).unwrap_or_default()
    }

    pub fn save(&self, path: &str) {
        let _ = crate::util::write_atomic(path, self.to_text().as_bytes(), 0o644);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Wait(String),
}

pub fn local_hour(now: u64, tz_offset_min: i64) -> u8 {
    (((now as i64 + tz_offset_min * 60).rem_euclid(86400)) / 3600) as u8
}

pub fn in_quiet(hour: u8, quiet: Option<(u8, u8)>) -> bool {
    match quiet {
        None => false,
        Some((a, b)) if a == b => false,
        Some((a, b)) if a < b => hour >= a && hour < b,
        Some((a, b)) => hour >= a || hour < b,
    }
}

/// Cooldown between runs: the configured base, doubled for every failed run in a row (up to 16x,
/// never above 6 h). When the whole network is down, hammering every carrier every 20 minutes
/// only burns the daily budget; backing off keeps runs for when something can actually change.
/// A base the operator set above the cap is kept unchanged.
pub fn effective_cooldown_min(base: u64, fail_streak: u32) -> u64 {
    if base >= MAX_COOLDOWN_MIN {
        return base;
    }
    base.saturating_mul(backoff_factor(fail_streak)).min(MAX_COOLDOWN_MIN)
}

/// 1, 2, 4, 8, 16 for 0..=4 (or more) failed runs in a row.
pub fn backoff_factor(fail_streak: u32) -> u64 {
    1u64 << fail_streak.min(MAX_BACKOFF_SHIFT)
}

/// What a path test says about the failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnosis {
    /// Every carrier was blocked: an uplink or country-wide outage. Switching cannot help.
    TotalBlackout,
    /// Some carriers got through and some did not: carrier-specific filtering. Switching helps.
    Selective,
    /// Every carrier answered but the tunnel is still down: suspect the Exit process or the
    /// session, not the network.
    AllReachable,
}

impl Diagnosis {
    pub fn describe(self) -> &'static str {
        match self {
            Diagnosis::TotalBlackout => "total blackout: every carrier is blocked, switching cannot help",
            Diagnosis::Selective => "selective block: some carriers still get through",
            Diagnosis::AllReachable => "all carriers reachable but tunnel down: check the Exit process/session",
        }
    }
}

pub fn diagnose(results: &[(String, Option<Duration>)]) -> Diagnosis {
    let ok = results.iter().filter(|(_, r)| r.is_some()).count();
    if ok == 0 {
        Diagnosis::TotalBlackout
    } else if ok == results.len() {
        Diagnosis::AllReachable
    } else {
        Diagnosis::Selective
    }
}

/// True while a freshly switched carrier is still on probation.
pub fn in_probation(switched_at: u64, now: u64) -> bool {
    now.saturating_sub(switched_at) < PROBATION_SECS
}

/// How long the tunnel must be down before a run starts. In a local hour where outages have
/// repeatedly happened (and which is among the three worst hours) the autopilot does not wait
/// the full configured time: it acts after half of it (never below 1 minute). With no history
/// this is exactly `base`.
pub fn adaptive_down_min(base: u64, st: &State, hour: u8) -> u64 {
    if base <= 1 {
        return base;
    }
    let base = learned_wait_min(base, &st.heals);
    let n = st.down_hours.get(hour as usize).copied().unwrap_or(0);
    if n < EARLY_SWITCH_MIN_OUTAGES {
        return base;
    }
    let is_top = st.top_down_hours(3).iter().any(|(h, _)| *h == hour);
    if is_top {
        (base / 2).max(1)
    } else {
        base
    }
}

/// Minutes to wait before acting, learned from how long past outages took to heal by themselves.
/// Needs at least 8 healed outages that were shorter than `base_min`; the wait becomes 1.5x their
/// 90th percentile (rounded up, at least 1 minute, never above `base_min`). If healed outages are
/// always over in about a minute, an outage that is still there after three is real and the
/// autopilot no longer sits through the full configured time. Never waits longer than configured.
pub fn learned_wait_min(base_min: u64, heals: &[u64]) -> u64 {
    if base_min <= 1 {
        return base_min;
    }
    let limit = base_min.saturating_mul(60);
    let mut short: Vec<u64> = heals.iter().copied().filter(|&s| s <= limit).collect();
    if short.len() < LEARNED_WAIT_MIN_SAMPLES {
        return base_min;
    }
    short.sort_unstable();
    let idx = ((short.len() * 9 + 9) / 10).saturating_sub(1).min(short.len() - 1);
    let p90 = short[idx];
    ((p90 * 3 / 2 + 59) / 60).clamp(1, base_min)
}

/// How often the canary probes. Defaults to `CANARY_EVERY_SECS`; when the network opened short
/// windows several times in the last 24 hours (canary hits in the history) it polls faster so the
/// next window is caught earlier.
pub fn canary_interval_secs(st: &State, now: u64) -> u64 {
    let hits = st.events.iter().filter(|e| e.kind == "canary" && now.saturating_sub(e.ts) <= 86_400).count();
    match hits {
        0 => CANARY_EVERY_SECS,
        1..=2 => 45,
        _ => 30,
    }
}

/// Canary interval for the current local hour: `canary_interval_secs`, but at most 30 s in an hour
/// where the network has opened at least twice before (short windows tend to recur at the same time
/// of day, and a window caught 30 s late may already be over).
pub fn canary_interval_at(l: &Limits, st: &State, now: u64) -> u64 {
    let base = canary_interval_secs(st, now);
    let hour = local_hour(now, l.tz_offset_min) as usize;
    if st.window_hours.get(hour).copied().unwrap_or(0) >= 2 {
        base.min(30)
    } else {
        base
    }
}

/// `base` scaled to 75..=125 % by `r`: probes must not run on an exact metronome, which would be
/// its own beacon pattern toward the exits.
pub fn jittered_secs(base: u64, r: u8) -> u64 {
    (base.saturating_mul(75 + (r % 51) as u64) / 100).max(1)
}

/// Should a run start now? Mirrors what an operator would check before touching a tunnel.
pub fn decide(l: &Limits, st: &State, now: u64, down_secs: u64, seen_up: bool) -> Verdict {
    if !seen_up {
        return Verdict::Wait("tunnel not seen up yet (still being set up)".into());
    }
    let need_min = adaptive_down_min(l.down_min, st, local_hour(now, l.tz_offset_min));
    let need = need_min * 60;
    if down_secs < need {
        return Verdict::Wait(format!("down for {} of {} minutes", down_secs / 60, need_min));
    }
    if in_quiet(local_hour(now, l.tz_offset_min), l.quiet) {
        return Verdict::Wait("quiet hours".into());
    }
    let cooldown = effective_cooldown_min(l.cooldown_min, st.fail_streak);
    let last_run = if st.bypass_cooldown { None } else { st.runs.iter().max() };
    if let Some(last) = last_run {
        let next = last.saturating_add(cooldown.saturating_mul(60));
        if now < next {
            let mins = (next - now).div_ceil(60);
            return Verdict::Wait(if st.fail_streak > 0 {
                format!("next run in {mins} minutes (backoff after {} failed runs)", st.fail_streak)
            } else {
                format!("next run in {mins} minutes")
            });
        }
    }
    let in_day = st.runs.iter().filter(|&&t| now.saturating_sub(t) < 86400).count() as u32;
    if in_day >= l.per_day {
        return Verdict::Wait(format!("daily limit reached ({}/{})", in_day, l.per_day));
    }
    Verdict::Run
}

/// Ranking score of one candidate (higher = try earlier). Parts: live health + intelligence
/// (selectable and up first), the autopilot's own win/fail rate, the rate in this time-of-day
/// block, the tunnel bandit's reward for the carrier, and how fast it usually comes up.
pub fn candidate_quality(l: &Limits, st: &State, now: u64, a: &str, snaps: &[crate::health::Snap]) -> i64 {
    let carrier = carrier_of(a);
    // Success rate (not raw win count): a carrier that keeps failing must not stay on top.
    let learned_bonus = ((st.carrier_rate(carrier) - 0.5) * 4800.0) as i64;
    // Carriers that historically came up faster after a switch get a small edge (0..300).
    let ttr_bonus = st.ttr_ms.get(carrier).map(|ms| (45_000i64 - (*ms).min(45_000) as i64) / 150).unwrap_or(0);
    // Same carrier, same time of day: censors often filter differently at night (-400..+400).
    let hour = local_hour(now, l.tz_offset_min);
    let block_bonus = ((st.block_rate(carrier, hour) - 0.5) * 800.0) as i64;
    // What the tunnel's own bandit learned from real dials (-600..+600); ignored when not finite.
    let hint_bonus = st
        .hints
        .get(carrier)
        .copied()
        .filter(|r| r.is_finite())
        .map(|r| ((r.clamp(0.0, 1.0) - 0.5) * 1200.0) as i64)
        .unwrap_or(0);
    let spare_bonus = match st.spare.get(a) {
        Some(t) if now.saturating_sub(*t) <= SPARE_FRESH_SECS => SPARE_BONUS,
        _ => 0,
    };
    let brain_bonus = crate::brain::carrier_bonus(carrier);
    // Burn-Clock: an endpoint range whose sessions tend to get burned (0 without evidence).
    let burn_bonus = crate::brain::burn_bonus(a, now);
    // Vanguard Wave (v0.40): closed-loop Regime FSM + 6D discounted contextual learner.
    let vanguard_bonus = crate::brain::vanguard_bonus(carrier);
    let hourly_bonus = st.hourly_affinity_bonus(hour, carrier);
    let failed_fam_exists = !st.failed.is_empty()
        && st.failed.iter().any(|(_, t)| now.saturating_sub(*t) < PENALTY_SECS);
    let my_fam = transport_family(carrier);
    let my_fam_failed = st
        .failed
        .iter()
        .any(|(fa, t)| now.saturating_sub(*t) < PENALTY_SECS && transport_family(carrier_of(fa)) == my_fam);
    let diversity_bonus = if failed_fam_exists && !my_fam_failed { 900 } else { 0 };
    // Layered DNS survival gating: keep slow DNS (badsaba) strictly last in normal internet,
    // and strongly promote it as soon as a blackout / wartime condition is detected.
    let blackout_mode = st.fail_streak >= 1
        || stats::CENSOR_REGIME.load(Relaxed) == 1
        || crate::brain::with_vanguard(|v| v.is_blackout_frozen());
    let dns_tier_bonus = if is_dns_survival_carrier(carrier) {
        if blackout_mode { 2_400 } else { -2_200 }
    } else {
        0
    };
    let learned_bonus = learned_bonus + ttr_bonus + block_bonus + hint_bonus + spare_bonus + hourly_bonus + diversity_bonus + brain_bonus + burn_bonus + vanguard_bonus + dns_tier_bonus;
    if let Some(s) = snaps.iter().find(|s| s.addr == a) {
        let intel = s.intel_score.unwrap_or(50.0);
        let sel_bonus = if s.selectable && s.up { 10_000 } else if s.up { 2_000 } else { 0 };
        let intel_term = (intel * 100.0) as i64;
        let health_term = (10_000.0 - s.composite_score.min(9_999.0)) as i64;
        sel_bonus + intel_term + learned_bonus + health_term / 10
    } else {
        learned_bonus
    }
}

/// Human-readable ranking, e.g. `udp 12300, tcp 9800`, written to the history so an operator can
/// see why a carrier was tried first.
pub fn explain_ranking(l: &Limits, st: &State, now: u64, ordered: &[String], snaps: &[crate::health::Snap]) -> String {
    ordered
        .iter()
        .map(|a| format!("{} {}", carrier_of(a), candidate_quality(l, st, now, a, snaps)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Allowed carriers only; a carrier that failed within 6 h goes last.
/// When health snapshots are provided, also ranks by composite health + intelligence score
/// so autopilot and the tunnel's own intelligence stay paired for switching.
pub fn order_candidates(l: &Limits, st: &State, now: u64, addrs: &[String]) -> Vec<String> {
    order_candidates_with_health(l, st, now, addrs, &[])
}

/// Same as `order_candidates` but prefers exits that health/intelligence currently rank higher.
pub fn order_candidates_with_health(
    l: &Limits,
    st: &State,
    now: u64,
    addrs: &[String],
    snaps: &[crate::health::Snap],
) -> Vec<String> {
    let mut ok: Vec<String> = addrs
        .iter()
        .filter(|a| l.allowed.is_empty() || l.allowed.iter().any(|c| c == carrier_of(a)))
        .cloned()
        .collect();
    let penalised = |a: &String| st.failed.get(a).is_some_and(|t| now.saturating_sub(*t) < PENALTY_SECS);

    let quality = |a: &String| candidate_quality(l, st, now, a, snaps);

    // Penalised last, then higher quality first. The key is computed once per candidate (the old
    // comparator recomputed the whole score on every comparison); the sort stays stable.
    ok.sort_by_cached_key(|a| (penalised(a), std::cmp::Reverse(quality(a))));
    ok
}

/// Builds a staggered parallel shadow-race schedule across orthogonal transport families.
pub fn plan_shadow_race(ordered_candidates: &[String], stagger_ms: u64, max_racers: usize) -> Vec<(String, Duration)> {
    let cap = max_racers.clamp(1, 8);
    let step = stagger_ms.clamp(50, 1_000);
    let mut seen_families = std::collections::HashSet::new();
    let mut primary = Vec::new();
    let mut backup = Vec::new();
    for addr in ordered_candidates {
        let fam = transport_family(carrier_of(addr));
        if seen_families.insert(fam) {
            primary.push(addr.clone());
        } else {
            backup.push(addr.clone());
        }
    }
    primary
        .into_iter()
        .chain(backup)
        .take(cap)
        .enumerate()
        .map(|(i, a)| (a, Duration::from_millis((i as u64).saturating_mul(step))))
        .collect()
}

/// Fastest first among path-test results; failures are dropped.
pub fn rank_path_test(results: Vec<(String, Option<Duration>)>) -> Vec<String> {
    rank_path_test_with_health(results, &[])
}

/// Path-test ranking with optional intelligence tie-break from health snaps.
pub fn rank_path_test_with_health(
    results: Vec<(String, Option<Duration>)>,
    snaps: &[crate::health::Snap],
) -> Vec<String> {
    // Effective cost in ms = measured RTT minus an intelligence credit of up to 40 ms. A single
    // total-order key (stable sort) so the comparator is always consistent; the old exact-RTT
    // tie-break practically never fired because two Durations are almost never equal.
    let mut good: Vec<(String, i64)> = results
        .into_iter()
        .filter_map(|(a, r)| {
            r.map(|d| {
                let credit_ms = snaps
                    .iter()
                    .find(|s| s.addr == a)
                    .and_then(|s| s.intel_score)
                    .filter(|sc| sc.is_finite())
                    .map(|sc| (sc.clamp(0.0, 100.0) * 0.4) as i64)
                    .unwrap_or(0);
                let rtt_ms = d.as_millis().min(i64::MAX as u128) as i64;
                (a, rtt_ms - credit_ms)
            })
        })
        .collect();
    good.sort_by_key(|(_, cost)| *cost);
    good.into_iter().map(|(a, _)| a).collect()
}

/// RTT credit (ms) a learned quality score is worth in the path-test ranking.
pub fn learned_credit_ms(quality: i64) -> i64 {
    (quality / QUALITY_MS_DIVISOR).clamp(-MAX_QUALITY_CREDIT_MS, MAX_QUALITY_CREDIT_MS)
}

/// Path-test ranking in which everything the autopilot has learned gets a vote. The plain
/// `rank_path_test*` functions sort by RTT only, which silently throws away the win rates, the
/// time-of-day statistics, the bandit, the circuit breakers and the penalties that
/// `candidate_quality` computed for the very same candidates. Here the cost of a carrier that
/// answered is `rtt_ms - learned_credit_ms(quality)`, plus `PENALISED_COST_MS` when it failed
/// recently; lowest cost first, blocked carriers dropped, ties keep their incoming order.
pub fn rank_path_test_learned<Q, P>(results: Vec<(String, Option<Duration>)>, quality: Q, penalised: P) -> Vec<String>
where
    Q: Fn(&str) -> i64,
    P: Fn(&str) -> bool,
{
    let mut good: Vec<(String, i64)> = results
        .into_iter()
        .filter_map(|(a, r)| {
            r.map(|d| {
                let rtt_ms = d.as_millis().min(i64::MAX as u128) as i64;
                let mut cost = rtt_ms - learned_credit_ms(quality(a.as_str()));
                if penalised(a.as_str()) {
                    cost += PENALISED_COST_MS;
                }
                (a, cost)
            })
        })
        .collect();
    good.sort_by_key(|(_, cost)| *cost);
    good.into_iter().map(|(a, _)| a).collect()
}

/// Address the tunnel is using right now: the forced one, else the healthiest exit that is up.
fn current_addr(exits: &Exits, snap: &[crate::health::Snap]) -> Option<String> {
    if let Some(f) = exits.forced() {
        return Some(f);
    }
    snap.iter()
        .filter(|s| s.up)
        .min_by(|a, b| a.composite_score.total_cmp(&b.composite_score))
        .map(|s| s.addr.clone())
}

fn traffic_total() -> i64 {
    stats::BYTES_DOWN.load(Relaxed) as i64
}

fn traffic_up_total() -> i64 {
    stats::BYTES_UP.load(Relaxed) as i64
}

/// Voluntary failover while the tunnel is still up (brownout, burn-clock rotation). Probes every
/// other configured address, moves to the best one that answers (learned ranking) and rolls back
/// when it does not come up within the verify window. Returns the new address, or why nothing
/// was switched. Does not count as an autopilot "run" (no cooldown, no daily budget): the
/// Thrash-Guard switch ledger and `VOLUNTARY_DWELL_SECS` limit it instead.
async fn voluntary_switch<F, Fut>(
    exits: &Arc<Exits>,
    l: &Limits,
    st: &mut State,
    probe: &Arc<F>,
    all_addrs: &[String],
    current: &str,
    now: u64,
) -> Result<String, String>
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = anyhow::Result<Duration>> + Send + 'static,
{
    let health_snaps = exits.snapshot();
    let cands: Vec<String> = order_candidates_with_health(l, st, now, all_addrs, &health_snaps)
        .into_iter()
        .filter(|a| a.as_str() != current)
        .collect();
    if cands.is_empty() {
        return Err("no other carrier configured".to_string());
    }
    let mut hs = Vec::new();
    for a in cands.iter().cloned() {
        let p = Arc::clone(probe);
        let a2 = a.clone();
        let jit = crate::util::rand_range(0, 250) as u64;
        hs.push((
            a,
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(jit)).await;
                tokio::time::timeout(Duration::from_secs(10), p(a2)).await
            }),
        ));
    }
    let mut res: Vec<(String, Option<Duration>)> = Vec::new();
    for (a, h) in hs {
        let r = match h.await {
            Ok(Ok(Ok(d))) => Some(d),
            _ => None,
        };
        res.push((a, r));
    }
    for (a, r) in res.iter() {
        crate::brain::observe_probe(a, r.is_some());
    }
    let ranked = {
        let st_ro: &State = st;
        rank_path_test_learned(
            res,
            |a: &str| candidate_quality(l, st_ro, now, a, &health_snaps),
            |a: &str| st_ro.failed.get(a).is_some_and(|t| now.saturating_sub(*t) < PENALTY_SECS),
        )
    };
    let best = match ranked.into_iter().next() {
        Some(b) => b,
        None => return Err("no other carrier answered".to_string()),
    };
    let c = carrier_of(&best);
    let f: &F = &**probe;
    let prev = exits.forced();
    exits.force(Some(best.clone()));
    let started = Instant::now();
    let deadline = started + st.verify_for(l.verify, c);
    let mut connected = false;
    while Instant::now() < deadline {
        tokio::time::sleep(l.tick.min(Duration::from_secs(3))).await;
        if exits.fresh_up(&best) {
            connected = true;
            break;
        }
        if let Ok(Ok(d)) = tokio::time::timeout(Duration::from_secs(10), f(best.clone())).await {
            exits.ok(&best, d);
        }
    }
    let t_end = now_unix();
    let h_now = local_hour(t_end, l.tz_offset_min);
    if connected {
        st.record_win(c, started.elapsed());
        st.record_block(c, true, h_now);
        st.record_hourly_win(h_now, c);
        st.failed.remove(&best);
        crate::brain::record_switch_outcome(c, true, 1.0, 0.85, false, t_end);
        crate::brain::thrash_success(c, t_end);
        crate::brain::thrash_note_switch(t_end);
        Ok(best)
    } else {
        exits.force(prev);
        st.failed.insert(best.clone(), t_end);
        st.record_fail(c);
        st.record_block(c, false, h_now);
        crate::brain::record_switch_outcome(c, false, 0.0, 0.0, false, t_end);
        crate::brain::thrash_failure(c, t_end);
        Err(format!("{c} did not come up; previous choice restored"))
    }
}

/// Formats rich Persian + English Telegram notifications explaining what happened,
/// what action Autopilot/Intelligence took, and live link telemetry.
pub fn format_autopilot_telegram(kind: &str, msg: &str) -> Option<String> {
    let (icon, title_fa, should_send) = match kind {
        "down" => ("🚨", "قطعی تونل شناسایی شد", true),
        "switched" => ("🔄", "جابجایی خودکار تونل انجام شد", true),
        "voluntary" => ("⚡", "جابجایی پیشگیرانه (کاهش سرعت / Brownout / Rotate)", true),
        "flapped" => ("⚠️", "ناپایداری و جریمه کریر (Flapping)", true),
        "failed" => ("❌", "تلاش جابجایی ناموفق بود (برگشت به مسیر قبلی)", true),
        "canary" => ("📡", "مسیر دوباره باز شد (Canary)", true),
        "recovered" => ("✅", "تونل پایدار و متصل شد", true),
        "self_heal" => ("🛠️", "بازیابی خودکار سرویس / خودترمیمی", true),
        "brownout" => ("🟠", "هشدار خفگی و افت سرعت لینک (Brownout)", true),
        "thrash" => ("🛡️", "مدارشکن حفاظتی کریر فعال شد (Thrash-Guard)", true),
        "brain" | "omega" => {
            let critical = msg.contains("blackout")
                || msg.contains("regime")
                || msg.contains("badsaba")
                || msg.contains("survival")
                || msg.contains("strangled");
            ("🧠", "تصمیم هسته هوش شبکه (Brain / Vanguard)", critical)
        }
        _ => ("ℹ️", "گزارش اتوپایلت", false),
    };
    if !should_send {
        return None;
    }
    let rtt_ms = stats::NLP_LINK_RTT_MS.load(Relaxed);
    let loss_pct = (stats::NLP_LINK_LOSS_PER_MILLE.load(Relaxed) as f64) / 10.0;
    let resets = stats::NLP_LINK_RESETS_LAST_MIN.load(Relaxed);
    let streams = stats::STREAMS_ACTIVE.load(Relaxed);
    let censor = match crate::censor::CensorMonitor::global().lock() {
        Ok(g) => g.confirmed_regime(),
        Err(e) => e.into_inner().confirmed_regime(),
    };
    let vanguard = crate::brain::with_vanguard(|v| v.regime().as_str());
    Some(format!(
        "{icon} پیوند اتوپایلت | {title_fa}

         📌 شرح رویداد و اقدام انجام‌شده:
         • [{kind}] {msg}

         📊 وضعیت زنده شبکه:
         • فیلترینگ: {} ({})
         • هوش Vanguard: {vanguard}
         • RTT: {rtt_ms}ms | Loss: {loss_pct:.1}% | Resets/m: {resets} | Streams: {streams}",
        censor.title_fa(),
        censor.as_str()
    ))
}

#[cfg(test)]
mod peyvand_gost_telegram_tests {
    use super::*;

    #[test]
    fn actionable_telegram_for_peyvand_gost_and_frp_switches_and_recoveries() {
        let switched = format_autopilot_telegram(
            "switched",
            "moved to peyvand-gost-relay-tls (old -> peyvand-gost-relay-tls) RTT=42 Loss=1.0 Goodput=120 Regime=near-blackout",
        )
        .unwrap();
        assert!(switched.contains("peyvand-gost-relay-tls"));
        assert!(switched.contains("old -> peyvand-gost-relay-tls"));
        let frp = format_autopilot_telegram("switched", "frp-stealth-tls old -> frp-stealth-tls").unwrap();
        assert!(frp.contains("frp-stealth-tls"));
        let recovered = format_autopilot_telegram("recovered", "peyvand-gost-relay-quic route recovered").unwrap();
        assert!(recovered.contains("peyvand-gost-relay-quic"));
        let error = format_autopilot_telegram("failed", "frp-quic error").unwrap();
        assert!(error.contains("frp-quic"));
    }
}

/// The runner. `probe(addr)` must do a real dial + handshake and return its duration.

/// Self-healing recovery for a live tunnel whose network paths are reachable but its
/// encrypted session is stuck. Clears sticky carrier penalties, releases any forced bad
/// choice, and restores the healthiest automatically selected carrier. Process-level crashes
/// are covered by generated `Restart=always` systemd units + explicit menu recovery; an
/// unexpected *drop* is covered by the normal down/failover path above.
pub fn apply_self_healing_reset(exits: &Arc<Exits>, st: &mut State, _now: u64, reason: &str) {
    st.failed.clear();
    st.fail_streak = 0;
    st.spare.retain(|_, t| _now.saturating_sub(*t) <= SPARE_FRESH_SECS);
    st.bypass_cooldown = true;
    exits.force(None);
    crate::transport_engine::TransportRegistry::global().force_reselect(std::time::Instant::now());
    st.push("self_heal", reason);
}

pub async fn run<F, Fut>(exits: Arc<Exits>, l: Limits, state_path: Option<String>, alerts: Option<Arc<Alerts>>, probe: F)
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = anyhow::Result<Duration>> + Send + 'static,
{
    let probe = Arc::new(probe);
    let mut st = state_path.as_deref().map(State::load).unwrap_or_default();
    let seeded = st.apply_pair_seed(PAIR_SEED_PATH);
    if seeded > 0 {
        eprintln!("[autopilot] seeded {seeded} carrier prior(s) from {PAIR_SEED_PATH}");
    }
    // Adaptive core: load what Mayfly / Cartographer / Prism / Ladder learned before
    crate::brain::init(state_path.as_deref());
    let save = |st: &State| {
        if let Some(p) = &state_path {
            st.save(p);
        }
    };
    let say = |kind: &str, msg: &str| {
        let alerts = alerts.clone();
        let line = format!("[autopilot] {kind}: {msg}");
        eprintln!("{line}");
        if let Some(a) = alerts {
            if let Some(rich) = format_autopilot_telegram(kind, msg) {
                a.send(&rich);
            }
        }
    };
    let (mut down_since, mut seen_up, mut was_down, mut last_traffic) = (None::<Instant>, false, false, traffic_total());
    let mut last_wait = String::new();
    let mut next_canary_at = 0u64;
    let spare_enabled = std::env::var("PEYVAND_AUTOPILOT_SPARE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut next_spare_at = 0u64;
    // (address, unix time) of the last switch this runner made; used to catch flapping.
    let mut last_switch: Option<(String, u64)> = None;
    // v0.39 Burn-Clock bookkeeping: the address whose session is being timed, and a session that
    // just ended whose cause (burned or not) is decided once the path test has run.
    let mut timed_addr: Option<String> = None;
    let mut pending_end: Option<(String, u64)> = None;
    // v0.39 opt-ins that move a tunnel which is still up (both off by default).
    let brownout_act = std::env::var("PEYVAND_AUTOPILOT_BROWNOUT").map(|v| v.eq_ignore_ascii_case("act")).unwrap_or(false);
    let rotate_enabled = std::env::var("PEYVAND_AUTOPILOT_ROTATE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut next_voluntary_at = 0u64;
    let mut quality_drop = QualityDropDetector::new();
    let mut next_dns_upgrade_at = 0u64;
    let mut dns_upgrade_hits: HashMap<String, u8> = HashMap::new();
    let mut last_traffic_up = traffic_up_total();
    let all_addrs: Vec<String> = exits.snapshot().into_iter().map(|s| s.addr).collect();
    if !l.monitor_only && all_addrs.len() < 2 {
        eprintln!("[autopilot] WARNING: only one --exit configured; give one --exit per carrier (tcp, sbsx://, udp://, ktunnel://) so there is something to switch to");
    }
    if l.monitor_only {
        eprintln!("[autopilot] monitor only: alerts on down/up, no carrier switching");
    } else {
        eprintln!(
        "[autopilot] on: down>{}m cooldown {}m max {}/day path-test={} carriers={:?}",
        l.down_min, l.cooldown_min, l.per_day, l.path_test,
        if l.allowed.is_empty() { vec!["all".to_string()] } else { l.allowed.clone() }
        );
    }
    loop {
        tokio::time::sleep(l.tick).await;
        let snap = exits.snapshot();
        let t = traffic_total();
        let delta_bytes = t.saturating_sub(last_traffic).max(0) as f64;
        let moving = t != last_traffic;
        last_traffic = t;
        let tu = traffic_up_total();
        let delta_up = tu.saturating_sub(last_traffic_up).max(0) as f64;
        last_traffic_up = tu;
        // Global byte counters can move on a different exit; only a fresh successful link
        // on the active/forced carrier may suppress outage handling.
        let forced = exits.forced();
        let active_addr = forced.filter(|a| snap.iter().any(|s| &s.addr == a))
            .or_else(|| snap.iter().find(|s| s.up).map(|s| s.addr.clone()));
        let active_up = active_addr.as_deref().map(|a| exits.fresh_up(a)).unwrap_or(false);
        let up = active_up || (active_addr.is_none() && moving);
        let tick_now = now_unix();
        for m in crate::brain::tick(tick_now, up) {
            say("brain", &m);
        }
        let tick_secs = l.tick.as_secs_f64().max(1.0);
        let goodput_kbps = (delta_bytes * 8.0) / (tick_secs * 1000.0);
        let up_kbps = (delta_up * 8.0) / (tick_secs * 1000.0);
        let rtt_ms = stats::NLP_LINK_RTT_MS.load(Relaxed) as f64;
        let rst_per_min = stats::NLP_LINK_RESETS_LAST_MIN.load(Relaxed) as f64;
        let loss_pct = (stats::NLP_LINK_LOSS_PER_MILLE.load(Relaxed) as f64) / 10.0;
        let regime = match crate::censor::CensorMonitor::global().lock() {
            Ok(g) => g.confirmed_regime(),
            Err(e) => e.into_inner().confirmed_regime(),
        };
        let omega_sample = crate::cusum::CusumSample {
            rtt_ms,
            goodput_kbps,
            rst_per_min,
        };
        for m in crate::brain::omega_tick(omega_sample, regime, loss_pct, up, tick_now) {
            say("omega", &m);
        }
        // v0.39 Brownout Sentinel: an "up" tunnel that is being throttled is reported here.
        let bo_tick = crate::brownout::Tick {
            goodput_kbps,
            up_kbps,
            rtt_ms,
            loss_pct,
            rst_per_min,
            streams: stats::STREAMS_ACTIVE.load(Relaxed),
        };
        if let Some(m) = crate::brain::brownout_observe(bo_tick, tick_now) {
            say("brownout", &m);
        }
        if up {
            // Hot spares: while all is well, find out which carriers would answer right now.
            if spare_enabled && !l.monitor_only && now_unix() >= next_spare_at && crate::brain::emission_allow(now_unix()) {
                next_spare_at = now_unix() + jittered_secs(SPARE_CHECK_SECS, crate::util::rand_bytes::<1>()[0]);
                let mut hs = Vec::new();
                for a in all_addrs.clone() {
                    let (p, a2) = (probe.clone(), a.clone());
                    hs.push((a, tokio::spawn(async move { tokio::time::timeout(Duration::from_secs(10), p(a2)).await })));
                }
                for (a, h) in hs {
                    if let Ok(Ok(Ok(d))) = h.await {
                        let c = carrier_of(&a);
                        crate::brain::observe_probe(&a, true);
                        crate::intelligence::record_global_carrier_outcome(c, true, d.as_secs_f64() * 1000.0, 0.0);
                        st.spare.insert(a, now_unix());
                    } else {
                        let c = carrier_of(&a);
                        crate::brain::observe_probe(&a, false);
                        crate::intelligence::record_global_carrier_outcome(c, false, 999.0, 100.0);
                    }
                }
            }
            // v0.39 Burn-Clock: time the session of whatever carrier carries the tunnel now.
            if let Some((old, at)) = pending_end.take() {
                // the outage healed without a switch: the network cut the session only briefly
                crate::brain::burn_end(&old, at, false);
            }
            let cur_addr = current_addr(&exits, &snap);
            let active_jitter_ms = cur_addr
                .as_deref()
                .and_then(|a| snap.iter().find(|s| s.addr == a))
                .map(|s| s.jitter_ms)
                .unwrap_or(0.0);
            let quality_drop_detected = quality_drop.observe(QualitySample {
                reachable: true,
                loss_pct,
                rtt_ms,
                jitter_ms: active_jitter_ms,
                goodput_kbps,
                streams_active: stats::STREAMS_ACTIVE.load(Relaxed).max(0) as u32,
            }) == QualityEvent::Drop;
            if timed_addr != cur_addr {
                if let Some(old) = timed_addr.take() {
                    crate::brain::burn_end(&old, tick_now, false);
                }
                if let Some(c) = &cur_addr {
                    crate::brain::burn_start(c, tick_now);
                }
                timed_addr = cur_addr.clone();
            }
            // v0.39 voluntary failover while the tunnel still works: a strangled tunnel (opt-in
            // `PEYVAND_AUTOPILOT_BROWNOUT=act`) or a session at its learned burn age (opt-in
            // `PEYVAND_AUTOPILOT_ROTATE=on`). Never in the tick the tunnel just recovered.
            if !was_down && !l.monitor_only && tick_now >= next_voluntary_at {
                let strangled = brownout_act && crate::brain::brownout_strangled_secs(tick_now) >= BROWNOUT_ACT_SECS;
                let rotate = rotate_enabled && timed_addr.as_deref().is_some_and(|a| crate::brain::burn_should_rotate(a, tick_now));
                if (strangled || rotate || quality_drop_detected)
                    && crate::brain::thrash_switch_ok(tick_now, VOLUNTARY_DWELL_SECS)
                    && crate::brain::emission_allow(tick_now)
                {
                    next_voluntary_at = tick_now + VOLUNTARY_RETRY_SECS;
                    if let Some(cur) = cur_addr.clone() {
                        let why = if quality_drop_detected { "quality-drop" } else if strangled { "brownout" } else { "burn-clock" };
                        match voluntary_switch(&exits, &l, &mut st, &probe, &all_addrs, &cur, tick_now).await {
                            Ok(new_addr) => {
                                if strangled {
                                    st.failed.insert(cur.clone(), tick_now);
                                    st.record_fail(carrier_of(&cur));
                                    crate::brain::thrash_failure(carrier_of(&cur), tick_now);
                                }
                                last_switch = Some((new_addr.clone(), now_unix()));
                                let m = format!("{why}: moved {} -> {}", carrier_of(&cur), carrier_of(&new_addr));
                                st.push("voluntary", &m);
                                save(&st);
                                say("voluntary", &m);
                            }
                            Err(e) => {
                                let m = format!("{why}: not switched ({e})");
                                st.push("voluntary", &m);
                                save(&st);
                                say("voluntary", &m);
                            }
                        }
                    }
                }
            }
            // Auto-Upgrade out of DNS Survival (anti-flap): while surviving on badsaba://,
            // probe fast carriers in the background and return ONLY after 2 consecutive healthy hits,
            // without penalizing badsaba (it saved the tunnel during blackout).
            if !was_down && !l.monitor_only && tick_now >= next_dns_upgrade_at {
                if let Some(cur) = cur_addr.as_deref() {
                    if is_dns_survival_carrier(carrier_of(cur)) && crate::brain::emission_allow(tick_now) {
                        next_dns_upgrade_at = tick_now + jittered_secs(DNS_UPGRADE_CHECK_SECS, crate::util::rand_bytes::<1>()[0]);
                        let fast_addrs: Vec<String> = order_candidates_with_health(&l, &st, tick_now, &all_addrs, &snap)
                            .into_iter()
                            .filter(|a| !is_dns_survival_carrier(carrier_of(a)))
                            .collect();
                        let mut hs = Vec::new();
                        for a in fast_addrs {
                            let (p, a2) = (probe.clone(), a.clone());
                            let jit = crate::util::rand_range(0, 250) as u64;
                            hs.push((a, tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(jit)).await;
                                tokio::time::timeout(Duration::from_secs(10), p(a2)).await
                            })));
                        }
                        let mut promoted: Option<(String, Duration)> = None;
                        for (a, h) in hs {
                            if let Ok(Ok(Ok(d))) = h.await {
                                crate::brain::observe_probe(&a, true);
                                let hits = dns_upgrade_hits.entry(a.clone()).or_insert(0);
                                *hits = hits.saturating_add(1);
                                if *hits >= DNS_UPGRADE_CONFIRM_HITS {
                                    if promoted.as_ref().map_or(true, |(_, bd)| d < *bd) {
                                        promoted = Some((a, d));
                                    }
                                }
                            } else {
                                crate::brain::observe_probe(&a, false);
                                dns_upgrade_hits.insert(a, 0);
                            }
                        }
                        if let Some((best_fast, _)) = promoted {
                            let c_fast = carrier_of(&best_fast);
                            let prev_choice = exits.forced();
                            exits.force(Some(best_fast.clone()));
                            let started = Instant::now();
                            let deadline = started + st.verify_for(l.verify, c_fast);
                            let mut ok_fast = false;
                            while Instant::now() < deadline {
                                tokio::time::sleep(l.tick.min(Duration::from_secs(3))).await;
                                if exits.fresh_up(&best_fast) {
                                    ok_fast = true;
                                    break;
                                }
                                if let Ok(Ok(d)) = tokio::time::timeout(Duration::from_secs(10), probe(best_fast.clone())).await {
                                    exits.ok(&best_fast, d);
                                }
                            }
                            if ok_fast {
                                let t_up = now_unix();
                                st.record_win(c_fast, started.elapsed());
                                st.record_block(c_fast, true, local_hour(t_up, l.tz_offset_min));
                                st.failed.remove(&best_fast);
                                dns_upgrade_hits.clear();
                                last_switch = Some((best_fast.clone(), t_up));
                                let msg = format!("internet restored: upgraded from {} -> {} ({})", carrier_of(cur), c_fast, best_fast);
                                st.push("dns_upgrade", &msg);
                                save(&st);
                                say("dns_upgrade", &msg);
                            } else {
                                exits.force(prev_choice);
                                dns_upgrade_hits.insert(best_fast, 0);
                            }
                        }
                    } else {
                        dns_upgrade_hits.clear();
                    }
                }
            }
            if was_down {
                if let Some(t) = down_since {
                    st.record_heal(t.elapsed().as_secs());
                }
                st.fail_streak = 0;
                st.push("recovered", "tunnel is up again");
                save(&st);
                say("recovered", "tunnel is up again");
            }
            seen_up = true;
            was_down = false;
            down_since = None;
            last_wait.clear();
            continue;
        }
        let since = *down_since.get_or_insert_with(Instant::now);
        if !was_down && seen_up {
            was_down = true;
            say("down", "no carrier is answering");
            let t_now = now_unix();
            st.record_down_hour(local_hour(t_now, l.tz_offset_min));
            quality_drop.reset(); // a hard outage is handled by failover, not quality-drop hysteresis
            if let Some((addr, at)) = last_switch.take() {
                if in_probation(at, t_now) {
                    let c = carrier_of(&addr);
                    st.record_fail(c);
                    st.record_block(c, false, local_hour(t_now, l.tz_offset_min));
                    crate::brain::record_switch_outcome(c, true, 0.15, 0.10, true, t_now);
                    st.failed.insert(addr.clone(), t_now);
                    // a carrier that works for seconds and is then cut is a burned endpoint
                    crate::brain::burn_end(&addr, t_now, true);
                    if let Some(m) = crate::brain::thrash_failure(c, t_now) {
                        say("thrash", &m);
                    }
                    let m = format!("{c} dropped again {}s after the switch; penalised", t_now.saturating_sub(at));
                    st.push("flapped", &m);
                    say("flapped", &m);
                }
            }
            // the session ends here; whether the network burned it is decided after the path test
            if let Some(old) = timed_addr.take() {
                pending_end = Some((old, t_now));
            }
            save(&st);
        }
        let now = now_unix();
        match decide(&l, &st, now, since.elapsed().as_secs(), seen_up) {
            Verdict::Wait(why) => {
                let bucket = why.split(" of ").next().unwrap_or("").to_string();
                if bucket != last_wait {
                    eprintln!("[autopilot] waiting: {why}");
                    last_wait = bucket;
                }
                // Canary: during a cooldown, keep checking whether anything answers again.
                if !l.monitor_only && why.starts_with("next run in") && now >= next_canary_at && crate::brain::emission_allow(now) {
                    next_canary_at = now + jittered_secs(canary_interval_at(&l, &st, now), crate::util::rand_bytes::<1>()[0]);
                    let mut hs = Vec::new();
                    for a in all_addrs.clone() {
                        let (p, a2) = (probe.clone(), a.clone());
                        hs.push((a, tokio::spawn(async move { tokio::time::timeout(Duration::from_secs(10), p(a2)).await })));
                    }
                    let mut alive: Option<String> = None;
                    for (a, h) in hs {
                        if let Ok(Ok(Ok(_))) = h.await {
                            if alive.is_none() {
                                alive = Some(a);
                            }
                        }
                    }
                    if let Some(a) = alive {
                        st.bypass_cooldown = true;
                        st.record_window(local_hour(now, l.tz_offset_min));
                        let m = format!("{} answers again; cooldown skipped", carrier_of(&a));
                        st.push("canary", &m);
                        save(&st);
                        say("canary", &m);
                    }
                }
            }
            Verdict::Run if l.monitor_only => {}
            Verdict::Run => {
                st.bypass_cooldown = false;
                // Pair with live health + path intelligence so switching prefers the best exits.
                let health_snaps = exits.snapshot();
                st.prune_failed(now);
                // Let the tunnel's own bandit vote too (needs a few real observations per carrier).
                st.hints.clear();
                for a in &all_addrs {
                    let c = carrier_of(a);
                    if let Some((r, n)) = crate::intelligence::global_carrier_reward(c) {
                        if n >= 3 {
                            st.hints.insert(c.to_string(), r);
                        }
                    }
                }
                let cands = order_candidates_with_health(&l, &st, now, &all_addrs, &health_snaps);
                st.push("ranking", &explain_ranking(&l, &st, now, &cands, &health_snaps));
                st.runs.push(now);
                st.runs.retain(|&r| now.saturating_sub(r) < 86400 * 2);
                if cands.is_empty() {
                    st.push("skipped", "no allowed carrier configured");
                    save(&st);
                    say("skipped", "no allowed carrier configured");
                    continue;
                }
                // 2. path test (or configured order)
                let mut diag_all_reachable = false;
                let mut order = if l.path_test {
                    let mut hs = Vec::new();
                    for a in cands.clone() {
                        let (p, a2) = (probe.clone(), a.clone());
                        let p_timeout = if is_dns_survival_carrier(carrier_of(&a)) { 15 } else { 10 };
                        // 0..250 ms apart: probes toward every Exit must not leave in one burst
                        let jit = crate::util::rand_range(0, 250) as u64;
                        hs.push((
                            a,
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(jit)).await;
                                tokio::time::timeout(Duration::from_secs(p_timeout), p(a2)).await
                            }),
                        ));
                    }
                    let mut res = Vec::new();
                    for (a, h) in hs {
                        let r = match h.await {
                            Ok(Ok(Ok(d))) => Some(d),
                            _ => None,
                        };
                        res.push((a, r));
                    }
                    let detail: Vec<String> = res
                        .iter()
                        .map(|(a, r)| match r {
                            Some(d) => format!("{} {}ms", carrier_of(a), d.as_millis()),
                            None => format!("{} blocked", carrier_of(a)),
                        })
                        .collect();
                    st.push("path_test", &detail.join(", "));
                    for (a, r) in res.iter() {
                        crate::brain::observe_probe(a, r.is_some());
                    }
                    let diag = diagnose(&res);
                    let surv_diag = diagnose_survival(&res);
                    st.push("diagnosis", diag.describe());
                    if diag == Diagnosis::AllReachable && !l.monitor_only {
                        apply_self_healing_reset(
                            &exits,
                            &mut st,
                            now,
                            "all carriers reachable but session stuck; cleared sticky penalties; reconnecting best carrier",
                        );
                        say("self_heal", "all carriers reachable but session stuck; reconnecting best carrier");
                        diag_all_reachable = true;
                    }
                    if surv_diag == SurvivalDiagnosis::DnsSurvivalOnly {
                        st.push("wartime_dns", surv_diag.describe());
                        say("wartime_dns", surv_diag.describe());
                    }
                    // Burn-Clock: a session that ended and whose address is now blocked while other
                    // carriers answer was burned; with a total blackout it was only cut off.
                    if let Some((old, at)) = pending_end.take() {
                        let blocked = res.iter().any(|(a, r)| *a == old && r.is_none());
                        crate::brain::burn_end(&old, at, blocked && diag == Diagnosis::Selective);
                    }
                    // Thrash-Guard learns from a selective block only (a blackout says nothing).
                    if diag == Diagnosis::Selective {
                        for (a, r) in res.iter() {
                            let c = carrier_of(a);
                            let m = if r.is_some() { crate::brain::thrash_success(c, now) } else { crate::brain::thrash_failure(c, now) };
                            if let Some(m) = m {
                                st.push("thrash", &m);
                            }
                        }
                    }
                    // Let everything the autopilot learned vote next to the measured RTT (plus the
                    // intelligence credit through `candidate_quality`'s health term).
                    let ranked = rank_path_test_learned(
                        res,
                        |a: &str| candidate_quality(&l, &st, now, a, &health_snaps),
                        |a: &str| st.failed.get(a).is_some_and(|t| now.saturating_sub(*t) < PENALTY_SECS),
                    );
                    if ranked.is_empty() {
                        st.bump_streak();
                        let m = format!(
                            "no allowed carrier got through the path test ({}); next run waits {} min",
                            diag.describe(),
                            effective_cooldown_min(l.cooldown_min, st.fail_streak)
                        );
                        st.push("failed", &m);
                        save(&st);
                        say("failed", &m);
                        continue;
                    }
                    ranked
                } else {
                    if let Some((old, at)) = pending_end.take() {
                        crate::brain::burn_end(&old, at, false);
                    }
                    cands
                };
                if diag_all_reachable {
                    order = order_candidates_with_health(&l, &st, now, &all_addrs, &health_snaps);
                }
                // 3. move, verify with bounded per-try and total-run deadlines, roll back
                let mut tried = Vec::new();
                let mut done = false;
                let run_deadline = Instant::now() + Duration::from_secs(RUN_DEADLINE_SECS);
                for a in order.into_iter().take(MAX_TRIES_PER_RUN) {
                    if Instant::now() >= run_deadline {
                        st.push("run_timeout", "autopilot run deadline reached before all candidates");
                        break;
                    }
                    let prev = exits.forced();
                    exits.force(Some(a.clone()));
                    let try_started = Instant::now();
                    let deadline = (try_started + st.verify_for(l.verify, carrier_of(&a))).min(run_deadline);
                    let mut connected = false;
                    while Instant::now() < deadline {
                        tokio::time::sleep(l.tick.min(Duration::from_secs(1))).await;
                        if exits.fresh_up(&a) {
                            connected = true;
                            break;
                        }
                        // the dialers only retry after their backoff; nudge a real attempt
                        if let Ok(Ok(d)) = tokio::time::timeout(Duration::from_secs(10), probe(a.clone())).await {
                            exits.ok(&a, d);
                        }
                    }
                    if connected {
                        let c = carrier_of(&a);
                        st.record_win(c, try_started.elapsed());
                        let h_now = local_hour(now_unix(), l.tz_offset_min);
                        st.record_block(c, true, h_now);
                        st.record_hourly_win(h_now, c);
                        crate::brain::record_switch_outcome(c, true, 1.0, 0.85, false, now_unix());
                        let t_ok = now_unix();
                        crate::brain::thrash_success(c, t_ok);
                        crate::brain::thrash_note_switch(t_ok);
                        crate::brain::burn_start(&a, t_ok);
                        let snap = crate::regime_fsm::TelemetrySnapshot {
                            hour_utc: ((t_ok / 3600) % 24) as f64,
                            brownout_active: crate::brain::brownout_strangled_secs(t_ok) > 0,
                            ..Default::default()
                        };
                        crate::brain::vanguard_outcome(c, &snap, 0.95, t_ok);
                        timed_addr = Some(a.clone());
                        st.fail_streak = 0;
                        st.failed.remove(&a);
                        last_switch = Some((a.clone(), now_unix()));
                        st.push("switched", &format!("moved to {}", c));
                        save(&st);
                        say("switched", &format!("tunnel moved to carrier {} ({a})", carrier_of(&a)));
                        done = true;
                        break;
                    }
                    exits.force(prev);
                    st.failed.insert(a.clone(), now_unix());
                    st.record_fail(carrier_of(&a));
                    st.record_block(carrier_of(&a), false, local_hour(now_unix(), l.tz_offset_min));
                    crate::brain::record_switch_outcome(carrier_of(&a), false, 0.0, 0.0, false, now_unix());
                    let t_fl = now_unix();
                    if let Some(m) = crate::brain::thrash_failure(carrier_of(&a), t_fl) {
                        st.push("thrash", &m);
                    }
                    let snap = crate::regime_fsm::TelemetrySnapshot {
                        hour_utc: ((t_fl / 3600) % 24) as f64,
                        brownout_active: crate::brain::brownout_strangled_secs(t_fl) > 0,
                        ..Default::default()
                    };
                    crate::brain::vanguard_outcome(carrier_of(&a), &snap, 0.05, t_fl);
                    tried.push(carrier_of(&a));
                }
                if !done {
                    st.bump_streak();
                    let m = format!("tried {}: did not connect, previous choice restored", tried.join(", "));
                    st.push("failed", &m);
                    save(&st);
                    say("failed", &m);
                } else {
                    down_since = None;
                    was_down = false;
                }
            }
        }
    }
}

pub fn status_text(path: &str) -> String {
    let st = State::load(path);
    if st.events.is_empty() && st.runs.is_empty() {
        return format!("autopilot: no history in {path}\n");
    }
    let now = now_unix();
    let mut o = format!("autopilot history ({path}), newest last; runs in last 24h: {}\n", st.runs.iter().filter(|&&t| now.saturating_sub(t) < 86400).count());
    for e in &st.events {
        o.push_str(&format!("  {}  {:<10} {}\n", e.ts, e.kind, e.detail));
    }
    if st.fail_streak > 0 {
        o.push_str(&format!(
            "  backoff: {} failed run(s) in a row; the cooldown is multiplied by {} (max {} min)\n",
            st.fail_streak,
            backoff_factor(st.fail_streak),
            MAX_COOLDOWN_MIN
        ));
    }
    let mut seen: Vec<&String> = st.carrier_wins.keys().chain(st.carrier_fails.keys()).collect();
    seen.sort();
    seen.dedup();
    for c in seen {
        let w = st.carrier_wins.get(c).copied().unwrap_or(0);
        let f = st.carrier_fails.get(c).copied().unwrap_or(0);
        let ttr = st.ttr_ms.get(c).map(|ms| format!(", usually up in {}s", ms / 1000)).unwrap_or_default();
        let rate_pct = (st.carrier_rate(c) * 100.0).round() as u32;
        let fam = transport_family(c);
        o.push_str(&format!("  carrier {c} [{fam}]: {w} ok / {f} failed ({rate_pct}% smoothed){ttr}\n"));
    }
    let mut blocks: Vec<&String> = st.block_wins.keys().chain(st.block_fails.keys()).collect();
    blocks.sort();
    blocks.dedup();
    for k in blocks {
        let w = st.block_wins.get(k).copied().unwrap_or(0);
        let f = st.block_fails.get(k).copied().unwrap_or(0);
        let (b, c) = k.split_once(':').unwrap_or(("?", k.as_str()));
        let from = b.parse::<u8>().unwrap_or(0).saturating_mul(BLOCK_HOURS);
        o.push_str(&format!("  time of day {:02}:00-{:02}:59 carrier {c}: {w} ok / {f} failed\n", from, from.saturating_add(BLOCK_HOURS - 1).min(23)));
    }
    if let Some(learn) = crate::intelligence::learn_state_path() {
        if let Ok(text) = std::fs::read_to_string(&learn) {
            let table = crate::intelligence::CarrierBandit::from_text(&text).table_at(now);
            for (mode, c, r, n) in table.iter().take(24) {
                o.push_str(&format!("  tunnel learning [{}] {c}: reward {r:.2} over {n} recent sample(s)\n", mode.as_str()));
            }
        }
    }
    if !st.heals.is_empty() {
        let mut h = st.heals.clone();
        h.sort_unstable();
        o.push_str(&format!("  self-healed outages: {} remembered, median {} s, longest {} s\n", h.len(), h[h.len() / 2], h[h.len() - 1]));
    }
    let hours = st.top_down_hours(3);
    if !hours.is_empty() {
        let h: Vec<String> = hours.iter().map(|(h, n)| format!("{h:02}:00 ({n}x)")).collect();
        o.push_str(&format!("  outages cluster around: {}\n", h.join(", ")));
    }
    for (a, t) in &st.failed {
        if now.saturating_sub(*t) < PENALTY_SECS {
            o.push_str(&format!("  penalised (tried last for {}h): {a}\n", PENALTY_SECS / 3600));
        }
    }
    o.push_str(&crate::brain::status_from_file(path));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits::default()
    }

    #[test]
    fn waits_until_down_long_enough_and_seen_up() {
        let st = State::default();
        assert!(matches!(decide(&lim(), &st, 1000, 9999, false), Verdict::Wait(m) if m.contains("not seen up")));
        assert!(matches!(decide(&lim(), &st, 1000, 120, true), Verdict::Wait(m) if m.contains("2 of 5")));
        assert_eq!(decide(&lim(), &st, 1000, 301, true), Verdict::Run);
    }

    #[test]
    fn cooldown_and_daily_limit() {
        let now = 1_000_000;
        let mut st = State::default();
        st.runs.push(now - 600); // 10 min ago, cooldown 30
        assert!(matches!(decide(&lim(), &st, now, 9999, true), Verdict::Wait(m) if m.contains("next run in 20")));
        let mut l = lim();
        l.cooldown_min = 1;
        st.runs = (1..=6).map(|i| now - i * 3000).collect();
        assert!(matches!(decide(&l, &st, now, 9999, true), Verdict::Wait(m) if m.contains("daily limit")));
        l.per_day = 7;
        assert_eq!(decide(&l, &st, now, 9999, true), Verdict::Run);
    }

    #[test]
    fn quiet_hours_wrap_midnight() {
        assert!(in_quiet(23, Some((22, 6))) && in_quiet(3, Some((22, 6))) && !in_quiet(12, Some((22, 6))));
        assert!(in_quiet(3, Some((2, 5))) && !in_quiet(5, Some((2, 5))));
        assert!(!in_quiet(3, None));
        assert_eq!(local_hour(0, 210), 3); // 03:30 in Iran at unix 0
        let mut l = lim();
        l.quiet = Some((2, 5));
        l.tz_offset_min = 210;
        assert!(matches!(decide(&l, &State::default(), 0, 9999, true), Verdict::Wait(m) if m == "quiet hours"));
    }

    #[test]
    fn candidates_respect_allowed_and_penalty() {
        let addrs: Vec<String> = ["1.1.1.1:443", "udp://1.1.1.1:444", "ktunnel://1.1.1.1:445"].map(String::from).to_vec();
        let mut l = lim();
        let mut st = State::default();
        st.failed.insert("1.1.1.1:443".into(), 1000);
        assert_eq!(order_candidates(&l, &st, 2000, &addrs), vec!["udp://1.1.1.1:444", "ktunnel://1.1.1.1:445", "1.1.1.1:443"]);
        assert_eq!(order_candidates(&l, &st, 1000 + PENALTY_SECS + 1, &addrs)[0], "1.1.1.1:443"); // penalty expired
        l.allowed = vec!["udp".into(), "tcp".into()];
        assert_eq!(order_candidates(&l, &State::default(), 0, &addrs), vec!["1.1.1.1:443", "udp://1.1.1.1:444"]);
    }

    #[test]
    fn path_test_ranks_fastest_and_drops_blocked() {
        let r = vec![
            ("tcp".to_string(), Some(Duration::from_millis(90))),
            ("udp".to_string(), None),
            ("kt".to_string(), Some(Duration::from_millis(30))),
        ];
        assert_eq!(rank_path_test(r), vec!["kt", "tcp"]);
    }

    #[test]
    fn sbsx_carrier_recognition_and_learned_win_preference() {
        assert_eq!(carrier_of("sbsx://1.2.3.4:4443"), "sbsx");
        assert_eq!(carrier_of("sbsx://1.2.3.4:4443+5.6.7.8:4443"), "sbsx");
        let l = Limits::default();
        let mut st = State::default();
        st.carrier_wins.insert("sbsx".into(), 3);
        let addrs: Vec<String> = ["1.1.1.1:443", "udp://1.1.1.1:444", "sbsx://1.1.1.1:4443"]
            .map(String::from)
            .to_vec();
        let ordered = order_candidates(&l, &st, 1000, &addrs);
        assert_eq!(ordered[0], "sbsx://1.1.1.1:4443");
        let parsed = State::from_text(&st.to_text());
        assert_eq!(parsed.carrier_wins.get("sbsx"), Some(&3));
    }

    #[test]
    fn state_roundtrip_and_cap() {
        let mut st = State::default();
        for i in 0..150 {
            st.push("path_test", &format!("a|b\nc {i}"));
        }
        st.runs = vec![5, 6];
        st.failed.insert("udp://x:1".into(), 77);
        let back = State::from_text(&st.to_text());
        assert_eq!(back.events.len(), HISTORY_CAP);
        assert_eq!(back.runs, vec![5, 6]);
        assert_eq!(back.failed.get("udp://x:1"), Some(&77));
        assert!(back.events.back().unwrap().detail.contains("c 149"));
    }

    #[test]
    fn cooldown_backs_off_exponentially_with_a_cap() {
        assert_eq!(effective_cooldown_min(30, 0), 30);
        assert_eq!(effective_cooldown_min(30, 1), 60);
        assert_eq!(effective_cooldown_min(30, 3), 240);
        assert_eq!(effective_cooldown_min(30, 4), 360); // 480 capped
        assert_eq!(effective_cooldown_min(30, 30), 360);
        assert_eq!(effective_cooldown_min(1440, 5), 1440); // operator base above the cap is kept
        assert_eq!(effective_cooldown_min(u64::MAX, 4), u64::MAX); // no overflow
    }

    #[test]
    fn decide_waits_longer_after_failed_runs() {
        let now = 1_000_000;
        let mut st = State::default();
        st.runs.push(now - 3600); // an hour ago; base cooldown 30 min would allow a run
        assert_eq!(decide(&lim(), &st, now, 9999, true), Verdict::Run);
        st.fail_streak = 2; // cooldown 120 min
        assert!(matches!(decide(&lim(), &st, now, 9999, true), Verdict::Wait(m) if m.contains("next run in 60") && m.contains("backoff")));
    }

    #[test]
    fn quality_drop_requires_confirmation_and_recovery_hysteresis() {
        let mut q = QualityDropDetector::new();
        let healthy = QualitySample { reachable: true, loss_pct: 0.0, rtt_ms: 50.0, jitter_ms: 3.0, goodput_kbps: 1000.0, streams_active: 2 };
        assert_eq!(q.observe(healthy), QualityEvent::Healthy);
        let bad = QualitySample { reachable: true, loss_pct: 30.0, ..healthy };
        assert_eq!(q.observe(bad), QualityEvent::Suspect);
        assert_eq!(q.observe(bad), QualityEvent::Suspect);
        assert_eq!(q.observe(bad), QualityEvent::Drop);
        assert_eq!(q.observe(healthy), QualityEvent::Recovering);
        assert_eq!(q.observe(healthy), QualityEvent::Recovering);
        assert_eq!(q.observe(healthy), QualityEvent::Recovered);
    }

    #[test]
    fn quality_drop_detects_latency_jitter_loss_and_goodput_regressions() {
        let base = QualitySample { reachable: true, loss_pct: 0.0, rtt_ms: 50.0, jitter_ms: 3.0, goodput_kbps: 1000.0, streams_active: 2 };
        for bad in [
            QualitySample { loss_pct: 20.0, ..base },
            QualitySample { rtt_ms: 120.0, ..base },
            QualitySample { jitter_ms: 30.0, ..base },
            QualitySample { goodput_kbps: 200.0, ..base },
        ] {
            let mut q = QualityDropDetector::new();
            assert_eq!(q.observe(base), QualityEvent::Healthy);
            for _ in 0..QUALITY_DROP_CONFIRMATIONS - 1 { let _ = q.observe(bad); }
            assert_eq!(q.observe(bad), QualityEvent::Drop, "sample {bad:?}");
        }
    }

    #[test]
    fn quality_drop_rejects_non_finite_and_single_noisy_sample() {
        let mut q = QualityDropDetector::new();
        let s = QualitySample { reachable: true, loss_pct: f64::NAN, rtt_ms: f64::INFINITY, jitter_ms: -3.0, goodput_kbps: 0.0, streams_active: 0 };
        assert_ne!(q.observe(s), QualityEvent::Drop);
    }

    #[test]
    fn self_healing_reset_clears_penalties_releases_forced_and_reconnects() {
        let exits = crate::health::Exits::new(vec!["tcp://a".into(), "wss://b".into()]);
        exits.force(Some("wss://b".into()));
        let mut st = State::default();
        st.failed.insert("tcp://a".into(), 1);
        st.failed.insert("wss://b".into(), 1);
        apply_self_healing_reset(&exits, &mut st, 2, "test reset");
        assert!(st.failed.is_empty());
        assert_eq!(exits.forced(), None);
        assert!(st.bypass_cooldown);
        assert!(st.events.iter().any(|e| e.kind == "self_heal"));
    }

    #[test]
    fn diagnosis_tells_blackout_from_selective_block() {
        let d = |ms: Option<u64>| ms.map(Duration::from_millis);
        let all_bad = vec![("a".to_string(), d(None)), ("b".to_string(), d(None))];
        let mixed = vec![("a".to_string(), d(Some(40))), ("b".to_string(), d(None))];
        let all_ok = vec![("a".to_string(), d(Some(40))), ("b".to_string(), d(Some(50)))];
        assert_eq!(diagnose(&all_bad), Diagnosis::TotalBlackout);
        assert_eq!(diagnose(&mixed), Diagnosis::Selective);
        assert_eq!(diagnose(&all_ok), Diagnosis::AllReachable);
        assert_eq!(diagnose(&[]), Diagnosis::TotalBlackout);
    }

    #[test]
    fn probation_window() {
        assert!(in_probation(1000, 1000 + PROBATION_SECS - 1));
        assert!(!in_probation(1000, 1000 + PROBATION_SECS));
        assert!(in_probation(2000, 1000)); // clock went backwards: stay on probation, no underflow
    }

    #[test]
    fn failing_carrier_loses_rank_even_with_old_wins() {
        let l = Limits::default();
        let addrs: Vec<String> = ["1.1.1.1:443", "udp://1.1.1.1:444"].map(String::from).to_vec();
        let mut st = State::default();
        st.carrier_wins.insert("tcp".into(), 5);
        st.carrier_fails.insert("tcp".into(), 25); // 6/32 rate: worse than an unknown carrier
        assert_eq!(order_candidates(&l, &st, 0, &addrs)[0], "udp://1.1.1.1:444");
        st.carrier_fails.insert("tcp".into(), 0); // 6/7 rate: better than unknown
        assert_eq!(order_candidates(&l, &st, 0, &addrs)[0], "1.1.1.1:443");
    }

    #[test]
    fn outcome_counters_fade_and_ttr_is_smoothed() {
        let mut st = State::default();
        for _ in 0..(OUTCOME_DECAY_AT + 5) {
            st.record_win("tcp", Duration::from_secs(10));
        }
        assert!(st.carrier_wins["tcp"] <= OUTCOME_DECAY_AT, "old history must fade");
        assert_eq!(st.ttr_ms["tcp"], 10_000);
        st.record_win("tcp", Duration::from_secs(20));
        assert_eq!(st.ttr_ms["tcp"], 13_000); // 0.7 * 10 s + 0.3 * 20 s
        st.record_win("udp", Duration::from_secs(100_000)); // absurd value is clamped
        assert!(st.ttr_ms["udp"] <= 600_000);
    }

    #[test]
    fn learned_state_roundtrips_and_bad_lines_are_ignored() {
        let mut st = State::default();
        st.record_win("sbsx", Duration::from_secs(8));
        st.record_fail("tcp");
        st.fail_streak = 3;
        st.record_down_hour(21);
        st.record_down_hour(21);
        st.record_down_hour(3);
        let text = format!("{}H|99|5\nH|x|1\nC|notanumber\nX|tcp\nT|a|b\n", st.to_text());
        let back = State::from_text(&text);
        assert_eq!(back.fail_streak, 3);
        assert_eq!(back.carrier_fails.get("tcp"), Some(&1));
        assert_eq!(back.carrier_wins.get("sbsx"), Some(&1));
        assert_eq!(back.ttr_ms.get("sbsx"), Some(&8_000));
        assert_eq!(back.top_down_hours(2), vec![(21, 2), (3, 1)]);
        assert_eq!(State::from_text("C|9999\n").fail_streak, MAX_FAIL_STREAK);
        // a state file written before these fields existed still loads
        assert_eq!(State::from_text("R|5\nW|udp|2\n").carrier_wins.get("udp"), Some(&2));
    }

    #[test]
    fn expired_penalties_are_pruned() {
        let mut st = State::default();
        st.failed.insert("old".into(), 100);
        st.failed.insert("new".into(), 100 + PENALTY_SECS);
        st.prune_failed(100 + PENALTY_SECS + 10);
        assert!(!st.failed.contains_key("old") && st.failed.contains_key("new"));
    }

    #[test]
    fn path_test_credits_intelligence_up_to_forty_ms() {
        let e = Exits::new(vec!["a".into(), "b".into()]);
        let mut snaps = e.snapshot();
        for s in snaps.iter_mut() {
            s.intel_score = Some(if s.addr == "a" { 100.0 } else { 0.0 });
        }
        let r = |a: u64, b: u64| {
            vec![
                ("a".to_string(), Some(Duration::from_millis(a))),
                ("b".to_string(), Some(Duration::from_millis(b))),
            ]
        };
        // a is 30 ms slower but the intelligence likes it (credit 40 ms): a wins
        assert_eq!(rank_path_test_with_health(r(70, 40), &snaps), vec!["a", "b"]);
        // a is 60 ms slower: the credit is not enough
        assert_eq!(rank_path_test_with_health(r(100, 40), &snaps), vec!["b", "a"]);
        // NaN/garbage intelligence is ignored, never a panic
        snaps[0].intel_score = Some(f64::NAN);
        assert_eq!(rank_path_test_with_health(r(70, 40), &snaps), vec!["b", "a"]);
    }

    use crate::health::FailureKind;

    fn two_exits() -> Arc<Exits> {
        let e = Exits::new(vec!["1.1.1.1:443".into(), "udp://1.1.1.1:444".into()]);
        e.ok("1.1.1.1:443", Duration::from_millis(20)); // seen up once
        e
    }
    fn open_all(e: &Exits) {
        for a in ["1.1.1.1:443", "udp://1.1.1.1:444"] {
            for _ in 0..3 {
                e.fail_kind(a, FailureKind::Timeout);
            }
        }
    }
    fn fast() -> Limits {
        Limits { down_min: 0, cooldown_min: 1, tick: Duration::from_millis(40), verify: Duration::from_millis(600), ..Limits::default() }
    }
    fn tmp(n: &str) -> String {
        format!("{}/peyvand-ap-test-{}-{n}", std::env::temp_dir().display(), std::process::id())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_moves_a_dead_tunnel_to_the_fastest_working_carrier() {
        let e = two_exits();
        let path = tmp("move");
        let probe = |a: String| async move {
            if a.starts_with("udp://") { Ok(Duration::from_millis(30)) } else { Err(anyhow::anyhow!("blocked")) }
        };
        let h = tokio::spawn(run(e.clone(), fast(), Some(path.clone()), None, probe));
        tokio::time::sleep(Duration::from_millis(200)).await; // monitor sees it up
        open_all(&e);
        let mut st = State::default();
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            st = State::load(&path);
            if st.events.iter().any(|x| x.kind == "switched") {
                break;
            }
        }
        h.abort();
        let kinds: Vec<_> = st.events.iter().map(|x| x.kind.as_str()).collect();
        assert!(kinds.contains(&"path_test") && kinds.contains(&"switched"), "{kinds:?}");
        assert_eq!(e.forced().as_deref(), Some("udp://1.1.1.1:444"));
        let pt = st.events.iter().find(|x| x.kind == "path_test").unwrap();
        assert!(pt.detail.contains("udp 30ms") && pt.detail.contains("tcp blocked"), "{}", pt.detail);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_rolls_back_and_penalises_when_nothing_connects() {
        let e = two_exits();
        let path = tmp("fail");
        // the path test passes for tcp, but the real link never comes up and the nudge probe fails
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n2 = n.clone();
        let probe = move |a: String| {
            let first = n2.fetch_add(1, Relaxed) < 2; // the two path-test probes
            async move {
                if first && a == "1.1.1.1:443" { Ok(Duration::from_millis(10)) } else { Err(anyhow::anyhow!("no")) }
            }
        };
        e.force(Some("keep-me".into())); // an earlier choice must come back after rollback
        // A real successful link is required before a forced carrier counts as up.
        for a in ["1.1.1.1:443", "udp://1.1.1.1:444"] { e.ok(a, Duration::from_millis(10)); }
        let h = tokio::spawn(run(e.clone(), fast(), Some(path.clone()), None, probe));
        tokio::time::sleep(Duration::from_millis(200)).await;
        open_all(&e);
        let mut st = State::default();
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            st = State::load(&path);
            if st.events.iter().any(|x| x.kind == "failed") {
                break;
            }
        }
        h.abort();
        assert!(st.events.iter().any(|x| x.kind == "failed" && x.detail.contains("restored")), "{:?}", st.events);
        assert_eq!(e.forced().as_deref(), Some("keep-me"), "previous choice restored");
        assert!(st.failed.contains_key("1.1.1.1:443"), "failed carrier is penalised");
        assert!(!st.events.iter().any(|x| x.kind == "switched"));
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod learning_tests {
    use super::*;

    fn addrs() -> Vec<String> {
        ["1.1.1.1:443", "udp://1.1.1.1:444"].map(String::from).to_vec()
    }

    #[test]
    fn time_of_day_blocks_are_learned_separately() {
        let l = Limits::default();
        let mut st = State::default();
        for _ in 0..5 {
            st.record_block("tcp", false, 2); // night block 0
        }
        assert!(st.block_rate("tcp", 3) < 0.5, "same block: tcp is bad at night");
        assert_eq!(st.block_rate("tcp", 8), 0.5, "other block: nothing known");
        // at 02:00 udp (unknown) beats tcp (failing at night); in the afternoon the order is untouched
        assert_eq!(order_candidates(&l, &st, 2 * 3600, &addrs())[0], "udp://1.1.1.1:444");
        assert_eq!(order_candidates(&l, &st, 14 * 3600, &addrs())[0], "1.1.1.1:443");
        assert_eq!(State::block_of(0), 0);
        assert_eq!(State::block_of(5), 0);
        assert_eq!(State::block_of(6), 1);
        assert_eq!(State::block_of(23), 3);
        assert_eq!(State::block_of(200), 3, "out-of-range hour is clamped, never a panic");
    }

    #[test]
    fn block_counters_fade_and_roundtrip() {
        let mut st = State::default();
        for _ in 0..(BLOCK_DECAY_AT + 10) {
            st.record_block("udp", true, 9);
        }
        assert!(st.block_wins["1:udp"] <= BLOCK_DECAY_AT, "old block history must fade");
        st.record_block("udp", false, 9);
        let back = State::from_text(&format!("{}BW|bad\nBF|x|y\nBW|9:tcp|zz\n", st.to_text()));
        assert_eq!(back.block_wins.get("1:udp"), st.block_wins.get("1:udp"));
        assert_eq!(back.block_fails.get("1:udp"), Some(&1));
        // hints are runtime-only and never written
        let mut st2 = State::default();
        st2.hints.insert("udp".into(), 0.9);
        assert!(!st2.to_text().contains("udp"));
    }

    #[test]
    fn bad_hours_shorten_the_wait_but_only_with_evidence() {
        let mut st = State::default();
        st.down_hours[21] = 4;
        st.down_hours[3] = 1;
        assert_eq!(adaptive_down_min(5, &st, 21), 2);
        assert_eq!(adaptive_down_min(5, &st, 3), 5, "one outage is not a pattern");
        assert_eq!(adaptive_down_min(5, &st, 12), 5);
        assert_eq!(adaptive_down_min(1, &st, 21), 1, "never below one minute");
        assert_eq!(adaptive_down_min(5, &State::default(), 21), 5, "no history, no change");
        let l = Limits::default();
        let now = 21 * 3600;
        assert!(matches!(decide(&l, &st, now, 119, true), Verdict::Wait(m) if m.contains("1 of 2")));
        assert_eq!(decide(&l, &st, now, 120, true), Verdict::Run);
    }

    #[test]
    fn verify_window_stretches_for_slow_carriers() {
        let mut st = State::default();
        let base = Duration::from_secs(45);
        assert_eq!(st.verify_for(base, "sbsx"), base);
        st.ttr_ms.insert("tcp".into(), 10_000);
        assert_eq!(st.verify_for(base, "tcp"), base, "fast carrier keeps the configured window");
        st.ttr_ms.insert("sbsx".into(), 30_000);
        assert_eq!(st.verify_for(base, "sbsx"), Duration::from_secs(90));
        st.ttr_ms.insert("ssh".into(), 1_000_000);
        assert_eq!(st.verify_for(base, "ssh"), Duration::from_secs(MAX_VERIFY_SECS));
    }

    #[test]
    fn bandit_hints_vote_and_garbage_is_ignored() {
        let l = Limits::default();
        let mut st = State::default();
        assert_eq!(order_candidates(&l, &st, 0, &addrs())[0], "1.1.1.1:443");
        st.hints.insert("udp".into(), 1.0);
        st.hints.insert("tcp".into(), 0.0);
        assert_eq!(order_candidates(&l, &st, 0, &addrs())[0], "udp://1.1.1.1:444");
        st.hints.insert("udp".into(), f64::NAN);
        st.hints.insert("tcp".into(), f64::INFINITY);
        // NaN is ignored, +inf is not finite so it is ignored too: back to the default order
        assert_eq!(order_candidates(&l, &st, 0, &addrs())[0], "1.1.1.1:443");
    }

    #[test]
    fn ranking_is_explained() {
        let l = Limits::default();
        let st = State::default();
        let a = addrs();
        let text = explain_ranking(&l, &st, 0, &a, &[]);
        assert!(text.contains("tcp") && text.contains("udp"));
    }

    #[test]
    fn canary_flag_skips_only_the_cooldown() {
        let now = 1_000_000;
        let mut st = State::default();
        st.runs.push(now - 600); // 10 min ago, cooldown 30
        st.fail_streak = 3; // backoff: 240 min
        let l = Limits::default();
        assert!(matches!(decide(&l, &st, now, 9999, true), Verdict::Wait(m) if m.starts_with("next run in")));
        st.bypass_cooldown = true;
        assert_eq!(decide(&l, &st, now, 9999, true), Verdict::Run);
        // the down timer still applies
        assert!(matches!(decide(&l, &st, now, 60, true), Verdict::Wait(m) if m.contains("down for")));
        // so does the daily limit
        st.runs = (1..=6).map(|i| now - i * 3000).collect();
        assert!(matches!(decide(&l, &st, now, 9999, true), Verdict::Wait(m) if m.contains("daily limit")));
        // the flag is runtime-only
        assert!(!State::from_text(&st.to_text()).bypass_cooldown);
    }

    #[test]
    fn wait_time_is_learned_from_self_healed_outages() {
        assert_eq!(learned_wait_min(5, &[]), 5, "no history, no change");
        assert_eq!(learned_wait_min(5, &[60; 7]), 5, "seven samples are not enough");
        assert_eq!(learned_wait_min(5, &[60; 8]), 2, "heals always ~1 min: act after 2");
        // long heals are ignored; they would have been switched away from anyway
        let mut mixed = vec![30u64; 8];
        mixed.extend([5000, 9000]);
        assert_eq!(learned_wait_min(5, &mixed), 1);
        // heals that take nearly the whole window keep the configured wait
        let mut slow = vec![30u64; 8];
        slow.extend([250, 280]);
        assert_eq!(learned_wait_min(5, &slow), 5);
        assert_eq!(learned_wait_min(1, &[10; 20]), 1);
        // never longer than configured
        assert!(learned_wait_min(3, &[170; 12]) <= 3);
    }

    #[test]
    fn heals_roundtrip_are_capped_and_change_the_decision() {
        let mut st = State::default();
        for _ in 0..40 {
            st.record_heal(60);
        }
        assert_eq!(st.heals.len(), MAX_HEALS);
        let back = State::from_text(&format!("{}W|zz\nW|\n", st.to_text()));
        assert_eq!(back.heals, st.heals);
        let l = Limits::default();
        // 2 minutes down: the default 5-minute wait would still hold, the learned one runs
        assert_eq!(decide(&l, &back, 1_000_000, 120, true), Verdict::Run);
        assert!(matches!(decide(&l, &back, 1_000_000, 60, true), Verdict::Wait(_)));
        assert!(matches!(decide(&l, &State::default(), 1_000_000, 120, true), Verdict::Wait(_)));
    }

    #[test]
    fn canary_polls_faster_when_windows_keep_opening() {
        let now = 2_000_000;
        let mut st = State::default();
        assert_eq!(canary_interval_secs(&st, now), CANARY_EVERY_SECS);
        let ev = |ts: u64, kind: &str| Event { ts, kind: kind.to_string(), detail: String::new() };
        st.events.push_back(ev(now - 100, "canary"));
        st.events.push_back(ev(now - 200, "ranking"));
        assert_eq!(canary_interval_secs(&st, now), 45);
        st.events.push_back(ev(now - 300, "canary"));
        st.events.push_back(ev(now - 400, "canary"));
        assert_eq!(canary_interval_secs(&st, now), 30);
        st.events.push_back(ev(now - 100_000, "canary"));
        assert_eq!(canary_interval_secs(&st, now), 30, "events older than a day are ignored");
    }

    #[test]
    fn a_fresh_spare_is_preferred_and_a_stale_one_is_not() {
        let l = Limits::default();
        let mut st = State::default();
        let now = 3_000_000;
        assert_eq!(order_candidates(&l, &st, now, &addrs())[0], "1.1.1.1:443");
        st.spare.insert("udp://1.1.1.1:444".into(), now - 10);
        assert_eq!(order_candidates(&l, &st, now, &addrs())[0], "udp://1.1.1.1:444");
        st.spare.insert("udp://1.1.1.1:444".into(), now - SPARE_FRESH_SECS - 1);
        assert_eq!(order_candidates(&l, &st, now, &addrs())[0], "1.1.1.1:443", "stale verification is ignored");
        assert!(!State::from_text(&st.to_text()).spare.contains_key("udp://1.1.1.1:444"), "runtime only");
    }

    #[test]
    fn ordering_stays_stable_for_ties_and_puts_penalised_last() {
        let l = Limits::default();
        let mut st = State::default();
        let now = 4_000_000;
        let three: Vec<String> = ["1.1.1.1:443", "udp://1.1.1.1:444", "ktunnel://1.1.1.1:445"].map(String::from).to_vec();
        assert_eq!(order_candidates(&l, &st, now, &three), three, "equal scores keep the given order");
        st.failed.insert(three[0].clone(), now - 10);
        let o = order_candidates(&l, &st, now, &three);
        assert_eq!(o, vec![three[1].clone(), three[2].clone(), three[0].clone()]);
    }

    #[test]
    fn probe_timing_is_jittered_within_bounds() {
        for r in 0..=u8::MAX {
            let v = jittered_secs(60, r);
            assert!((45..=75).contains(&v), "{r} -> {v}");
        }
        assert_eq!(jittered_secs(0, 7), 1, "never zero (would spin)");
        assert!(jittered_secs(u64::MAX, 255) > 0, "no overflow panic");
    }

    #[test]
    fn hours_where_windows_opened_before_get_a_faster_canary() {
        let l = Limits::default();
        let mut st = State::default();
        let now = 13 * 3600 + 100; // local hour 13 (offset 0)
        assert_eq!(canary_interval_at(&l, &st, now), CANARY_EVERY_SECS);
        st.record_window(13);
        assert_eq!(canary_interval_at(&l, &st, now), CANARY_EVERY_SECS, "one window is not a pattern");
        st.record_window(13);
        assert_eq!(canary_interval_at(&l, &st, now), 30);
        assert_eq!(canary_interval_at(&l, &st, 5 * 3600), CANARY_EVERY_SECS, "other hours are unaffected");
        let back = State::from_text(&format!("{}K|99|3\nK|x|1\nK|4|zz\n", st.to_text()));
        assert_eq!(back.window_hours[13], 2);
        assert_eq!(back.window_hours.iter().sum::<u32>(), 2, "garbage lines are ignored");
        st.record_window(200); // out-of-range hour must not panic
    }

    #[test]
    fn carrier_of_recognizes_v36_and_v38_schemes() {
        assert_eq!(carrier_of("phantom://1.2.3.4:443"), "phantom");
        assert_eq!(carrier_of("ghost://1.2.3.4:443"), "ghost");
        assert_eq!(carrier_of("masque://edge.example:443/udp"), "masque");
        assert_eq!(carrier_of("media://turn.example:3478/opus"), "media");
        assert_eq!(carrier_of("siphon://s.example.net"), "siphon");
        assert_eq!(carrier_of("chrono://1.2.3.4:443"), "chrono");
        assert_eq!(carrier_of("gost://1.2.3.4:2443?target=1.2.3.4:443"), "gost");
    }

    #[test]
    fn v37_radio_wave_carriers_shadow_race_diversity_and_oracle_work() {
        for (uri, name, fam) in [
            ("fnt://1.2.3.4:4443", "fnt", "dgram"),
            ("baran://1.2.3.4:4443", "baran", "dgram"),
            ("kavir://1.2.3.4:4443", "kavir", "dgram"),
            ("sarab://1.2.3.4:4443", "sarab", "asymmetric"),
            ("badsaba://1.2.3.4:53/t.example.com", "badsaba", "dns-covert"),
            ("simorgh://1.2.3.4:443", "simorgh", "swarm"),
            ("fhss://1.2.3.4:20000", "fhss", "radio-wave"),
            ("chirp://1.2.3.4:20001", "chirp", "radio-wave"),
            ("ark://1.2.3.4:20002", "ark", "blackout-dtn"),
            ("beacon://1.2.3.4:53", "beacon", "blackout-dtn"),
            ("wave://1.2.3.4:20003", "wave", "radio-wave"),
        ] {
            assert_eq!(carrier_of(uri), name);
            assert_eq!(transport_family(name), fam);
        }

        let ordered = vec![
            "baran://1.1.1.1:4443".to_string(),
            "sbsx://1.1.1.1:4444".to_string(),
            "fhss://1.1.1.1:20000".to_string(),
            "wss://1.1.1.1:443".to_string(),
            "beacon://1.1.1.1:53".to_string(),
        ];
        let plan = plan_shadow_race(&ordered, 150, 5);
        assert_eq!(plan[0].0, "baran://1.1.1.1:4443");
        assert_eq!(plan[1].0, "fhss://1.1.1.1:20000");
        assert_eq!(plan[2].0, "wss://1.1.1.1:443");
        assert_eq!(plan[3].0, "beacon://1.1.1.1:53");
        assert_eq!(plan[4].0, "sbsx://1.1.1.1:4444");

        let (sk1, pk1) = crate::ed25519::keygen();
        let now = 1_760_000_000u64;
        let mut oracle = crate::fleet_oracle::FleetPathOracle::new(vec![pk1]);
        let w = crate::fleet_oracle::FleetAdvisory::sign_wire(&sk1, now - 1, 800, 500, 95, "udp");
        oracle.ingest_wire(&w, now);
        let mut st = State::default();
        assert_eq!(st.apply_oracle_penalties(&oracle, &["udp://1.1.1.1:4443".into(), "fhss://1.1.1.1:20000".into()], 1, 80.0, now), 1);
        assert!(st.failed.contains_key("udp://1.1.1.1:4443"));
    }
}

#[cfg(test)]
mod sentinel_tests {
    use super::*;

    fn d(ms: u64) -> Option<Duration> {
        Some(Duration::from_millis(ms))
    }

    #[test]
    fn learned_credit_is_clamped_and_signed() {
        assert_eq!(learned_credit_ms(0), 0);
        assert_eq!(learned_credit_ms(3000), 250);
        assert_eq!(learned_credit_ms(1_000_000), MAX_QUALITY_CREDIT_MS);
        assert_eq!(learned_credit_ms(-1_000_000), -MAX_QUALITY_CREDIT_MS);
        assert!(learned_credit_ms(-120) < 0);
    }

    #[test]
    fn learned_quality_can_beat_a_slightly_faster_carrier() {
        let res = vec![("fast".to_string(), d(100)), ("trusted".to_string(), d(250)), ("dead".to_string(), None)];
        let q = |a: &str| if a == "trusted" { 3000 } else { 0 };
        let out = rank_path_test_learned(res, q, |_| false);
        assert_eq!(out, vec!["trusted".to_string(), "fast".to_string()]);
    }

    #[test]
    fn a_penalised_carrier_wins_only_when_much_faster() {
        let res = vec![("burnt".to_string(), d(100)), ("clean".to_string(), d(900))];
        let out = rank_path_test_learned(res, |_| 0, |a| a == "burnt");
        assert_eq!(out[0], "clean");
        let res2 = vec![("burnt".to_string(), d(100)), ("clean".to_string(), d(3500))];
        let out2 = rank_path_test_learned(res2, |_| 0, |a| a == "burnt");
        assert_eq!(out2[0], "burnt");
        // alone, a penalised carrier is still offered
        let res3 = vec![("burnt".to_string(), d(100))];
        assert_eq!(rank_path_test_learned(res3, |_| 0, |_| true), vec!["burnt".to_string()]);
    }

    #[test]
    fn equal_costs_keep_incoming_order_and_blocked_are_dropped() {
        let res = vec![("a".to_string(), d(200)), ("b".to_string(), d(200)), ("c".to_string(), None), ("d".to_string(), d(200))];
        let out = rank_path_test_learned(res, |_| 0, |_| false);
        assert_eq!(out, vec!["a".to_string(), "b".to_string(), "d".to_string()]);
        assert!(rank_path_test_learned(Vec::new(), |_| 0, |_| false).is_empty());
    }

    #[test]
    fn all_blocked_gives_nothing() {
        let res = vec![("a".to_string(), None), ("b".to_string(), None)];
        assert!(rank_path_test_learned(res, |_| 500, |_| false).is_empty());
    }
}
