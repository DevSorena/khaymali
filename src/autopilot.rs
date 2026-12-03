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
pub const MAX_TRIES_PER_RUN: usize = 3;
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
    /// Minutes east of UTC used for quiet hours (`KHAYMALI_TZ_OFFSET_MIN`, e.g. 210 for Iran).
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

pub fn carrier_of(addr: &str) -> &'static str {
    if addr.starts_with("sbsx://") {
        "sbsx"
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
    } else if addr.starts_with("fnt://") {
        "fnt"
    } else if addr.starts_with("baran://") {
        "baran"
    } else if addr.starts_with("kavir://") {
        "kavir"
    } else if addr.starts_with("sarab://") {
        "sarab"
    } else if addr.starts_with("simorgh://") {
        "simorgh"
    } else if addr.starts_with("auto://") {
        "auto"
    } else {
        "tcp"
    }
}

/// Protocol transport family used by cross-family diversity ranking.
pub fn transport_family(carrier: &str) -> &'static str {
    match carrier {
        "udp" | "sbsx" | "fnt" | "baran" | "kavir" => "dgram",
        "ws" | "wss" => "http-ws",
        "ssh" => "ssh",
        "spoof" | "sarab" => "asymmetric",
        "simorgh" => "swarm",
        _ => "tcp-stream",
    }
}

