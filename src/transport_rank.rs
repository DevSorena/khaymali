//! Live transport health ranking (design idea #1).
//!
//! `auto://` used to try carriers in a fixed order (udp, ktunnel, wss, tcp+camo). If the first one
//! is throttled or blocked on this particular path, every new dial still pays its timeout first.
//! This module keeps a small in-memory table per `(exit address, carrier kind)`:
//!
//! * an EWMA of the success rate (fast-start: the first samples weigh more),
//! * an EWMA of the connect RTT of successful dials,
//! * the time of the last failure.
//!
//! `order()` sorts the carriers by score. Nothing is ever excluded - the caller still tries every
//! carrier, only the order changes - and both the success estimate and the failure penalty decay
//! with time, so a carrier that failed recently drifts back to its default position within
//! minutes to an hour instead of being buried for good.
//!
//! `KHAYMALI_TRANSPORT_RANK=off` restores the fixed order; `KHAYMALI_TRANSPORT_RANK_WINDOW=N`
//! (default 20) sets the EWMA window.

use crate::{predict, stats};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Udp,
    Ktunnel,
    Wss,
    Tcp,
    Sbsx,
    Zalzal,
    Shabnam,
    Sarab,
    Sangar,
    Badsaba,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Udp => "udp",
            Kind::Ktunnel => "ktunnel",
            Kind::Wss => "wss",
            Kind::Tcp => "tcp",
            Kind::Sbsx => "sbsx",
            Kind::Zalzal => "zalzal",
            Kind::Shabnam => "shabnam",
            Kind::Sarab => "sarab",
            Kind::Sangar => "sangar",
            Kind::Badsaba => "badsaba",
        }
    }
}

/// Success-rate belief for a carrier we have no data about (score 70 of 100).
const PRIOR_OK: f64 = 0.7;
/// A failure's score penalty (40 points) halves every 2 minutes.
const FAIL_HALF_LIFE_SECS: f64 = 120.0;
/// The success estimate drifts back to `PRIOR_OK` with a 5 minute half-life.
const OK_HALF_LIFE_SECS: f64 = 300.0;
const MAX_ENTRIES: usize = 512;

#[derive(Clone, Copy, Debug)]
struct Stat {
    ok: f64,
    rtt_ms: f64,
    last_fail: Option<Instant>,
    updated: Instant,
    n: u32,
}

#[derive(Debug)]
pub struct Ranker {
    map: HashMap<(String, Kind), Stat>,
    alpha: f64,
}

fn half_life(elapsed: Duration, hl_secs: f64) -> f64 {
    0.5f64.powf(elapsed.as_secs_f64() / hl_secs)
}

impl Ranker {
    pub fn new(window: usize) -> Self {
        let w = window.clamp(2, 200) as f64;
        Self { map: HashMap::new(), alpha: 2.0 / (w + 1.0) }
    }

    fn effective_ok(s: &Stat, now: Instant) -> f64 {
        let age = now.saturating_duration_since(s.updated);
        PRIOR_OK + (s.ok - PRIOR_OK) * half_life(age, OK_HALF_LIFE_SECS)
    }

    fn score(s: Option<&Stat>, now: Instant) -> f64 {
        let raw = match s {
            None => 100.0 * PRIOR_OK,
            Some(s) => {
                let mut v = 100.0 * Self::effective_ok(s, now);
                v -= (s.rtt_ms / 50.0).min(20.0);
                if let Some(f) = s.last_fail {
                    v -= 40.0 * half_life(now.saturating_duration_since(f), FAIL_HALF_LIFE_SECS);
                }
                v
            }
        };
        // Quantize so float noise never breaks ties (default order must win on equal scores).
        (raw * 2.0).round() / 2.0
    }

