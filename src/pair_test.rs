//! Two-Server Paired Multi-Protocol Connection Tester & Smart Auto-Setup Engine (`src/pair_test.rs`).
//!
//! Server A (Kharej or Reverse Iran) runs `khaymali pair-test server --ip <IP>` and prints a
//! one-line copy-paste command (`khpair://<TOKEN>@<IP>:<PORT>?role=exit`).
//! Server B pastes that command: it probes 15 real wire protocols (TCP, TLS-Camo/SNI-Frag, WS,
//! WSS, SIMORGH, UDP, SBS-X, SBS-X+MORPH, BARAN, FNT, KAVIR, SARAB, PULSE-FHSS, DSSS-CHIRP,
//! BEACON-DNS), ranks them from strongest to blocked, sends the ranked table back to Server A so
//! BOTH servers display identical results, and saves an auto-setup `.env` recommendation.

use crate::autopilot::transport_family;
use crate::baran::{self, BaranKeys, PacketMeta};
use crate::evasion;
use crate::fountain;
use crate::kavir::{self, KavirEncoder, KavirKeys};
use crate::morph;
use crate::radio_wave::{BeaconDnsCodec, ChirpCodec};
use crate::sarab::{CoverHeaderMode, EpochKeyRing, PolyFrame};
use crate::sbsx::{self, SbsxHeader};
use crate::simorgh::EntropyBudgetShaper;
use crate::util::{ct_eq, hex, rand_bytes, unhex};
use anyhow::{bail, Context, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::Notify;
use tokio::time::timeout;

pub const DEFAULT_PAIR_PORT: u16 = 29440;
const PROBE_TIMEOUT: Duration = Duration::from_millis(1200);
const TCP_TIMEOUT: Duration = Duration::from_millis(3000);
const BURST_PROBES: usize = 8;
const TCP_BULK_BYTES: usize = 512 * 1024;
const UDP_SPEED_PKTS: usize = 32;

fn mac16(key: &[u8], label: &[u8], data: &[u8]) -> [u8; 16] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac accepts any key");
    m.update(b"khaymali/pairtest/v1/");
    m.update(label);
    m.update(data);
    let full = m.finalize().into_bytes();
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairLink {
    pub token: [u8; 16],
    pub host: String,
    pub base_port: u16,
    pub server_role: String,
}

impl PairLink {
    pub fn generate(host: &str, base_port: u16, server_role: &str) -> Self {
        Self {
            token: rand_bytes::<16>(),
            host: host.trim().to_string(),
            base_port,
            server_role: server_role.trim().to_ascii_lowercase(),
        }
    }

    pub fn to_uri(&self) -> String {
        let host_fmt = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!(
            "khpair://{}@{}:{}?role={}&v=1",
            hex(&self.token),
            host_fmt,
            self.base_port,
            self.server_role
        )
    }

    pub fn parse(uri: &str) -> Result<Self> {
        let raw = uri.trim().trim_matches('"').trim_matches('\'');
        let rest = raw
            .strip_prefix("khpair://")
            .context("pairing link must start with khpair://")?;
        let (tok_hex, after_at) = rest.split_once('@').context("missing '@' in khpair:// link")?;
        let tok_bytes = unhex(tok_hex).context("invalid hex token")?;
        if tok_bytes.len() != 16 {
            bail!("pairing token must be 16 bytes (32 hex chars)");
        }
        let mut token = [0u8; 16];
        token.copy_from_slice(&tok_bytes);

        let (hostport, query) = match after_at.split_once('?') {
            Some((hp, q)) => (hp, q),
            None => (after_at, ""),
        };
        let (host, port_s) = if let Some(inner) = hostport.strip_prefix('[') {
            let (h, tail) = inner.split_once("]:").context("invalid IPv6 host:port")?;
            (h.to_string(), tail)
        } else {
            let (h, p) = hostport.rsplit_once(':').context("missing :port in khpair:// link")?;
            (h.to_string(), p)
        };
        if host.is_empty() {
            bail!("empty host in khpair:// link");
        }
        let base_port: u16 = port_s.parse().context("invalid port in khpair:// link")?;
        if base_port == 0 || base_port > 65530 {
            bail!("base_port {base_port} must be in 1..=65530 (needs +4 UDP ports)");
        }
        let mut server_role = "exit".to_string();
        for kv in query.split('&') {
            if let Some((k, v)) = kv.split_once('=') {
                if k == "role" && !v.is_empty() {
                    server_role = v.to_ascii_lowercase();
                }
            }
        }
        Ok(Self { token, host, base_port, server_role })
    }
}

#[derive(Clone, Debug)]
pub struct ProtoProbeResult {
    pub name: String,
    pub family: &'static str,
    pub reachable: bool,
    pub sent: usize,
    pub received: usize,
    pub loss_pct: f64,
    pub rtt_ms: f64,
    pub jitter_ms: f64,
    pub throughput_mbps: f64,
    pub score: f64,
    pub verdict: &'static str,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct PairMatrixReport {
    pub host: String,
    pub base_port: u16,
    pub results: Vec<ProtoProbeResult>,
    pub best_primary: String,
    pub best_failover: String,
    pub recommended_morph: &'static str,
    pub recommended_sbsx_profile: &'static str,
}

impl PairMatrixReport {
    pub fn build(host: String, base_port: u16, mut results: Vec<ProtoProbeResult>) -> Self {
        results.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rtt_ms.total_cmp(&b.rtt_ms)));

        let best_primary = results
            .iter()
            .find(|r| r.reachable)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "auto".to_string());

        let primary_fam = results
            .iter()
            .find(|r| r.name == best_primary)
            .map(|r| r.family)
            .unwrap_or("tcp-stream");

        let best_failover = results
            .iter()
            .find(|r| r.reachable && r.name != best_primary && r.family != primary_fam)
            .or_else(|| results.iter().find(|r| r.reachable && r.name != best_primary))
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "wss".to_string());

        let sbsx_plain = results.iter().find(|r| r.name == "sbsx");
        let sbsx_morph = results.iter().find(|r| r.name == "sbsx+morph");
        let avg_loss = {
            let ok: Vec<f64> = results.iter().filter(|r| r.reachable).map(|r| r.loss_pct).collect();
            if ok.is_empty() { 100.0 } else { ok.iter().sum::<f64>() / ok.len() as f64 }
        };
        let blocked_cnt = results.iter().filter(|r| !r.reachable).count();

        let recommended_morph = match (sbsx_morph, sbsx_plain) {
            (Some(m), Some(p)) if m.reachable && (m.score >= p.score - 2.0 || blocked_cnt >= 2) => "auto",
            (Some(m), _) if m.reachable && avg_loss >= 5.0 => "auto",
            _ => "off",
        };
        let recommended_sbsx_profile = if blocked_cnt >= 6 || avg_loss >= 35.0 {
            "blackout"
        } else if blocked_cnt >= 2 || avg_loss >= 10.0 {
            "stealth"
        } else {
            "wisp"
        };

        Self {
            host,
            base_port,
            results,
            best_primary,
            best_failover,
            recommended_morph,
            recommended_sbsx_profile,
        }
    }

    pub fn format_table(&self) -> String {
        let mut out = String::new();
        out.push_str("\n==========================================================================================\n");
        out.push_str(&format!(
            "  KHAYMALI 2-SERVER PAIRED PROTOCOL MATRIX  ({}:{} .. +4)\n",
            self.host, self.base_port
        ));
        out.push_str("==========================================================================================\n");
        out.push_str(&format!(
            "  {:<2} {:<13} {:<12} {:<7} {:<8} {:<8} {:<8} {:<9} {:<6} {}\n",
            "#", "PROTOCOL", "FAMILY", "LOSS", "RTT", "JITTER", "SPEED", "VERDICT", "SCORE", "NOTE"
        ));
        out.push_str("------------------------------------------------------------------------------------------\n");
        for (i, r) in self.results.iter().enumerate() {
            let loss_s = format!("{:.0}%", r.loss_pct);
            let rtt_s = if r.reachable { format!("{:.1}ms", r.rtt_ms) } else { "-".into() };
            let jit_s = if r.reachable { format!("{:.1}ms", r.jitter_ms) } else { "-".into() };
            let spd_s = if r.throughput_mbps >= 0.1 {
                format!("{:.1}Mb", r.throughput_mbps)
            } else if r.throughput_mbps > 0.0 {
                format!("{:.0}Kb", r.throughput_mbps * 1000.0)
            } else if r.reachable {
                "ok".into()
            } else {
                "-".into()
            };
            let badge = if i == 0 && r.reachable { "BEST #1" } else { r.verdict };
            out.push_str(&format!(
                "  {:<2} {:<13} {:<12} {:<7} {:<8} {:<8} {:<8} {:<9} {:>5.1}  {}\n",
                i + 1, r.name, r.family, loss_s, rtt_s, jit_s, spd_s, badge, r.score, r.note
            ));
        }
        out.push_str("------------------------------------------------------------------------------------------\n");
        out.push_str(&format!("  [WINNER #1 PRIMARY]   {}\n", self.best_primary));
        out.push_str(&format!("  [WINNER #2 FAILOVER]  {} (orthogonal family)\n", self.best_failover));
        out.push_str(&format!(
            "  [AUTO-SETUP HINT]     KHAYMALI_MORPH={}  |  KHAYMALI_SBSX_PROFILE={}\n",
            self.recommended_morph, self.recommended_sbsx_profile
        ));
        out.push_str("==========================================================================================\n");
        out
    }

    pub fn to_env_text(&self) -> String {
        format!(
            "PAIR_HOST={}\nPAIR_BASE_PORT={}\nBEST_PRIMARY_CARRIER={}\nBEST_FAILOVER_CARRIER={}\nRECOMMENDED_MORPH={}\nRECOMMENDED_SBSX_PROFILE={}\n",
            self.host,
            self.base_port,
            self.best_primary,
            self.best_failover,
            self.recommended_morph,
            self.recommended_sbsx_profile
        )
    }
}