/// Lightweight wake probe trigger during long exponential blackout backoff (every 6 minutes).
pub fn should_send_blackout_heartbeat(fail_streak: u32, last_probe_ts: u64, now: u64) -> bool {
    fail_streak >= 2 && now.saturating_sub(last_probe_ts) >= 360
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanaryVerdict {
    Promote,
    Defer,
    Reject,
}

/// Evaluates a lightweight canary test on a candidate carrier before full traffic cutover.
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
    /// Time-of-day carrier affinity: `(local_hour 0..23, carrier) -> recovery wins`.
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

    /// Records a recovery win for `(hour, carrier)` to learn peak-hour vs off-peak survivors.
    pub fn record_hourly_win(&mut self, hour: u8, carrier: &str) {
        if hour < 24 && !carrier.is_empty() {
            let e = self.hourly_wins.entry((hour, carrier.to_string())).or_insert(0);
            *e = e.saturating_add(1).min(500);
        }
    }

    /// Learned affinity bonus (`0..=750`) for `carrier` at `hour` (0..23).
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

    /// Pre-emptively penalizes addresses whose carrier is confirmed under cluster-wide attack
    /// by `FleetPathOracle`, allowing autopilot to steer away before local links fail.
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

/// Should a run start now? Mirrors what an operator would check before touching a tunnel.
pub fn decide(l: &Limits, st: &State, now: u64, down_secs: u64, seen_up: bool) -> Verdict {
    if !seen_up {
        return Verdict::Wait("tunnel not seen up yet (still being set up)".into());
    }
    let need = l.down_min * 60;
    if down_secs < need {
        return Verdict::Wait(format!("down for {} of {} minutes", down_secs / 60, l.down_min));
    }
    if in_quiet(local_hour(now, l.tz_offset_min), l.quiet) {
        return Verdict::Wait("quiet hours".into());
    }
    let cooldown = effective_cooldown_min(l.cooldown_min, st.fail_streak);
    if let Some(last) = st.runs.iter().max() {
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

    let failed_families: std::collections::HashSet<&'static str> = st
        .failed
        .iter()
        .filter(|(_, t)| now.saturating_sub(**t) < PENALTY_SECS)
        .map(|(a, _)| transport_family(carrier_of(a)))
        .collect();

    // Quality: selectable+up first, then high intel score, then learned autopilot carrier wins,
    // cross-family diversity boost, then low composite health score.
    let quality = |a: &String| -> i64 {
        let c = carrier_of(a);
        let learned_bonus = ((st.carrier_rate(c) - 0.5) * 4800.0) as i64;
        let ttr_bonus = st
            .ttr_ms
            .get(c)
            .map(|ms| (45_000i64 - (*ms).min(45_000) as i64) / 150)
            .unwrap_or(0);
        let diversity_bonus = if !failed_families.is_empty() && !failed_families.contains(transport_family(c)) {
            900
        } else {
            0
        };
        let hour_now = local_hour(now, l.tz_offset_min);
        let hourly_bonus = st.hourly_affinity_bonus(hour_now, c);
        let learned_bonus = learned_bonus + ttr_bonus + diversity_bonus + hourly_bonus;
        if let Some(s) = snaps.iter().find(|s| &s.addr == a) {
            let intel = s.intel_score.unwrap_or(50.0);
            let sel_bonus = if s.selectable && s.up { 10_000 } else if s.up { 2_000 } else { 0 };
            let intel_term = (intel * 100.0) as i64;
            let health_term = (10_000.0 - s.composite_score.min(9_999.0)) as i64;
            sel_bonus + intel_term + learned_bonus + health_term / 10
        } else {
            learned_bonus
        }
    };

    ok.sort_by(|a, b| {
        let pa = penalised(a);
        let pb = penalised(b);
        match (pa, pb) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => quality(b).cmp(&quality(a)), // higher quality first
        }
    });
    ok
}

/// Builds a staggered parallel shadow-race schedule across orthogonal transport families.
/// Picks the best candidate from each distinct protocol family first (spaced by `stagger_ms`),
/// followed by secondary backups, so outage recovery discovers a working family in ~1-2 seconds.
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

fn traffic_total() -> i64 {
    stats::BYTES_DOWN.load(Relaxed) as i64
}

/// The runner. `probe(addr)` must do a real dial + handshake and return its duration.
pub async fn run<F, Fut>(exits: Arc<Exits>, l: Limits, state_path: Option<String>, alerts: Option<Arc<Alerts>>, probe: F)
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = anyhow::Result<Duration>> + Send + 'static,
{
    let probe = Arc::new(probe);
    let mut st = state_path.as_deref().map(State::load).unwrap_or_default();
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
            a.send(&line);
        }
    };
    let (mut down_since, mut seen_up, mut was_down, mut last_traffic) = (None::<Instant>, false, false, traffic_total());
    let mut last_wait = String::new();
    // (address, unix time) of the last switch this runner made; used to catch flapping.
    let mut last_switch: Option<(String, u64)> = None;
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
        let moving = t != last_traffic;
        last_traffic = t;
        let up = snap.iter().any(|s| s.up) || moving;
        if up {
            if was_down {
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
            if let Some((addr, at)) = last_switch.take() {
                if in_probation(at, t_now) {
                    let c = carrier_of(&addr);
                    st.record_fail(c);
                    st.failed.insert(addr.clone(), t_now);
                    let m = format!("{c} dropped again {}s after the switch; penalised", t_now.saturating_sub(at));
                    st.push("flapped", &m);
                    say("flapped", &m);
                }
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
            }
            Verdict::Run if l.monitor_only => {}
            Verdict::Run => {
                // Pair with live health + path intelligence so switching prefers the best exits.
                let health_snaps = exits.snapshot();
                st.prune_failed(now);
                let cands = order_candidates_with_health(&l, &st, now, &all_addrs, &health_snaps);
                st.runs.push(now);
                st.runs.retain(|&r| now.saturating_sub(r) < 86400 * 2);
                if cands.is_empty() {
                    st.push("skipped", "no allowed carrier configured");
                    save(&st);
                    say("skipped", "no allowed carrier configured");
                    continue;
                }
                // 2. path test (or configured order)
                let order = if l.path_test {
                    let mut hs = Vec::new();
                    for a in cands.clone() {
                        let (p, a2) = (probe.clone(), a.clone());
                        hs.push((a, tokio::spawn(async move { tokio::time::timeout(Duration::from_secs(10), p(a2)).await })));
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
                    let diag = diagnose(&res);
                    st.push("diagnosis", diag.describe());
                    // Intelligence credit: prefer exits the path-intel already likes
                    let ranked = rank_path_test_with_health(res, &health_snaps);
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
                    cands
                };
                // 3. move, verify 45 s, roll back
                let mut tried = Vec::new();
                let mut done = false;
                for a in order.into_iter().take(MAX_TRIES_PER_RUN) {
                    let prev = exits.forced();
                    exits.force(Some(a.clone()));
                    let try_started = Instant::now();
                    let deadline = try_started + l.verify;
                    let mut connected = false;
                    while Instant::now() < deadline {
                        tokio::time::sleep(l.tick.min(Duration::from_secs(3))).await;
                        if exits.snapshot().iter().any(|s| s.addr == a && s.up) {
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
        let rate_pct = (st.carrier_rate(c) * 100.0).round() as u32;
        let fam = transport_family(c);
        let ttr = st.ttr_ms.get(c).map(|ms| format!(", usually up in {}s", ms / 1000)).unwrap_or_default();
        o.push_str(&format!("  carrier {c} [{fam}]: {w} ok / {f} failed ({rate_pct}% smoothed){ttr}\n"));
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
        format!("{}/khaymali-ap-test-{}-{n}", std::env::temp_dir().display(), std::process::id())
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

    #[test]
    fn ultra_carriers_family_diversity_canary_and_blackout_heartbeat() {
        assert_eq!(carrier_of("fnt://1.2.3.4:4443"), "fnt");
        assert_eq!(carrier_of("baran://1.2.3.4:4443"), "baran");
        assert_eq!(carrier_of("kavir://1.2.3.4:4443"), "kavir");
        assert_eq!(carrier_of("sarab://1.2.3.4:4443"), "sarab");
        assert_eq!(transport_family("baran"), "dgram");
        assert_eq!(transport_family("wss"), "http-ws");
        assert_eq!(transport_family("sarab"), "asymmetric");

        let now = 50_000u64;
        let mut st = State::default();
        st.failed.insert("udp://1.1.1.1:4443".into(), now - 60);
        let addrs = vec![
            "sbsx://1.1.1.1:4443".to_string(),
            "wss://1.1.1.1:443".to_string(),
            "udp://1.1.1.1:4443".to_string(),
        ];
        let ordered = order_candidates(&lim(), &st, now, &addrs);
        assert_eq!(ordered[0], "wss://1.1.1.1:443");
        assert_eq!(ordered[2], "udp://1.1.1.1:4443");

        assert!(should_send_blackout_heartbeat(3, 1000, 1400));
        assert!(!should_send_blackout_heartbeat(1, 1000, 2000));
        assert_eq!(evaluate_canary(true, 120.0, 5.0), CanaryVerdict::Promote);
        assert_eq!(evaluate_canary(true, 2200.0, 40.0), CanaryVerdict::Defer);
        assert_eq!(evaluate_canary(false, 50.0, 0.0), CanaryVerdict::Reject);
    }

    #[test]
    fn autopilot_v4_hourly_affinity_shadow_race_and_oracle_hook() {
        assert_eq!(carrier_of("simorgh://1.2.3.4:443"), "simorgh");
        assert_eq!(transport_family("simorgh"), "swarm");

        // Hourly affinity round-trips through State::to_text / from_text and boosts peak-hour winner
        let mut st = State::default();
        for _ in 0..5 {
            st.record_hourly_win(21, "simorgh");
        }
        let reloaded = State::from_text(&st.to_text());
        assert!(reloaded.hourly_affinity_bonus(21, "simorgh") > 500);
        assert_eq!(reloaded.hourly_affinity_bonus(10, "simorgh"), 0);

        // Shadow race prioritizes orthogonal protocol families first with staggered delays
        let ordered = vec![
            "baran://1.1.1.1:4443".to_string(),
            "sbsx://1.1.1.1:4444".to_string(),
            "wss://1.1.1.1:443".to_string(),
            "simorgh://1.1.1.1:8443".to_string(),
        ];
        let plan = plan_shadow_race(&ordered, 200, 4);
        assert_eq!(plan.len(), 4);
        assert_eq!(plan[0], ("baran://1.1.1.1:4443".to_string(), Duration::from_millis(0)));
        assert_eq!(plan[1], ("wss://1.1.1.1:443".to_string(), Duration::from_millis(200)));
        assert_eq!(plan[2], ("simorgh://1.1.1.1:8443".to_string(), Duration::from_millis(400)));
        assert_eq!(plan[3], ("sbsx://1.1.1.1:4444".to_string(), Duration::from_millis(600)));

        // FleetPathOracle integration pre-emptively penalizes carriers under confirmed quorum attack
        let (sk1, pk1) = crate::ed25519::keygen();
        let (sk2, pk2) = crate::ed25519::keygen();
        let now = 1_760_000_000u64;
        let mut oracle = crate::fleet_oracle::FleetPathOracle::new(vec![pk1, pk2]);
        let w1 = crate::fleet_oracle::FleetAdvisory::sign_wire(&sk1, now - 1, 700, 500, 95, "udp");
        let w2 = crate::fleet_oracle::FleetAdvisory::sign_wire(&sk2, now - 1, 750, 520, 92, "udp");
        oracle.ingest_wire(&w1, now);
        oracle.ingest_wire(&w2, now);
        let mut st2 = State::default();
        let addrs = vec!["udp://1.1.1.1:4443".to_string(), "simorgh://1.1.1.1:443".to_string()];
        let penalized = st2.apply_oracle_penalties(&oracle, &addrs, 2, 80.0, now);
        assert_eq!(penalized, 1);
        assert!(st2.failed.contains_key("udp://1.1.1.1:4443"));
    }
}