    /// Evicts the oldest `evict_n` entries by `updated` timestamp (LRU), keeping active exits warm.
    fn evict_lru(&mut self, evict_n: usize) {
        if self.map.is_empty() || evict_n == 0 {
            return;
        }
        let mut by_age: Vec<((String, Kind), Instant)> = self
            .map
            .iter()
            .map(|(k, v)| (k.clone(), v.updated))
            .collect();
        by_age.sort_by_key(|(_, ts)| *ts);
        for (k, _) in by_age.into_iter().take(evict_n) {
            self.map.remove(&k);
        }
    }

    pub fn record_at(&mut self, addr: &str, kind: Kind, ok: bool, rtt: Duration, now: Instant) {
        let key = (addr.to_string(), kind);
        if self.map.len() >= MAX_ENTRIES && !self.map.contains_key(&key) {
            // Evict oldest 12.5% instead of wiping the entire table so active exits keep their history.
            self.evict_lru((MAX_ENTRIES / 8).max(1));
        }
        let alpha = self.alpha;
        let e = self.map.entry(key).or_insert(Stat {
            ok: PRIOR_OK,
            rtt_ms: 0.0,
            last_fail: None,
            updated: now,
            n: 0,
        });
        let cur = Self::effective_ok(e, now);
        // Fast start: the first few samples move the estimate more than the steady-state alpha.
        let a = alpha.max(1.0 / (e.n as f64 + 2.0));
        e.ok = cur + a * ((if ok { 1.0 } else { 0.0 }) - cur);
        if ok {
            let ms = rtt.as_secs_f64() * 1000.0;
            e.rtt_ms = if e.rtt_ms <= 0.0 { ms } else { e.rtt_ms + alpha * (ms - e.rtt_ms) };
        } else {
            e.last_fail = Some(now);
        }
        e.updated = now;
        e.n = e.n.saturating_add(1);
    }

    /// Orders `default` carriers by live score plus an optional per-carrier boost function
    /// (used to inject `predict::survivor_boost` during outage-prone windows).
    pub fn order_at_with_boost<F>(&self, addr: &str, default: &[Kind], now: Instant, boost: F) -> Vec<Kind>
    where
        F: Fn(Kind) -> f64,
    {
        let mut v: Vec<(usize, Kind, f64)> = default
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                let base = Self::score(self.map.get(&(addr.to_string(), k)), now);
                let total = ((base + boost(k)) * 2.0).round() / 2.0;
                (i, k, total)
            })
            .collect();
        v.sort_by(|a, b| {
            b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0))
        });
        v.into_iter().map(|(_, k, _)| k).collect()
    }

    pub fn order_at(&self, addr: &str, default: &[Kind], now: Instant) -> Vec<Kind> {
        self.order_at_with_boost(addr, default, now, |_| 0.0)
    }

    /// Exports aggregate per-carrier score and success rate to `stats.rs` (Prometheus/Grafana).
    pub fn export_metrics_at(&self, now: Instant) {
        let all = [Kind::Sbsx, Kind::Udp, Kind::Ktunnel, Kind::Wss, Kind::Tcp];
        for kind in all {
            let mut sum_score = 0.0;
            let mut sum_ok = 0.0;
            let mut count = 0u32;
            for ((_, k), st) in &self.map {
                if *k == kind {
                    sum_score += Self::score(Some(st), now);
                    sum_ok += Self::effective_ok(st, now);
                    count += 1;
                }
            }
            if count > 0 {
                let avg_score_tenths = ((sum_score / count as f64) * 10.0).round().clamp(0.0, 1500.0) as i64;
                let avg_ok_pm = ((sum_ok / count as f64) * 1000.0).round().clamp(0.0, 1000.0) as i64;
                stats::update_transport_rank_metric(kind.as_str(), avg_score_tenths, avg_ok_pm);
            }
        }
    }
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("KHAYMALI_TRANSPORT_RANK")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