pub fn compute_proto_score(
    reachable: bool,
    loss_pct: f64,
    rtt_ms: f64,
    jitter_ms: f64,
    throughput_mbps: f64,
    resilience_bonus: f64,
) -> (f64, &'static str) {
    if !reachable || loss_pct >= 99.5 {
        return (0.0, "BLOCKED");
    }
    let loss = if loss_pct.is_finite() { loss_pct.clamp(0.0, 100.0) } else { 100.0 };
    let rtt = if rtt_ms.is_finite() && rtt_ms >= 0.0 { rtt_ms } else { 2000.0 };
    let jit = if jitter_ms.is_finite() && jitter_ms >= 0.0 { jitter_ms } else { 500.0 };
    let mbps = if throughput_mbps.is_finite() && throughput_mbps > 0.0 { throughput_mbps } else { 0.0 };

    let mut score = 88.0;
    score -= loss * 1.15;
    score -= (rtt / 20.0).min(28.0);
    score -= (jit / 10.0).min(14.0);
    score += (mbps.min(100.0) / 10.0).min(10.0);
    score += resilience_bonus.clamp(0.0, 6.0);
    let score = score.clamp(1.0, 100.0);

    let verdict = if score >= 82.0 {
        "STRONG"
    } else if score >= 62.0 {
        "GOOD"
    } else if score >= 35.0 {
        "DEGRADED"
    } else {
        "WEAK"
    };
    (score, verdict)
}

fn rtt_stats(samples_ms: &[f64]) -> (f64, f64) {
    if samples_ms.is_empty() {
        return (0.0, 0.0);
    }
    let mean = samples_ms.iter().sum::<f64>() / samples_ms.len() as f64;
    let jitter = if samples_ms.len() < 2 {
        0.0
    } else {
        let diffs: f64 = samples_ms.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        diffs / (samples_ms.len() - 1) as f64
    };
    (mean, jitter)
}

async fn maybe_serve_tcp_bulk(stream: &mut TcpStream) {
    let mut cmd = [0u8; 4];
    if timeout(Duration::from_millis(600), stream.read_exact(&mut cmd)).await.is_ok()
        && &cmd == b"BULK"
    {
        let chunk = vec![0x5Au8; 64 * 1024];
        let mut sent = 0usize;
        while sent < TCP_BULK_BYTES {
            if timeout(Duration::from_secs(6), stream.write_all(&chunk)).await.is_err() {
                break;
            }
            sent += chunk.len();
        }
        let _ = stream.flush().await;
    }
}

