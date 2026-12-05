//! Censor-Aware Contextual Bandit with Anti-Greyhole Survival Reward (v0.36).

use crate::censor::CensorRegime;
use std::collections::HashMap;

const MAX_ARMS: usize = 256;
const LAMBDA_VAR: f64 = 0.25;
const MU_RST: f64 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContextKey {
    pub regime_code: u8,
    pub hour_block: u8,
    pub tier_code: u8,
}

impl ContextKey {
    pub fn new(regime: CensorRegime, hour_utc: u8, tier_code: u8) -> Self {
        Self { regime_code: regime.code(), hour_block: (hour_utc % 24) / 4, tier_code }
    }

    pub fn label(self) -> String {
        format!("r{}_b{}_t{}", self.regime_code, self.hour_block, self.tier_code)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SurvivalOutcome {
    pub handshake_ok: bool,
    pub survival_ratio: f64,
    pub goodput_norm: f64,
    pub rst_killed: bool,
}

#[derive(Clone, Debug)]
pub struct ArmStats {
    pub n: u32,
    pub mean: f64,
    pub m2: f64,
    pub greyhole_strikes: u32,
    pub last_ts: u64,
}

impl Default for ArmStats {
    fn default() -> Self {
        Self { n: 0, mean: 0.5, m2: 0.04, greyhole_strikes: 0, last_ts: 0 }
    }
}

impl ArmStats {
    pub fn variance(&self) -> f64 {
        if self.n <= 1 {
            0.04
        } else {
            (self.m2 / ((self.n - 1) as f64)).clamp(0.0, 1.0)
        }
    }

    pub fn observe(&mut self, out: SurvivalOutcome, now: u64) {
        let var_before = self.variance();
        let base = if out.handshake_ok {
            out.survival_ratio.clamp(0.0, 1.0) * out.goodput_norm.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rst_pen = if out.rst_killed { 1.0 } else { 0.0 };
        let reward = (base - LAMBDA_VAR * var_before - MU_RST * rst_pen).clamp(0.0, 1.0);

        if out.handshake_ok && (out.survival_ratio < 0.25 || out.goodput_norm < 0.08) {
            self.greyhole_strikes = self.greyhole_strikes.saturating_add(1);
        } else if out.handshake_ok && out.survival_ratio >= 0.7 && out.goodput_norm >= 0.3 {
            self.greyhole_strikes = self.greyhole_strikes.saturating_sub(1);
        }

        self.n = self.n.saturating_add(1);
        let delta = reward - self.mean;
        self.mean += delta / (self.n as f64);
        let delta2 = reward - self.mean;
        self.m2 = (self.m2 + delta * delta2).max(0.0);
        self.last_ts = now;
    }

    pub fn fast_forget(&mut self, factor: f64) {
        let f = factor.clamp(0.1, 0.9);
        self.n = ((self.n as f64) * f).round().max(1.0) as u32;
        self.m2 *= f;
        self.mean = self.mean * f + 0.5 * (1.0 - f);
    }
}

pub fn stealth_explore_rate(regime: CensorRegime) -> f64 {
    match regime {
        CensorRegime::Clean => 0.12,
        CensorRegime::BandwidthThrottle | CensorRegime::RadioBurstFading => 0.06,
        CensorRegime::TcpRstInjection | CensorRegime::SniTlsBlocking => 0.02,
        CensorRegime::InternationalBlackout | CensorRegime::RouteFlapOrHijack => 0.01,
        _ => 0.04,
    }
}

#[derive(Clone, Debug, Default)]
pub struct ContextualBandit {
    arms: HashMap<String, ArmStats>,
}

impl ContextualBandit {
    pub fn new() -> Self {
        Self { arms: HashMap::new() }
    }

    pub fn len(&self) -> usize {
        self.arms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arms.is_empty()
    }

    fn key(ctx: ContextKey, arm: &str) -> String {
        format!("{}|{}", ctx.label(), arm)
    }

    pub fn observe(&mut self, ctx: ContextKey, arm: &str, out: SurvivalOutcome, now: u64) {
        let k = Self::key(ctx, arm);
        if self.arms.len() >= MAX_ARMS && !self.arms.contains_key(&k) {
            if let Some(oldest) = self
                .arms
                .iter()
                .min_by_key(|(_, v)| v.last_ts)
                .map(|(k, _)| k.clone())
            {
                self.arms.remove(&oldest);
            }
        }
        self.arms.entry(k).or_default().observe(out, now);
    }

    pub fn fast_forget_all(&mut self, factor: f64) {
        for st in self.arms.values_mut() {
            st.fast_forget(factor);
        }
    }

    pub fn score_arm(&self, ctx: ContextKey, arm: &str, regime: CensorRegime, rand_u64: u64) -> f64 {
        let k = Self::key(ctx, arm);
        let st = match self.arms.get(&k) {
            Some(s) => s,
            None => return 0.50 + stealth_explore_rate(regime) * 0.5,
        };
        let std_err = (st.variance() / (st.n.max(1) as f64)).sqrt();
        let u = ((rand_u64 & 0xFFFF) as f64) / 32767.5 - 1.0;
        let explore_scale = 0.35 + stealth_explore_rate(regime) * 4.0;
        let grey_pen = (st.greyhole_strikes.min(5) as f64) * 0.12;
        (st.mean + u * std_err * explore_scale - LAMBDA_VAR * st.variance() - grey_pen).clamp(0.0, 1.0)
    }

    pub fn select<'a>(
        &self,
        ctx: ContextKey,
        candidates: &[&'a str],
        regime: CensorRegime,
        seed: u64,
    ) -> Option<&'a str> {
        let mut best: Option<(&'a str, f64)> = None;
        let mut s = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        for &cand in candidates {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let sc = self.score_arm(ctx, cand, regime, s);
            if best.map_or(true, |(_, bs)| sc > bs) {
                best = Some((cand, sc));
            }
        }
        best.map(|(c, _)| c)
    }

    pub fn bonus_for(&self, arm: &str) -> i64 {
        let suffix = format!("|{arm}");
        let mut sum = 0.0f64;
        let mut cnt = 0u32;
        for (k, v) in &self.arms {
            if k.ends_with(&suffix) && v.n > 0 {
                sum += v.mean - (v.greyhole_strikes.min(5) as f64) * 0.10;
                cnt += 1;
            }
        }
        if cnt == 0 {
            return 0;
        }
        let avg = (sum / (cnt as f64)).clamp(0.0, 1.0);
        ((avg - 0.5) * 500.0) as i64
    }

    pub fn status(&self) -> String {
        format!("bandit: {} contextual arm(s) learned", self.arms.len())
    }

    pub fn to_text(&self) -> String {
        let mut keys: Vec<&String> = self.arms.keys().collect();
        keys.sort();
        let mut o = String::from("bandit|v1\n");
        for k in keys {
            let v = &self.arms[k];
            o.push_str(&format!(
                "arm|{}|{}|{}|{}|{}|{}\n",
                k,
                v.n,
                (v.mean * 10000.0).round() as i64,
                (v.m2 * 10000.0).round() as i64,
                v.greyhole_strikes,
                v.last_ts
            ));
        }
        o
    }

    pub fn from_text(text: &str) -> Self {
        let mut b = Self::new();
        for line in text.lines() {
            let p: Vec<&str> = line.trim().split('|').collect();
            if p.len() == 8 && p[0] == "arm" {
                if let (Ok(n), Ok(mean_i), Ok(m2_i), Ok(strikes), Ok(ts)) = (
                    p[3].parse::<u32>(),
                    p[4].parse::<i64>(),
                    p[5].parse::<i64>(),
                    p[6].parse::<u32>(),
                    p[7].parse::<u64>(),
                ) {
                    let full_key = format!("{}|{}", p[1], p[2]);
                    b.arms.insert(
                        full_key,
                        ArmStats {
                            n,
                            mean: (mean_i as f64 / 10000.0).clamp(0.0, 1.0),
                            m2: (m2_i as f64 / 10000.0).max(0.0),
                            greyhole_strikes: strikes,
                            last_ts: ts,
                        },
                    );
                }
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bandit_penalizes_greyhole_trap_and_prefers_survivor() {
        let mut b = ContextualBandit::new();
        let ctx = ContextKey::new(CensorRegime::TcpRstInjection, 21, 0);
        for t in 0..10u64 {
            b.observe(
                ctx,
                "trap_wss",
                SurvivalOutcome { handshake_ok: true, survival_ratio: 0.1, goodput_norm: 0.05, rst_killed: true },
                t,
            );
            b.observe(
                ctx,
                "good_masque",
                SurvivalOutcome { handshake_ok: true, survival_ratio: 0.95, goodput_norm: 0.85, rst_killed: false },
                t,
            );
        }
        let chosen = b.select(ctx, &["trap_wss", "good_masque"], CensorRegime::TcpRstInjection, 12345).unwrap();
        assert_eq!(chosen, "good_masque");
        assert!(b.bonus_for("good_masque") > b.bonus_for("trap_wss"));
        let back = ContextualBandit::from_text(&b.to_text());
        assert_eq!(back.len(), 2);
    }
}