fn global() -> &'static Mutex<Ranker> {
    static R: OnceLock<Mutex<Ranker>> = OnceLock::new();
    R.get_or_init(|| {
        let w = std::env::var("KHAYMALI_TRANSPORT_RANK_WINDOW")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(20);
        Mutex::new(Ranker::new(w))
    })
}

/// Records the outcome of one dial attempt, exports Grafana metrics, and feeds outage survival
/// back into `predict` during outage/prewarm windows.
pub fn record(addr: &str, kind: Kind, ok: bool, rtt: Duration) {
    if !enabled() {
        return;
    }
    if ok {
        predict::record_carrier_survival(kind.as_str());
    }
    let now = Instant::now();
    let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.record_at(addr, kind, ok, rtt, now);
    g.export_metrics_at(now);
}

/// Order in which to try `default` carriers for `addr` right now (incorporating `predict`
/// outage-survivor boost when an outage-prone window is active).
pub fn order(addr: &str, default: &[Kind]) -> Vec<Kind> {
    if !enabled() {
        return default.to_vec();
    }
    // Read lock-free censor regime + vanguard blackout flag before taking the ranker lock.
    let blackout = stats::CENSOR_REGIME.load(std::sync::atomic::Ordering::Relaxed) == 1
        || crate::brain::with_vanguard(|v| v.is_blackout_frozen());
    let learned: Vec<(Kind, f64)> = default.iter().map(|&k| (k, learned_boost(k.as_str()))).collect();
    let g = global().lock().unwrap_or_else(|e| e.into_inner());
    g.order_at_with_boost(addr, default, Instant::now(), |k| {
        let l = learned.iter().find(|(lk, _)| *lk == k).map(|(_, b)| *b).unwrap_or(0.0);
        let dns_tier = if k == Kind::Badsaba {
            if blackout { 36.0 } else { -35.0 }
        } else {
            0.0
        };
        predict::survivor_boost(k.as_str()) + l + dns_tier
    })
}

/// Score nudge from the learned bandit reward of a carrier: 0 until it has at least 3 recent
/// samples, then `(reward - 0.5) * 20`, so at most +-10 points on the 0..100 scale.
fn learned_boost(carrier: &str) -> f64 {
    match crate::intelligence::global_carrier_reward(carrier) {
        Some((r, n)) if n >= 3 && r.is_finite() => (r.clamp(0.0, 1.0) - 0.5) * 20.0,
        _ => 0.0,
    }
}