async fn measure_tcp_bulk_mbps(stream: &mut TcpStream) -> f64 {
    if stream.write_all(b"BULK").await.is_err() {
        return 0.0;
    }
    let bt0 = Instant::now();
    let mut buf = vec![0u8; 32 * 1024];
    let mut got = 0usize;
    while got < TCP_BULK_BYTES {
        let want = (TCP_BULK_BYTES - got).min(buf.len());
        match timeout(Duration::from_secs(6), stream.read(&mut buf[..want])).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => got += n,
        }
    }
    if got < 32 * 1024 {
        return 0.0;
    }
    let secs = bt0.elapsed().as_secs_f64().max(1e-4);
    (got as f64 * 8.0) / (secs * 1_000_000.0)
}

async fn handle_tcp_client(
    mut stream: TcpStream,
    token: [u8; 16],
    done_notify: Arc<Notify>,
    report_slot: Arc<tokio::sync::Mutex<Option<String>>>,
) {
    let _ = stream.set_nodelay(true);
    let mut head = [0u8; 4];
    if timeout(TCP_TIMEOUT, stream.read_exact(&mut head)).await.is_err() {
        return;
    }

    match &head {
        b"KTCP" => {
            let mut body = [0u8; 32];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut body)).await.is_err() {
                return;
            }
            if !ct_eq(&body[16..], &mac16(&token, b"tcp", &body[..16])) {
                return;
            }
            let ack = mac16(&token, b"tcp-ok", &body[..16]);
            let _ = stream.write_all(b"KTOK").await;
            let _ = stream.write_all(&ack).await;
            maybe_serve_tcp_bulk(&mut stream).await;
        }
        [0x16, 0x03, _, _] => {
            let mut len_b = [0u8; 2];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut len_b)).await.is_err() {
                return;
            }
            let n = u16::from_be_bytes(len_b) as usize;
            if n < 32 || n > 4096 {
                return;
            }
            let mut body = vec![0u8; n];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut body)).await.is_err() {
                return;
            }
            let nonce = &body[n - 32..n - 16];
            let tag = &body[n - 16..];
            if !ct_eq(tag, &mac16(&token, b"camo", nonce)) {
                return;
            }
            let mut reply = vec![0x16, 0x03, 0x03, 0x00, 0x10];
            reply.extend_from_slice(&mac16(&token, b"camo-ok", nonce));
            let _ = stream.write_all(&reply).await;
            maybe_serve_tcp_bulk(&mut stream).await;
        }
        b"GET " => {
            let mut req = Vec::with_capacity(512);
            req.extend_from_slice(&head);
            let mut tmp = [0u8; 512];
            let deadline = Instant::now() + TCP_TIMEOUT;
            while Instant::now() < deadline && req.len() < 2048 {
                let Ok(Ok(n)) = timeout(Duration::from_millis(800), stream.read(&mut tmp)).await else {
                    break;
                };
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&tmp[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&req);
            let Some(line) = text.lines().find(|l| l.starts_with("X-Kh-Auth:")) else {
                return;
            };
            let auth = line.trim_start_matches("X-Kh-Auth:").trim();
            let Ok(raw_auth) = unhex(auth) else { return };
            if raw_auth.len() != 32 || !ct_eq(&raw_auth[16..], &mac16(&token, b"ws", &raw_auth[..16])) {
                return;
            }
            let ack = hex(&mac16(&token, b"ws-ok", &raw_auth[..16]));
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nX-Kh-Ack: {ack}\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            maybe_serve_tcp_bulk(&mut stream).await;
        }
        b"KSMG" => {
            let mut lb = [0u8; 2];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut lb)).await.is_err() {
                return;
            }
            let n = u16::from_be_bytes(lb) as usize;
            if n < 32 || n > 4096 {
                return;
            }
            let mut buf = vec![0u8; n];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut buf)).await.is_err() {
                return;
            }
            let shaper = EntropyBudgetShaper::new(5.5, 128);
            let Some(inner) = shaper.unshape(&buf) else { return };
            if inner.len() < 32 {
                return;
            }
            let nonce = &inner[..16];
            let tag = &inner[inner.len() - 16..];
            if !ct_eq(tag, &mac16(&token, b"simorgh", nonce)) {
                return;
            }
            let ack = mac16(&token, b"simorgh-ok", nonce);
            let _ = stream.write_all(b"KSOK").await;
            let _ = stream.write_all(&ack).await;
            maybe_serve_tcp_bulk(&mut stream).await;
        }
        b"KREP" => {
            let mut hdr = [0u8; 20];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut hdr)).await.is_err() {
                return;
            }
            let rlen = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            if rlen == 0 || rlen > 65536 {
                return;
            }
            let mut body = vec![0u8; rlen];
            if timeout(TCP_TIMEOUT, stream.read_exact(&mut body)).await.is_err() {
                return;
            }
            if !ct_eq(&hdr[4..20], &mac16(&token, b"report", &body)) {
                return;
            }
            *report_slot.lock().await = Some(String::from_utf8_lossy(&body).to_string());
            let _ = stream.write_all(b"KRAC").await;
            done_notify.notify_one();
        }
        _ => {}
    }
}

