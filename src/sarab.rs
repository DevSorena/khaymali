//! SARAB (سراب): Asymmetric Uplink/Downlink Decoupling, Low-Entropy PolyFrame & Chaff Pacer.

use crate::util::{ct_eq, now_unix};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::time::{Duration, Instant};

pub const EPOCH_SECS: u64 = 60;
pub const TOKEN_LEN: usize = 12;
pub const DIR_UPLINK: u8 = 0x01;
pub const DIR_DOWNLINK: u8 = 0x02;

#[derive(Clone)]
pub struct EpochKeyRing {
    master: [u8; 32],
}

impl EpochKeyRing {
    pub fn new(master: [u8; 32]) -> Self {
        Self { master }
    }

    pub fn from_secret(secret: &[u8]) -> Self {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(b"khaymali/sarab/kdf/v1")
            .expect("hmac accepts any key");
        mac.update(secret);
        let out: [u8; 32] = mac.finalize().into_bytes().into();
        Self { master: out }
    }

    pub fn epoch_of(unix_secs: u64) -> u64 {
        unix_secs / EPOCH_SECS
    }

    pub fn derive_token(&self, session_id: u64, direction: u8, epoch: u64) -> [u8; TOKEN_LEN] {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.master)
            .expect("hmac accepts 32-byte key");
        mac.update(b"khaymali/sarab/epoch/v1");
        mac.update(&session_id.to_be_bytes());
        mac.update(&[direction]);
        mac.update(&epoch.to_be_bytes());
        let full = mac.finalize().into_bytes();
        let mut out = [0u8; TOKEN_LEN];
        out.copy_from_slice(&full[..TOKEN_LEN]);
        out
    }

    pub fn token_now(&self, session_id: u64, direction: u8) -> [u8; TOKEN_LEN] {
        self.derive_token(session_id, direction, Self::epoch_of(now_unix()))
    }

    pub fn verify_at(&self, session_id: u64, direction: u8, candidate: &[u8], unix_secs: u64) -> bool {
        if candidate.len() != TOKEN_LEN {
            return false;
        }
        let ep = Self::epoch_of(unix_secs);
        let mut ok = false;
        for cand_ep in [ep.saturating_sub(1), ep, ep.saturating_add(1)] {
            let expected = self.derive_token(session_id, direction, cand_ep);
            if ct_eq(candidate, &expected) {
                ok = true;
            }
        }
        ok
    }

    pub fn verify_now(&self, session_id: u64, direction: u8, candidate: &[u8]) -> bool {
        self.verify_at(session_id, direction, candidate, now_unix())
    }

    pub fn cover_cid(&self, session_id: u64, epoch: u64) -> [u8; 8] {
        let tok = self.derive_token(session_id, 0xCC, epoch);
        [tok[0], tok[1], tok[2], tok[3], tok[4], tok[5], tok[6], tok[7]]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverHeaderMode {
    QuicShort,
    StunLike,
    Dtls13AppData,
}

#[derive(Clone, Copy, Debug)]
pub struct PolyFrame {
    mode: CoverHeaderMode,
    cid: [u8; 8],
}

impl PolyFrame {
    pub fn new(mode: CoverHeaderMode, cid: [u8; 8]) -> Self {
        Self { mode, cid }
    }

    pub fn overhead(&self) -> usize {
        match self.mode {
            CoverHeaderMode::QuicShort => 9,
            CoverHeaderMode::StunLike => 20,
            CoverHeaderMode::Dtls13AppData => 13,
        }
    }

    fn stun_len_mask(&self) -> u32 {
        u32::from_be_bytes([self.cid[0], self.cid[1], self.cid[2], self.cid[3]]) ^ 0x5A3C_96F1
    }

    pub fn wrap_into(&self, payload: &[u8], out: &mut Vec<u8>) {
        out.clear();
        match self.mode {
            CoverHeaderMode::QuicShort => {
                out.reserve(9 + payload.len());
                // RFC 9000 Short Header: fixed bit 0x40 set, remaining 6 bits randomized per packet
                let r = crate::util::rand_bytes::<1>()[0];
                out.push(0x40 | (r & 0x3F));
                out.extend_from_slice(&self.cid);
                out.extend_from_slice(payload);
            }
            CoverHeaderMode::StunLike => {
                let pad = (4 - (payload.len() % 4)) % 4;
                let total_attr = (payload.len() + pad).min(u16::MAX as usize) as u16;
                let masked_len = (payload.len() as u32) ^ self.stun_len_mask();
                out.reserve(20 + payload.len() + pad);
                out.extend_from_slice(&0x0001u16.to_be_bytes());
                out.extend_from_slice(&total_attr.to_be_bytes());
                out.extend_from_slice(&0x2112_A442u32.to_be_bytes());
                out.extend_from_slice(&self.cid);
                out.extend_from_slice(&masked_len.to_be_bytes());
                out.extend_from_slice(payload);
                for _ in 0..pad {
                    out.push(0);
                }
            }
            CoverHeaderMode::Dtls13AppData => {
                // RFC 6347 / DTLS 1.2/1.3 AppData record: 0x17 0xfe 0xfd + 8B epoch/seq(cid) + 2B len
                out.reserve(13 + payload.len());
                out.extend_from_slice(&[0x17, 0xFE, 0xFD]);
                out.extend_from_slice(&self.cid);
                out.extend_from_slice(&(payload.len().min(u16::MAX as usize) as u16).to_be_bytes());
                out.extend_from_slice(payload);
            }
        }
    }

    pub fn wrap(&self, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.overhead() + payload.len() + 3);
        self.wrap_into(payload, &mut out);
        out
    }

    pub fn unwrap<'a>(&self, wire: &'a [u8]) -> Option<&'a [u8]> {
        match self.mode {
            CoverHeaderMode::QuicShort => {
                if wire.len() < 9 || (wire[0] & 0x40) == 0 || wire[1..9] != self.cid {
                    return None;
                }
                Some(&wire[9..])
            }
            CoverHeaderMode::StunLike => {
                if wire.len() < 20
                    || wire[0..2] != [0x00, 0x01]
                    || wire[4..8] != [0x21, 0x12, 0xA4, 0x42]
                    || wire[8..16] != self.cid
                {
                    return None;
                }
                let inner = &wire[20..];
                let raw_word = u32::from_be_bytes([wire[16], wire[17], wire[18], wire[19]]);
                let declared = (raw_word ^ self.stun_len_mask()) as usize;
                if declared > inner.len() || inner.len() - declared > 3 {
                    return None;
                }
                Some(&inner[..declared])
            }
            CoverHeaderMode::Dtls13AppData => {
                if wire.len() < 13
                    || wire[0..3] != [0x17, 0xFE, 0xFD]
                    || wire[3..11] != self.cid
                {
                    return None;
                }
                let declared = u16::from_be_bytes([wire[11], wire[12]]) as usize;
                let inner = &wire[13..];
                if declared != inner.len() {
                    return None;
                }
                Some(inner)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChaffPacer {
    min_gap: Duration,
    max_gap: Duration,
    last_tx: Instant,
    budget_bytes_per_sec: usize,
    spent_bytes: usize,
    window_start: Instant,
    enabled: bool,
}

impl ChaffPacer {
    pub fn new(min_gap: Duration, max_gap: Duration, budget_bytes_per_sec: usize, now: Instant) -> Self {
        Self {
            min_gap,
            max_gap: max_gap.max(min_gap),
            last_tx: now,
            budget_bytes_per_sec,
            spent_bytes: 0,
            window_start: now,
            enabled: budget_bytes_per_sec > 0,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn note_real_tx(&mut self, now: Instant) {
        self.last_tx = now;
    }

    pub fn maybe_chaff(&mut self, now: Instant, rng_u64: u64) -> Option<usize> {
        if !self.enabled || self.budget_bytes_per_sec == 0 {
            return None;
        }
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.spent_bytes = 0;
        }
        let span_ms = self.max_gap.saturating_sub(self.min_gap).as_millis() as u64;
        let jitter = if span_ms == 0 { 0 } else { rng_u64 % (span_ms + 1) };
        let target_gap = self.min_gap + Duration::from_millis(jitter);
        if now.duration_since(self.last_tx) < target_gap {
            return None;
        }
        let size = 96 + ((rng_u64 >> 16) as usize % 160);
        if self.spent_bytes.saturating_add(size) > self.budget_bytes_per_sec {
            return None;
        }
        self.spent_bytes += size;
        self.last_tx = now;
        Some(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_tokens_handle_clock_skew_and_reject_wrong_dir_or_old_epoch() {
        let ring = EpochKeyRing::from_secret(b"super-secret-sarab");
        let base_ts = 1_700_000_000u64;
        let ep = EpochKeyRing::epoch_of(base_ts);
        let tok_up = ring.derive_token(42, DIR_UPLINK, ep);
        assert!(ring.verify_at(42, DIR_UPLINK, &tok_up, base_ts));
        assert!(ring.verify_at(42, DIR_UPLINK, &tok_up, base_ts + EPOCH_SECS));
        assert!(ring.verify_at(42, DIR_UPLINK, &tok_up, base_ts - EPOCH_SECS));
        assert!(!ring.verify_at(42, DIR_UPLINK, &tok_up, base_ts + 2 * EPOCH_SECS));
        assert!(!ring.verify_at(42, DIR_DOWNLINK, &tok_up, base_ts));
        assert!(!ring.verify_at(99, DIR_UPLINK, &tok_up, base_ts));
    }

    #[test]
    fn polyframe_quic_and_stun_roundtrip_and_reject_tampering() {
        let ring = EpochKeyRing::from_secret(b"poly-key");
        let cid = ring.cover_cid(7, 100);
        for mode in [CoverHeaderMode::QuicShort, CoverHeaderMode::StunLike] {
            let pf = PolyFrame::new(mode, cid);
            let inner = b"encrypted-baran-payload-bytes";
            let wire = pf.wrap(inner);
            assert_eq!(pf.unwrap(&wire), Some(&inner[..]));
            let mut bad = wire.clone();
            bad[0] ^= 0xFF;
            assert!(pf.unwrap(&bad).is_none());
            assert!(pf.unwrap(&wire[..4]).is_none());
        }
    }

    #[test]
    fn chaff_pacer_respects_idle_gap_and_budget() {
        let t0 = Instant::now();
        let mut p = ChaffPacer::new(Duration::from_millis(100), Duration::from_millis(200), 300, t0);
        assert!(p.maybe_chaff(t0 + Duration::from_millis(50), 123).is_none());
        assert!(p.maybe_chaff(t0 + Duration::from_millis(250), 0x0001_0000).is_some());
        p.note_real_tx(t0 + Duration::from_millis(260));
        assert!(p.maybe_chaff(t0 + Duration::from_millis(300), 999).is_none());
        p.set_enabled(false);
        assert!(p.maybe_chaff(t0 + Duration::from_secs(5), 999).is_none());
    }
}