/// Returns a concise human-readable live carrier ranking summary for `addr`.
pub fn summary(addr: &str) -> String {
    let all = [
        Kind::Zalzal, Kind::Shabnam, Kind::Sarab, Kind::Sangar,
        Kind::Sbsx, Kind::Udp, Kind::Ktunnel, Kind::Wss, Kind::Tcp, Kind::Badsaba,
    ];
    let ordered = order(addr, &all);
    ordered.into_iter().map(Kind::as_str).collect::<Vec<_>>().join(" > ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: [Kind; 4] = [Kind::Udp, Kind::Ktunnel, Kind::Wss, Kind::Tcp];

    #[test]
    fn unseen_carriers_keep_the_default_order() {
        let r = Ranker::new(20);
        assert_eq!(r.order_at("x:1", &DEF, Instant::now()), DEF.to_vec());
    }

    #[test]
    fn failures_sink_and_a_proven_carrier_rises() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        r.record_at("x:1", Kind::Udp, false, Duration::ZERO, t0);
        r.record_at("x:1", Kind::Ktunnel, false, Duration::ZERO, t0);
        r.record_at("x:1", Kind::Wss, true, Duration::from_millis(120), t0);
        let o = r.order_at("x:1", &DEF, t0);
        // proven wss first, untouched tcp second, the two failed carriers last (default order kept)
        assert_eq!(o, vec![Kind::Wss, Kind::Tcp, Kind::Udp, Kind::Ktunnel]);
    }

    #[test]
    fn addresses_are_ranked_independently() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        r.record_at("a:1", Kind::Udp, false, Duration::ZERO, t0);
        assert_eq!(r.order_at("b:1", &DEF, t0), DEF.to_vec());
        assert_ne!(r.order_at("a:1", &DEF, t0), DEF.to_vec());
    }

    #[test]
    fn a_failed_carrier_is_never_buried_forever() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        for _ in 0..5 {
            r.record_at("x:1", Kind::Udp, false, Duration::ZERO, t0);
        }
        assert_ne!(r.order_at("x:1", &DEF, t0)[0], Kind::Udp);
        // two hours later the penalty and the bad success estimate have both decayed away
        let later = t0 + Duration::from_secs(2 * 3600);
        assert_eq!(r.order_at("x:1", &DEF, later), DEF.to_vec());
    }

    #[test]
    fn entries_are_bounded() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        for i in 0..(MAX_ENTRIES + 50) {
            r.record_at(&format!("h{i}:1"), Kind::Tcp, true, Duration::from_millis(10), t0);
        }
        assert!(r.map.len() <= MAX_ENTRIES);
    }

    #[test]
    fn sbsx_participates_in_live_ranking() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        let all = [Kind::Sbsx, Kind::Udp, Kind::Ktunnel, Kind::Wss, Kind::Tcp];
        r.record_at("radio:4443", Kind::Udp, false, Duration::ZERO, t0);
        r.record_at("radio:4443", Kind::Sbsx, true, Duration::from_millis(55), t0);
        let o = r.order_at("radio:4443", &all, t0);
        assert_eq!(o[0], Kind::Sbsx);
        assert_eq!(*o.last().unwrap(), Kind::Udp);
    }

    #[test]
    fn lru_eviction_preserves_recent_active_exits() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        // Insert MAX_ENTRIES old entries
        for i in 0..MAX_ENTRIES {
            r.record_at(
                &format!("old{i}:1"),
                Kind::Tcp,
                true,
                Duration::from_millis(20),
                t0 + Duration::from_secs(i as u64),
            );
        }
        // Keep a hot exit freshly updated
        let hot_t = t0 + Duration::from_secs(MAX_ENTRIES as u64 + 50);
        r.record_at("old511:1", Kind::Tcp, true, Duration::from_millis(10), hot_t);
        // Trigger overflow with one new entry
        r.record_at("brand_new:1", Kind::Sbsx, true, Duration::from_millis(15), hot_t + Duration::from_secs(1));
        assert!(r.map.len() <= MAX_ENTRIES);
        assert!(r.map.contains_key(&("old511:1".to_string(), Kind::Tcp)), "hot active exit must survive LRU");
        assert!(r.map.contains_key(&("brand_new:1".to_string(), Kind::Sbsx)));
        assert!(!r.map.contains_key(&("old0:1".to_string(), Kind::Tcp)), "oldest entry must be evicted");
    }

    #[test]
    fn predict_boost_promotes_outage_survivor_carrier_and_exports_metrics() {
        let mut r = Ranker::new(20);
        let t0 = Instant::now();
        let all = [Kind::Udp, Kind::Sbsx, Kind::Wss, Kind::Tcp];
        r.record_at("e:443", Kind::Udp, true, Duration::from_millis(40), t0);
        r.record_at("e:443", Kind::Sbsx, true, Duration::from_millis(50), t0);
        // Without prewarm boost, Udp wins slightly on lower RTT
        assert_eq!(r.order_at("e:443", &all, t0)[0], Kind::Udp);
        // With predict survivor boost on Sbsx, Sbsx takes priority
        let boosted = r.order_at_with_boost("e:443", &all, t0, |k| if k == Kind::Sbsx { 15.0 } else { 0.0 });
        assert_eq!(boosted[0], Kind::Sbsx);
        r.export_metrics_at(t0);
        assert!(stats::RANK_SCORE_SBSX.load(std::sync::atomic::Ordering::Relaxed) > 0);
    }
}