async fn run_udp_responder(sock: Arc<UdpSocket>, token: [u8; 16], stop: Arc<Notify>) {
    let b_keys = BaranKeys::new(&token);
    let k_rx = KavirKeys::derive(&token, false);
    let k_tx = KavirKeys::derive(&token, true);
    let ring = EpochKeyRing::from_secret(&token);
    let pf_quic = PolyFrame::new(CoverHeaderMode::QuicShort, ring.cover_cid(77, 1));
    let pf_stun = PolyFrame::new(CoverHeaderMode::StunLike, ring.cover_cid(77, 1));
    let chirp = ChirpCodec::new(&token);
    let beacon = BeaconDnsCodec::new(&token, "kh.test").ok();
    let mut morph_hint = false;
    let mut buf = vec![0u8; 2048];

    loop {
        let recv = tokio::select! {
            _ = stop.notified() => break,
            r = sock.recv_from(&mut buf) => r,
        };
        let Ok((n, src)) = recv else { continue };
        let pkt = &buf[..n];

        if n == 30 && (&pkt[0..4] == b"KUDP" || &pkt[0..4] == b"KFHS") {
            let lbl = &pkt[0..4];
            if ct_eq(&pkt[14..30], &mac16(&token, lbl, &pkt[4..14])) {
                let mut rep = Vec::with_capacity(30);
                rep.extend_from_slice(lbl);
                rep.extend_from_slice(&pkt[4..14]);
                rep.extend_from_slice(&mac16(&token, b"udp-ok", &pkt[4..14]));
                let _ = sock.send_to(&rep, src).await;
            }
            continue;
        }
        if n > 20 && &pkt[0..4] == b"KFNT" {
            if ct_eq(&pkt[4..20], &mac16(&token, b"fnt", &pkt[20..])) {
                if let Some(dp) = fountain::parse_data(&pkt[20..]) {
                    let mut rep = Vec::with_capacity(24);
                    rep.extend_from_slice(b"KFOK");
                    rep.extend_from_slice(&dp.gen.to_be_bytes());
                    rep.extend_from_slice(&mac16(&token, b"fnt-ok", &dp.gen.to_be_bytes()));
                    let _ = sock.send_to(&rep, src).await;
                }
            }
            continue;
        }
        if n > 8 && &pkt[0..4] == b"KBCN" {
            if let (Some(bc), Ok(q)) = (&beacon, std::str::from_utf8(&pkt[4..])) {
                if let Some((seq, payload)) = bc.decode_qname(q) {
                    if let Ok(reply_q) = bc.encode_qname(seq, &payload) {
                        let mut rep = Vec::with_capacity(4 + reply_q.len());
                        rep.extend_from_slice(b"KBOK");
                        rep.extend_from_slice(reply_q.as_bytes());
                        let _ = sock.send_to(&rep, src).await;
                    }
                }
            }
            continue;
        }
        if let Some((seq, _sf, plain)) = chirp.despread_one(pkt) {
            if let Ok(mut replies) = chirp.spread(seq, 1, &plain) {
                if let Some(r) = replies.pop() {
                    let _ = sock.send_to(&r, src).await;
                }
            }
            continue;
        }
        if let Some(inner) = pf_quic.unwrap(pkt).or_else(|| pf_stun.unwrap(pkt)) {
            if inner.len() == 24 && ct_eq(&inner[8..24], &mac16(&token, b"sarab", &inner[..8])) {
                let mut body = Vec::with_capacity(24);
                body.extend_from_slice(&inner[..8]);
                body.extend_from_slice(&mac16(&token, b"sarab-ok", &inner[..8]));
                let wire = if pf_quic.unwrap(pkt).is_some() { pf_quic.wrap(&body) } else { pf_stun.wrap(&body) };
                let _ = sock.send_to(&wire, src).await;
                continue;
            }
        }
        if let Some((meta, sym)) = baran::open(&b_keys, pkt) {
            let reply = baran::seal(&b_keys, &meta, &sym, 0);
            let _ = sock.send_to(&reply, src).await;
            continue;
        }
        if let Some(frame) = kavir::open_frame(&k_rx, pkt) {
            let reply = kavir::seal_frame(&k_tx, &frame);
            let _ = sock.send_to(&reply, src).await;
            continue;
        }
        if let Some((hdr, payload)) = sbsx::open_wire_with_hint(&token, pkt, &mut morph_hint) {
            let sealed = sbsx::seal_frame(&token, &hdr, &payload, 0);
            let wire = if morph_hint {
                let p = morph::derive_profile(&token, 1, morph::Family::Quic);
                morph::wrap_in_place(&token, sealed, &p, 0)
            } else {
                sealed
            };
            let _ = sock.send_to(&wire, src).await;
            continue;
        }
    }
}

pub async fn run_pair_server(
    bind_ip: &str,
    public_ip: &str,
    base_port: u16,
    role: &str,
    max_wait: Duration,
    print_banner: bool,
) -> Result<(PairLink, Option<String>)> {
    let tcp_listener = TcpListener::bind((bind_ip, base_port))
        .await
        .with_context(|| format!("bind pair-test TCP {bind_ip}:{base_port}"))?;
    let actual_base = tcp_listener.local_addr()?.port();
    let link = PairLink::generate(public_ip, actual_base, role);

    let mut udp_socks = Vec::with_capacity(4);
    for off in 1..=4u16 {
        let s = UdpSocket::bind((bind_ip, actual_base.saturating_add(off)))
            .await
            .with_context(|| format!("bind pair-test UDP {bind_ip}:{}", actual_base + off))?;
        udp_socks.push(Arc::new(s));
    }

    let stop = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    let report_slot: Arc<tokio::sync::Mutex<Option<String>>> = Arc::new(tokio::sync::Mutex::new(None));

    let mut handles = Vec::new();
    for s in udp_socks {
        let st = stop.clone();
        let tok = link.token;
        handles.push(tokio::spawn(async move { run_udp_responder(s, tok, st).await }));
    }

    if print_banner {
        let uri = link.to_uri();
        println!("\n================================================================================");
        println!("  KHAYMALI 2-SERVER PAIRED CONNECTION TEST — RESPONDER READY ({})", role.to_uppercase());
        println!("  Listening on TCP {} + UDP {}..{}", actual_base, actual_base + 1, actual_base + 4);
        println!("================================================================================");
        println!("  Copy & paste ONE of the commands below on your OTHER server:\n");
        println!("  1) Via khaymali-manager (interactive + 1-click Smart Auto-Setup):");
        println!("     khaymali-manager conntest join \"{uri}\"\n");
        println!("  2) Direct CLI:");
        println!("     khaymali pair-test client \"{uri}\"\n");
        println!("  Waiting up to {}s for the paired server to run all 15 protocol tests...", max_wait.as_secs());
        println!("================================================================================\n");
    }

    let accept_loop = async {
        loop {
            tokio::select! {
                _ = done.notified() => break,
                res = tcp_listener.accept() => {
                    if let Ok((stream, _)) = res {
                        let tok = link.token;
                        let dn = done.clone();
                        let rs = report_slot.clone();
                        tokio::spawn(async move {
                            handle_tcp_client(stream, tok, dn, rs).await;
                        });
                    }
                }
            }
        }
    };
    let _ = timeout(max_wait, accept_loop).await;
    stop.notify_waiters();
    for h in handles {
        h.abort();
    }
    let received_report = report_slot.lock().await.clone();
    if print_banner {
        if let Some(ref rep) = received_report {
            println!("{rep}");
        } else {
            println!("[pair-test] timed out waiting for peer report.");
        }
    }
    Ok((link, received_report))
}

async fn resolve_target(host: &str, port: u16) -> Result<SocketAddr> {
    tokio::net::lookup_host((host, port))
        .await
        .with_context(|| format!("resolve {host}:{port}"))?
        .next()
        .context("no resolved IP address")
}

async fn probe_tcp_raw(addr: SocketAddr, token: [u8; 16]) -> ProtoProbeResult {
    let mut rtts = Vec::new();
    let mut mbps = 0.0;
    let mut ok = 0usize;
    let mut err_note = String::new();
    for i in 0..3 {
        let t0 = Instant::now();
        match timeout(TCP_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(mut s)) => {
                let _ = s.set_nodelay(true);
                let nonce = rand_bytes::<16>();
                let tag = mac16(&token, b"tcp", &nonce);
                let mut req = Vec::with_capacity(36);
                req.extend_from_slice(b"KTCP");
                req.extend_from_slice(&nonce);
                req.extend_from_slice(&tag);
                if timeout(TCP_TIMEOUT, s.write_all(&req)).await.is_ok() {
                    let mut rep = [0u8; 20];
                    if timeout(TCP_TIMEOUT, s.read_exact(&mut rep)).await.is_ok()
                        && &rep[0..4] == b"KTOK"
                        && ct_eq(&rep[4..20], &mac16(&token, b"tcp-ok", &nonce))
                    {
                        rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                        ok += 1;
                        if i == 0 {
                            mbps = measure_tcp_bulk_mbps(&mut s).await;
                        }
                    } else {
                        err_note = "RST/timeout".into();
                    }
                }
            }
            _ => err_note = "connect blocked".into(),
        }
    }
    let loss = 100.0 * (1.0 - ok as f64 / 3.0);
    let (rtt, jit) = rtt_stats(&rtts);
    let (score, verdict) = compute_proto_score(ok > 0, loss, rtt, jit, mbps, 0.0);
    ProtoProbeResult {
        name: "tcp".into(), family: transport_family("tcp"), reachable: ok > 0, sent: 3, received: ok,
        loss_pct: loss, rtt_ms: rtt, jitter_ms: jit, throughput_mbps: mbps, score, verdict,
        note: if ok > 0 { "direct TCP + 512K burst".into() } else { err_note },
    }
}

async fn probe_tcp_camo_sni(addr: SocketAddr, token: [u8; 16]) -> ProtoProbeResult {
    let mut rtts = Vec::new();
    let mut mbps = 0.0;
    let mut ok = 0usize;
    let mut note = "TLS-Camo + SNI frag".to_string();
    for i in 0..3 {
        let t0 = Instant::now();
        if let Ok(Ok(mut s)) = timeout(TCP_TIMEOUT, TcpStream::connect(addr)).await {
            let nonce = rand_bytes::<16>();
            let tag = mac16(&token, b"camo", &nonce);
            let sni = b"www.cloudflare.com";
            let mut body = vec![0x01u8; 110];
            body[40..40 + sni.len()].copy_from_slice(sni);
            body.extend_from_slice(&nonce);
            body.extend_from_slice(&tag);
            let mut pkt = vec![0x16, 0x03, 0x01, 0x00];
            pkt.extend_from_slice(&(body.len() as u16).to_be_bytes());
            pkt.extend_from_slice(&body);
            if timeout(TCP_TIMEOUT, evasion::write_fragmented(&mut s, &pkt)).await.is_ok() {
                let mut rep = [0u8; 21];
                if timeout(TCP_TIMEOUT, s.read_exact(&mut rep)).await.is_ok()
                    && rep[0] == 0x16
                    && ct_eq(&rep[5..21], &mac16(&token, b"camo-ok", &nonce))
                {
                    rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                    ok += 1;
                    if i == 0 {
                        mbps = measure_tcp_bulk_mbps(&mut s).await;
                    }
                } else {
                    note = "possible DPI/SNI RST".into();
                }
            }
        }
    }
    let loss = 100.0 * (1.0 - ok as f64 / 3.0);
    let (rtt, jit) = rtt_stats(&rtts);
    let (score, verdict) = compute_proto_score(ok > 0, loss, rtt, jit, mbps, 3.0);
    ProtoProbeResult {
        name: "tcp+camo".into(), family: transport_family("tcp"), reachable: ok > 0, sent: 3, received: ok,
        loss_pct: loss, rtt_ms: rtt, jitter_ms: jit, throughput_mbps: mbps, score, verdict, note,
    }
}

async fn probe_ws_upgrade(addr: SocketAddr, token: [u8; 16], label: &str, host_hdr: &str) -> ProtoProbeResult {
    let mut rtts = Vec::new();
    let mut mbps = 0.0;
    let mut ok = 0usize;
    for i in 0..3 {
        let t0 = Instant::now();
        if let Ok(Ok(mut s)) = timeout(TCP_TIMEOUT, TcpStream::connect(addr)).await {
            let _ = s.set_nodelay(true);
            let nonce = rand_bytes::<16>();
            let tag = mac16(&token, b"ws", &nonce);
            let mut auth = Vec::with_capacity(32);
            auth.extend_from_slice(&nonce);
            auth.extend_from_slice(&tag);
            let req = format!(
                "GET /ws HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nX-Kh-Auth: {}\r\n\r\n",
                hex(&auth)
            );
            if timeout(TCP_TIMEOUT, s.write_all(req.as_bytes())).await.is_ok() {
                let mut buf = [0u8; 512];
                if let Ok(Ok(n)) = timeout(TCP_TIMEOUT, s.read(&mut buf)).await {
                    let resp = String::from_utf8_lossy(&buf[..n]);
                    let want = hex(&mac16(&token, b"ws-ok", &nonce));
                    if resp.contains("101 Switching") && resp.contains(&want) {
                        rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                        ok += 1;
                        if i == 0 {
                            mbps = measure_tcp_bulk_mbps(&mut s).await;
                        }
                    }
                }
            }
        }
    }
    let loss = 100.0 * (1.0 - ok as f64 / 3.0);
    let (rtt, jit) = rtt_stats(&rtts);
    let bonus = if label == "wss" { 4.0 } else { 2.5 };
    let (score, verdict) = compute_proto_score(ok > 0, loss, rtt, jit, mbps, bonus);
    ProtoProbeResult {
        name: label.into(), family: transport_family(label), reachable: ok > 0, sent: 3, received: ok,
        loss_pct: loss, rtt_ms: rtt, jitter_ms: jit, throughput_mbps: mbps, score, verdict,
        note: if ok > 0 { "HTTP 101 upgrade OK".into() } else { "HTTP/WS blocked".into() },
    }
}

async fn probe_simorgh(addr: SocketAddr, token: [u8; 16]) -> ProtoProbeResult {
    let shaper = EntropyBudgetShaper::new(5.5, 128);
    let mut rtts = Vec::new();
    let mut mbps = 0.0;
    let mut ok = 0usize;
    for i in 0..3u32 {
        let t0 = Instant::now();
        if let Ok(Ok(mut s)) = timeout(TCP_TIMEOUT, TcpStream::connect(addr)).await {
            let _ = s.set_nodelay(true);
            let nonce = rand_bytes::<16>();
            let pad = rand_bytes::<96>();
            let mut inner = Vec::with_capacity(128);
            inner.extend_from_slice(&nonce);
            inner.extend_from_slice(&pad);
            inner.extend_from_slice(&mac16(&token, b"simorgh", &nonce));
            let shaped = shaper.shape(&inner, 0x51A0_0000 + i);
            let mut wire = Vec::with_capacity(6 + shaped.len());
            wire.extend_from_slice(b"KSMG");
            wire.extend_from_slice(&(shaped.len() as u16).to_be_bytes());
            wire.extend_from_slice(&shaped);
            if timeout(TCP_TIMEOUT, s.write_all(&wire)).await.is_ok() {
                let mut rep = [0u8; 20];
                if timeout(TCP_TIMEOUT, s.read_exact(&mut rep)).await.is_ok()
                    && &rep[0..4] == b"KSOK"
                    && ct_eq(&rep[4..20], &mac16(&token, b"simorgh-ok", &nonce))
                {
                    rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                    ok += 1;
                    if i == 0 {
                        mbps = measure_tcp_bulk_mbps(&mut s).await;
                    }
                }
            }
        }
    }
    let loss = 100.0 * (1.0 - ok as f64 / 3.0);
    let (rtt, jit) = rtt_stats(&rtts);
    let (score, verdict) = compute_proto_score(ok > 0, loss, rtt, jit, mbps, 5.5);
    ProtoProbeResult {
        name: "simorgh".into(), family: transport_family("simorgh"), reachable: ok > 0, sent: 3, received: ok,
        loss_pct: loss, rtt_ms: rtt, jitter_ms: jit, throughput_mbps: mbps, score, verdict,
        note: if ok > 0 { "entropy-cover + microflow".into() } else { "blocked".into() },
    }
}

async fn probe_udp_burst<FMake, FCheck>(
    name: &str,
    family_key: &str,
    targets: &[SocketAddr],
    count: usize,
    resilience_bonus: f64,
    note_ok: &str,
    mut make_pkt: FMake,
    mut check_reply: FCheck,
) -> ProtoProbeResult
where
    FMake: FnMut(usize) -> Vec<u8>,
    FCheck: FnMut(usize, &[u8]) -> bool,
{
    let bind_addr = if targets[0].is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let Ok(sock) = UdpSocket::bind(bind_addr).await else {
        return ProtoProbeResult {
            name: name.into(), family: transport_family(family_key), reachable: false, sent: count, received: 0,
            loss_pct: 100.0, rtt_ms: 0.0, jitter_ms: 0.0, throughput_mbps: 0.0, score: 0.0, verdict: "BLOCKED",
            note: "local udp bind failed".into(),
        };
    };
    let mut rtts = Vec::new();
    let mut ok = 0usize;
    let mut rbuf = vec![0u8; 2048];
    for i in 0..count {
        let target = targets[i % targets.len()];
        let pkt = make_pkt(i);
        let t0 = Instant::now();
        if sock.send_to(&pkt, target).await.is_err() {
            continue;
        }
        if let Ok(Ok((n, _))) = timeout(PROBE_TIMEOUT, sock.recv_from(&mut rbuf)).await {
            if check_reply(i, &rbuf[..n]) {
                rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                ok += 1;
            }
        }
    }
    let mut mbps = 0.0;
    if ok > 0 {
        // Pipelined UDP burst throughput measurement (reuses valid protocol frames)
        let burst_pkts: Vec<Vec<u8>> = (0..count).map(|i| make_pkt(i)).collect();
        let bt0 = Instant::now();
        for j in 0..UDP_SPEED_PKTS {
            let pkt = &burst_pkts[j % burst_pkts.len()];
            let target = targets[j % targets.len()];
            let _ = sock.send_to(pkt, target).await;
        }
        let mut rx_bytes = 0usize;
        let mut rx_pkts = 0usize;
        let deadline = Instant::now() + Duration::from_millis(650);
        while rx_pkts < UDP_SPEED_PKTS {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            match timeout(rem.min(Duration::from_millis(250)), sock.recv_from(&mut rbuf)).await {
                Ok(Ok((n, _))) if n > 0 => {
                    rx_bytes += n;
                    rx_pkts += 1;
                }
                _ => break,
            }
        }
        if rx_bytes > 0 {
            let secs = bt0.elapsed().as_secs_f64().max(1e-4);
            // Measure round-trip wire volume (tx + rx) in Mbps
            mbps = (rx_bytes as f64 * 2.0 * 8.0) / (secs * 1_000_000.0);
        }
    }
    let loss = 100.0 * (1.0 - ok as f64 / count.max(1) as f64);
    let (rtt, jit) = rtt_stats(&rtts);
    let (score, verdict) = compute_proto_score(ok > 0, loss, rtt, jit, mbps, resilience_bonus);
    ProtoProbeResult {
        name: name.into(), family: transport_family(family_key), reachable: ok > 0, sent: count, received: ok,
        loss_pct: loss, rtt_ms: rtt, jitter_ms: jit, throughput_mbps: mbps, score, verdict,
        note: if ok > 0 { note_ok.into() } else { "UDP dropped/blocked".into() },
    }
}

pub async fn run_pair_client(
    link: &PairLink,
    out_env_path: Option<&str>,
    out_txt_path: Option<&str>,
) -> Result<PairMatrixReport> {
    let tcp_addr = resolve_target(&link.host, link.base_port).await?;
    let mut udp_addrs = Vec::with_capacity(4);
    for off in 1..=4u16 {
        udp_addrs.push(SocketAddr::new(tcp_addr.ip(), link.base_port.saturating_add(off)));
    }
    let tok = link.token;
    let mut results = Vec::with_capacity(15);

    results.push(probe_tcp_raw(tcp_addr, tok).await);
    results.push(probe_tcp_camo_sni(tcp_addr, tok).await);
    results.push(probe_ws_upgrade(tcp_addr, tok, "ws", "cdn.example.com").await);
    results.push(probe_ws_upgrade(tcp_addr, tok, "wss", "www.cloudflare.com").await);
    results.push(probe_simorgh(tcp_addr, tok).await);

    let u0 = &[udp_addrs[0]];
    let udp_nonces: Vec<[u8; 10]> = (0..BURST_PROBES)
        .map(|i| {
            let mut n = [0u8; 10];
            n[0..2].copy_from_slice(&(i as u16).to_be_bytes());
            n[2..10].copy_from_slice(&rand_bytes::<8>());
            n
        })
        .collect();
    results.push(
        probe_udp_burst(
            "udp", "udp", u0, BURST_PROBES, 1.0, "raw UDP datagrams",
            |i| {
                let n = udp_nonces[i];
                let mut p = Vec::with_capacity(30);
                p.extend_from_slice(b"KUDP");
                p.extend_from_slice(&n);
                p.extend_from_slice(&mac16(&tok, b"KUDP", &n));
                p
            },
            |i, r| r.len() == 30 && &r[0..4] == b"KUDP" && &r[4..14] == &udp_nonces[i] && ct_eq(&r[14..30], &mac16(&tok, b"udp-ok", &udp_nonces[i])),
        )
        .await,
    );

    results.push(
        probe_udp_burst(
            "sbsx", "sbsx", u0, BURST_PROBES, 4.5, "Cauchy RS-FEC zero-fp",
            |i| {
                let hdr = SbsxHeader { wire_salt: rand_bytes::<4>(), session_id: 0x3701, burst_id: (i + 1) as u32, shard_idx: 0, data_k: 1, parity_m: 0, flags: 0, payload_len: 0 };
                sbsx::seal_frame(&tok, &hdr, b"sbsx-pair-probe", 16)
            },
            |i, r| sbsx::open_frame(&tok, r).is_some_and(|(h, p)| h.burst_id == (i + 1) as u32 && p == b"sbsx-pair-probe"),
        )
        .await,
    );

    let morph_prof = morph::derive_profile(&tok, 1, morph::Family::Quic);
    results.push(
        probe_udp_burst(
            "sbsx+morph", "sbsx", u0, BURST_PROBES, 5.5, "SBS-X + QUIC grid MORPH",
            |i| {
                let hdr = SbsxHeader { wire_salt: rand_bytes::<4>(), session_id: 0x3702, burst_id: (i + 1) as u32, shard_idx: 0, data_k: 1, parity_m: 0, flags: 0, payload_len: 0 };
                let sealed = sbsx::seal_frame(&tok, &hdr, b"sbsx-morph-probe", 0);
                morph::wrap_in_place(&tok, sealed, &morph_prof, i as u32)
            },
            |i, r| sbsx::open_wire(&tok, r).is_some_and(|(h, p)| h.burst_id == (i + 1) as u32 && p == b"sbsx-morph-probe"),
        )
        .await,
    );

    let b_keys = BaranKeys::new(&tok);
    results.push(
        probe_udp_burst(
            "baran", "baran", &[udp_addrs[0], udp_addrs[1]], BURST_PROBES, 5.5, "GF(2) rateless multipath",
            |i| {
                let meta = PacketMeta { gen_id: 10, seq: i as u32, data_len: 96, sym_len: 96, path_seq: i as u16, flags: 0 };
                baran::seal(&b_keys, &meta, &[0x42u8; 96], 12)
            },
            |i, r| baran::open(&b_keys, r).is_some_and(|(m, s)| m.seq == i as u32 && s.len() == 96),
        )
        .await,
    );

    let fnt_enc = fountain::GenEncoder::new(1, &[0x77u8; 128], 64).expect("fnt enc");
    results.push(
        probe_udp_burst(
            "fnt", "fnt", u0, BURST_PROBES, 5.0, "GF(2) fountain rateless",
            |i| {
                let fp = fnt_enc.packet(i as u32);
                let mut w = Vec::with_capacity(20 + fp.len());
                w.extend_from_slice(b"KFNT");
                w.extend_from_slice(&mac16(&tok, b"fnt", &fp));
                w.extend_from_slice(&fp);
                w
            },
            |_, r| r.len() == 24 && &r[0..4] == b"KFOK" && ct_eq(&r[8..24], &mac16(&tok, b"fnt-ok", &r[4..8])),
        )
        .await,
    );

    let k_tx = KavirKeys::derive(&tok, false);
    let k_rx = KavirKeys::derive(&tok, true);
    let mut k_enc = KavirEncoder::new(96, 16, 4).expect("kavir enc");
    results.push(
        probe_udp_burst(
            "kavir", "kavir", u0, BURST_PROBES, 5.0, "0-RTT sliding RLNC",
            |i| {
                let msg = format!("kavir-pair-{i:02}").into_bytes();
                let frames = k_enc.push_data(&msg).expect("push");
                kavir::seal_frame(&k_tx, &frames[0])
            },
            |i, r| kavir::open_frame(&k_rx, r).is_some_and(|f| f.seq == i as u64),
        )
        .await,
    );

    let ring = EpochKeyRing::from_secret(&tok);
    let pf_q = PolyFrame::new(CoverHeaderMode::QuicShort, ring.cover_cid(77, 1));
    let pf_s = PolyFrame::new(CoverHeaderMode::StunLike, ring.cover_cid(77, 1));
    let sarab_nonces: Vec<[u8; 8]> = (0..BURST_PROBES).map(|_| rand_bytes::<8>()).collect();
    results.push(
        probe_udp_burst(
            "sarab", "sarab", u0, BURST_PROBES, 5.2, "QUIC/STUN PolyFrame cover",
            |i| {
                let n = sarab_nonces[i];
                let mut body = Vec::with_capacity(24);
                body.extend_from_slice(&n);
                body.extend_from_slice(&mac16(&tok, b"sarab", &n));
                if i % 2 == 0 { pf_q.wrap(&body) } else { pf_s.wrap(&body) }
            },
            |i, r| {
                pf_q.unwrap(r)
                    .or_else(|| pf_s.unwrap(r))
                    .is_some_and(|b| b.len() == 24 && &b[..8] == &sarab_nonces[i] && ct_eq(&b[8..24], &mac16(&tok, b"sarab-ok", &sarab_nonces[i])))
            },
        )
        .await,
    );

    let fhss_nonces: Vec<[u8; 10]> = (0..BURST_PROBES)
        .map(|i| {
            let mut n = [0u8; 10];
            n[0..2].copy_from_slice(&(i as u16).to_be_bytes());
            n[2..10].copy_from_slice(&rand_bytes::<8>());
            n
        })
        .collect();
    results.push(
        probe_udp_burst(
            "fhss", "fhss", &udp_addrs, BURST_PROBES, 5.0, "4-port crypto FHSS hop",
            |i| {
                let n = fhss_nonces[i];
                let mut p = Vec::with_capacity(30);
                p.extend_from_slice(b"KFHS");
                p.extend_from_slice(&n);
                p.extend_from_slice(&mac16(&tok, b"KFHS", &n));
                p
            },
            |i, r| r.len() == 30 && &r[0..4] == b"KFHS" && &r[4..14] == &fhss_nonces[i] && ct_eq(&r[14..30], &mac16(&tok, b"udp-ok", &fhss_nonces[i])),
        )
        .await,
    );

    let chirp = ChirpCodec::new(&tok);
    results.push(
        probe_udp_burst(
            "chirp", "chirp", u0, BURST_PROBES, 4.8, "LoRa-style SF3 spread",
            |i| {
                let mut cs = chirp.spread((i + 1) as u32, 3, b"chirp-blackout-probe").expect("spread");
                cs.swap_remove(i % 3)
            },
            |i, r| chirp.despread_one(r).is_some_and(|(s, _, p)| s == (i + 1) as u32 && p == b"chirp-blackout-probe"),
        )
        .await,
    );

    let beacon = BeaconDnsCodec::new(&tok, "kh.test")?;
    results.push(
        probe_udp_burst(
            "beacon", "beacon", u0, BURST_PROBES, 4.5, "RFC1035 DNS Base32 frame",
            |i| {
                let q = beacon.encode_qname(i as u16, b"beacon-sos-v37").expect("qname");
                let mut w = Vec::with_capacity(4 + q.len());
                w.extend_from_slice(b"KBCN");
                w.extend_from_slice(q.as_bytes());
                w
            },
            |i, r| {
                r.len() > 4
                    && &r[0..4] == b"KBOK"
                    && std::str::from_utf8(&r[4..])
                        .ok()
                        .and_then(|q| beacon.decode_qname(q))
                        .is_some_and(|(s, p)| s == i as u16 && p == b"beacon-sos-v37")
            },
        )
        .await,
    );

    let report = PairMatrixReport::build(link.host.clone(), link.base_port, results);
    let table = report.format_table();

    if let Some(p) = out_env_path {
        let _ = std::fs::write(p, report.to_env_text());
    }
    if let Some(p) = out_txt_path {
        let _ = std::fs::write(p, &table);
    }

    if let Ok(Ok(mut s)) = timeout(TCP_TIMEOUT, TcpStream::connect(tcp_addr)).await {
        let bytes = table.as_bytes();
        let tag = mac16(&tok, b"report", bytes);
        let mut pkt = Vec::with_capacity(24 + bytes.len());
        pkt.extend_from_slice(b"KREP");
        pkt.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        pkt.extend_from_slice(&tag);
        pkt.extend_from_slice(bytes);
        let _ = timeout(TCP_TIMEOUT, s.write_all(&pkt)).await;
        let mut ack = [0u8; 4];
        let _ = timeout(Duration::from_secs(2), s.read_exact(&mut ack)).await;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_link_roundtrips_ipv4_and_ipv6() {
        let l4 = PairLink::generate("185.10.20.30", 29440, "exit");
        assert_eq!(PairLink::parse(&l4.to_uri()).unwrap(), l4);
        let l6 = PairLink::generate("2001:db8::1", 29440, "entry");
        assert_eq!(PairLink::parse(&l6.to_uri()).unwrap(), l6);
        assert!(PairLink::parse("http://bad").is_err());
        assert!(PairLink::parse("khpair://short@1.2.3.4:29440").is_err());
    }

    #[tokio::test]
    async fn paired_two_server_matrix_tests_all_15_protocols_and_delivers_report() {
        let base = 45000u16 + (rand_bytes::<1>()[0] as u16) * 10;
        let link = PairLink::generate("127.0.0.1", base, "exit");
        let tcp_listener = TcpListener::bind(("127.0.0.1", base)).await.unwrap();
        let mut udp_socks = Vec::new();
        for off in 1..=4u16 {
            udp_socks.push(Arc::new(UdpSocket::bind(("127.0.0.1", base + off)).await.unwrap()));
        }
        let stop = Arc::new(Notify::new());
        let done = Arc::new(Notify::new());
        let report_slot: Arc<tokio::sync::Mutex<Option<String>>> = Arc::new(tokio::sync::Mutex::new(None));
        let mut hs = Vec::new();
        for s in udp_socks {
            let st = stop.clone();
            let tok = link.token;
            hs.push(tokio::spawn(async move { run_udp_responder(s, tok, st).await }));
        }
        let tok_tcp = link.token;
        let dn_tcp = done.clone();
        let rs_tcp = report_slot.clone();
        let acc = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = dn_tcp.notified() => break,
                    res = tcp_listener.accept() => {
                        if let Ok((st, _)) = res {
                            let d2 = dn_tcp.clone();
                            let r2 = rs_tcp.clone();
                            tokio::spawn(async move { handle_tcp_client(st, tok_tcp, d2, r2).await; });
                        }
                    }
                }
            }
        });

        let report = run_pair_client(&link, None, None).await.unwrap();
        assert_eq!(report.results.len(), 15);
        for r in &report.results {
            assert!(r.reachable, "protocol {} should pass on loopback: {:?}", r.name, r);
            assert!(r.score > 50.0, "protocol {} score too low: {}", r.name, r.score);
        }
        assert_ne!(report.best_primary, report.best_failover);
        let server_got = report_slot.lock().await.clone();
        assert!(server_got.as_deref().is_some_and(|t| t.contains("WINNER #1 PRIMARY")));

        stop.notify_waiters();
        let _ = acc.await;
        for h in hs { h.abort(); }
    }
}
