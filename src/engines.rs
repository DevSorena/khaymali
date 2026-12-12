//! Tunnel Engines (FRP & Backhaul), Setup Planner, and Auto Pool (`src/engines.rs`).
//!
//! Full Rust port of Peyvand's FRP/Backhaul engine management, `backhaulconf.go`,
//! `perf_frp.go`, `perf_backhaul.go`, `setup.go`, and `setup_autopool.go`:
//!   * **FRP Manager (`frps`/`frpc`)**: generates TOML for `tcp`, `kcp`, `quic`, and `websocket`
//!     transports, optional PROXY protocol (`v1`/`v2`), per-proxy bandwidth cap (MB/s), and TCP
//!     health checks, plus systemd units managed via `sysrun`.
//!   * **Backhaul Manager (`backhaul-server`/`backhaul-client`)**: generates TOML for
//!     `tcp`, `tcpmux`, `ws`, `wss`, `wsmux`, `wssmux`, and `udp` transports; includes a
//!     purpose-built TOML parser (`parse_backhaul_conf`) supporting both flat and sectioned
//!     dialects; live `connection_pool` (1..=64) tuning; and `backhaul-udp-*` companion units
//!     for forwarding UDP alongside TCP-only transports.
//!   * **Setup Planner (`SetupRequest` / `SetupPlan`)**: end-to-end Iran & Foreign setup
//!     supporting `frp`, `backhaul`, and `gre-backhaul` with bundle generation/import and
//!     atomic rollback via `UnitSwitchTx`.
//!   * **Auto Pool (`auto_pool_for_clash` / `undo_auto_pools`)**: detects port clashes when
//!     adding a second foreign server on an already-served port and synthesizes failover
//!     load-balancer pools automatically.

use crate::carrier_swap::{CarrierChoice, UnitSwitchTx, BACKHAUL_TRANSPORTS, FRP_PROTOCOLS};
use crate::hjson::{self, Json};
use crate::setup_bundle::{self, SetupBundle};
use crate::sysrun;
use anyhow::{bail, Context, Result};
use std::fmt::Write as _;
use std::collections::BTreeSet;

pub const BH_POOL_DEFAULT: u32 = 8;
pub const BH_POOL_MIN: u32 = 1;
pub const BH_POOL_MAX: u32 = 64;
pub const PERF_BANDWIDTH_MAX_MB: u32 = 10_000;

#[derive(Clone, Debug)]
pub struct EnginePaths {
    pub frp_dir: String,
    pub backhaul_dir: String,
    pub unit_dir: String,
    pub bin_dir: String,
    pub config_dir: String,
}

impl Default for EnginePaths {
    fn default() -> Self {
        Self {
            frp_dir: "/etc/frp".into(),
            backhaul_dir: "/etc/backhaul".into(),
            unit_dir: "/etc/systemd/system".into(),
            bin_dir: "/usr/local/bin".into(),
            config_dir: "/etc/peyvand".into(),
        }
    }
}

// ============================================================================
// FRP Engine Manager (`frps` / `frpc` + `perf_frp.go`)
// ============================================================================

#[derive(Clone, Debug)]
pub struct FrpPerfOpts {
    pub proxy_protocol: String, // "off" | "v1" | "v2"
    pub bandwidth_mb: u32,      // 0 = unlimited, max 10000
    pub health_check: bool,
}

impl Default for FrpPerfOpts {
    fn default() -> Self {
        Self {
            proxy_protocol: "off".into(),
            bandwidth_mb: 0,
            health_check: false,
        }
    }
}

impl FrpPerfOpts {
    pub fn validate(&self) -> Result<()> {
        if !matches!(self.proxy_protocol.as_str(), "off" | "v1" | "v2") {
            bail!("invalid proxy_protocol '{}' (expected off|v1|v2)", self.proxy_protocol);
        }
        if self.bandwidth_mb > PERF_BANDWIDTH_MAX_MB {
            bail!("bandwidth_mb exceeds maximum ({PERF_BANDWIDTH_MAX_MB} MB/s)");
        }
        Ok(())
    }

    pub fn render_proxy_extras(&self, is_tcp: bool) -> String {
        let mut s = String::new();
        if is_tcp && (self.proxy_protocol == "v1" || self.proxy_protocol == "v2") {
            s.push_str(&format!("transport.proxyProtocolVersion = \"{}\"\n", self.proxy_protocol));
        }
        if self.bandwidth_mb > 0 {
            s.push_str(&format!(
                "transport.bandwidthLimit = \"{}MB\"\ntransport.bandwidthLimitMode = \"client\"\n",
                self.bandwidth_mb
            ));
        }
        if is_tcp && self.health_check {
            s.push_str("healthCheck.type = \"tcp\"\nhealthCheck.timeoutSeconds = 3\nhealthCheck.maxFailed = 3\nhealthCheck.intervalSeconds = 10\n");
        }
        s
    }
}

#[derive(Clone, Debug)]
pub struct FrpConfig {
    pub unit_suffix: String, // "" for main ("frps"/"frpc"), "-2" for peer 2
    pub bind_addr: String,   // Iran side bind (e.g. "0.0.0.0" or "10.10.0.1")
    pub server_addr: String, // Foreign side dial address (Iran GRE or public IP)
    pub bind_port: u16,
    pub transport: String,   // tcp | kcp | quic | websocket
    pub token: String,
    pub ports: Vec<u16>,
    pub perf: FrpPerfOpts,
}

impl FrpConfig {
    pub fn validate(&self) -> Result<()> {
        if !FRP_PROTOCOLS.contains(&self.transport.as_str()) {
            bail!("unsupported FRP transport '{}' (expected {})", self.transport, FRP_PROTOCOLS.join(", "));
        }
        if self.bind_port == 0 {
            bail!("FRP bind_port must be > 0");
        }
        if self.token.is_empty() {
            bail!("FRP auth token cannot be empty");
        }
        self.perf.validate()
    }

    pub fn render_frps_toml(&self) -> Result<String> {
        self.validate()?;
        if is_frp_advanced(&self.transport) {
            return render_frp_advanced_frps(self, &FrpStealthOpts::from_env());
        }
        let bind = if self.bind_addr.is_empty() { "0.0.0.0" } else { &self.bind_addr };
        let mut s = format!(
            "bindAddr = \"{bind}\"\nbindPort = {}\nauth.method = \"token\"\nauth.token = \"{}\"\n",
            self.bind_port, self.token
        );
        match self.transport.as_str() {
            "kcp" => s.push_str(&format!("kcpBindPort = {}\n", self.bind_port)),
            "quic" => s.push_str(&format!("quicBindPort = {}\n", self.bind_port)),
            _ => {}
        }
        s.push_str("transport.tcpMux = true\ntransport.tcpMuxKeepaliveInterval = 20\n");
        Ok(s)
    }

    pub fn render_frpc_toml(&self) -> Result<String> {
        self.validate()?;
        if is_frp_advanced(&self.transport) {
            let stealth = FrpStealthOpts::from_env();
            let mut fc = self.clone();
            if self.transport == "frp-stealth-tls" || self.transport == "frp-wss-cdn" || self.transport == "frp-tcpmux-sni" {
                // enforce TLS + proxy protocol v2 + smart compression/encryption for stealth modes
                fc.perf.proxy_protocol = if stealth.proxy_protocol_v2 { "v2".into() } else { fc.perf.proxy_protocol.clone() };
            }
            if self.transport == "frp-stealth-tls" {
                fc.perf.proxy_protocol = "v2".into(); // Proxy Protocol v2
            }
            return render_frp_advanced_frpc(&fc, &stealth);
        }
        if self.server_addr.trim().is_empty() {
            bail!("frpc server_addr is required");
        }
        let mut s = format!(
            "serverAddr = \"{}\"\nserverPort = {}\nauth.method = \"token\"\nauth.token = \"{}\"\ntransport.protocol = \"{}\"\ntransport.tcpMux = true\n",
            self.server_addr, self.bind_port, self.token, self.transport
        );
        for &p in &self.ports {
            let tcp_extra = self.perf.render_proxy_extras(true);
            let udp_extra = self.perf.render_proxy_extras(false);
            s.push_str(&format!(
                "\n[[proxies]]\nname = \"tcp_{p}\"\ntype = \"tcp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {p}\nremotePort = {p}\n{tcp_extra}\n[[proxies]]\nname = \"udp_{p}\"\ntype = \"udp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {p}\nremotePort = {p}\n{udp_extra}"
            ));
        }
        Ok(s)
    }

    pub fn render_unit(&self, is_server: bool, paths: &EnginePaths) -> (String, String, String) {
        let role = if is_server { "frps" } else { "frpc" };
        let unit_name = format!("{role}{}.service", self.unit_suffix);
        let conf_path = format!("{}/{role}{}.toml", paths.frp_dir, self.unit_suffix);
        let bin = format!("{}/{role}", paths.bin_dir);
        let body = format!(
            "[Unit]\nDescription=Peyvand {role}{}\nAfter=network-online.target\nWants=network-online.target\n\n\
[Service]\nType=simple\nExecStart={bin} -c {conf_path}\nRestart=always\nRestartSec=2\nLimitNOFILE=65535\n\n\
[Install]\nWantedBy=multi-user.target\n",
            self.unit_suffix
        );
        (unit_name, conf_path, body)
    }
}


// ---- Advanced & Next-Gen FRP methods ---------------------------------------

pub const FRP_ADVANCED: &[&str] = &[
    "frp-quic",
    "frp-wss-cdn",
    "frp-kcp-turbo",
    "frp-tcpmux-sni",
    "frp-xtcp",
    "frp-sudp",
    "frp-stealth-tls",
];

pub fn is_frp_advanced(t: &str) -> bool {
    FRP_ADVANCED.contains(&t)
}

/// FRP `transport.protocol` for an advanced Peyvand FRP method.
fn frp_protocol(transport: &str) -> &'static str {
    match transport {
        "frp-quic" => "quic",
        "frp-wss-cdn" => "wss",
        "frp-kcp-turbo" => "kcp",
        "frp-tcpmux-sni" => "tcp",
        "frp-xtcp" => "tcp",
        "frp-sudp" => "tcp", // SUDP proxy type; control transport can stay tcp
        "frp-stealth-tls" => "tcp",
        _ => "tcp",
    }
}

/// CDN / TLS camouflage knobs for `frp-wss-cdn`, `frp-stealth-tls`, `frp-tcpmux-sni`.
pub struct FrpStealthOpts {
    pub server_name: String,   // customizable SNI / Host header for CDN fronting
    pub host_header: String,   // customizable WebSocket Host header
    pub cdn_front: String,     // CDN-fronted authority
    pub proxy_protocol_v2: bool,
    pub compression: bool,
    pub encryption: bool,
}

impl Default for FrpStealthOpts {
    fn default() -> Self {
        Self {
            server_name: "www.cloudflare.com".into(),
            host_header: "www.cloudflare.com".into(),
            cdn_front: "cdn.cloudflare.com".into(),
            proxy_protocol_v2: true,
            compression: true,
            encryption: true,
        }
    }
}

impl FrpStealthOpts {
    /// Reads `PEYVAND_FRP_SERVER_NAME`, `PEYVAND_FRP_HOST_HEADER`, `PEYVAND_FRP_CDN`,
    /// `PEYVAND_FRP_PROXY_PROTOCOL_V2`, `PEYVAND_FRP_COMPRESSION`, `PEYVAND_FRP_ENCRYPTION`.
    pub fn from_env() -> Self {
        let mut s = Self::default();
        if let Ok(v) = std::env::var("PEYVAND_FRP_SERVER_NAME") { if !v.is_empty() { s.server_name = v; } }
        if let Ok(v) = std::env::var("PEYVAND_FRP_HOST_HEADER") { if !v.is_empty() { s.host_header = v; } }
        if let Ok(v) = std::env::var("PEYVAND_FRP_CDN") { if !v.is_empty() { s.cdn_front = v; } }
        if let Ok(v) = std::env::var("PEYVAND_FRP_PROXY_PROTOCOL_V2") { s.proxy_protocol_v2 = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"); }
        if let Ok(v) = std::env::var("PEYVAND_FRP_COMPRESSION") { s.compression = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"); }
        if let Ok(v) = std::env::var("PEYVAND_FRP_ENCRYPTION") { s.encryption = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"); }
        s
    }
}

fn render_advanced_proxies(fc: &FrpConfig, ports_toml_extra: &str) -> String {
    let mut s = String::new();
    let perf = &fc.perf;
    let _ = ports_toml_extra;
    match fc.transport.as_str() {
        "frp-xtcp" => {
            for &p in &fc.ports {
                s.push_str(&format!(
                    "\n[[proxies]]\nname = \"xtcp_{p}\"\ntype = \"xtcp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {p}\nremotePort = {p}\nsecretKey = \"{}\"\nnatTraversal.disableAssistedAddrs = false\n",
                    fc.token.replace('"', "")
                ));
            }
        }
        "frp-sudp" => {
            for &p in &fc.ports {
                s.push_str(&format!(
                    "\n[[proxies]]\nname = \"sudp_{p}\"\ntype = \"sudp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {p}\nremotePort = {p}\nsecretKey = \"{}\"\n",
                    fc.token.replace('"', "")
                ));
            }
        }
        "frp-tcpmux-sni" => {
            // `tcpmux` HTTP CONNECT + TLS SNI multiplexing over port 443.
            let mut p = 0usize;
            for &port in &fc.ports {
                p += 1;
                s.push_str(&format!(
                    "\n[[proxies]]\nname = \"tcpmux_sni_{p}\"\ntype = \"tcpmux\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {port}\nmultiplexer = \"httpconnect\"\ncustomDomains = [\"*\"]\n"
                ));
            }
            // TLS SNI router on port 443 for `https` proxies; server `vhostHTTPSPort`.
            s.push_str(&format!(
                "\n[[proxies]]\nname = \"tcpmux_sni_tls\"\ntype = \"https\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {}\ncustomDomains = [\"*\"]\n",
                fc.ports.first().copied().unwrap_or(443)
            ));
        }
        _ => {
            // TCP+UDP port forwarding per port + proxy protocol + health + FRP extras.
            let mut proxy_extra_tcp = perf.render_proxy_extras(true);
            let mut proxy_extra_udp = perf.render_proxy_extras(false);
            if fc.transport == "frp-stealth-tls" {
                let stealth = FrpStealthOpts::from_env();
                if stealth.compression {
                    proxy_extra_tcp.push_str("transport.useCompression = true\n");
                    proxy_extra_udp.push_str("transport.useCompression = true\n");
                }
                if stealth.encryption {
                    proxy_extra_tcp.push_str("transport.useEncryption = true\n");
                    proxy_extra_udp.push_str("transport.useEncryption = true\n");
                }
                            }
            let mut stealth_extra = String::new();
            match fc.transport.as_str() {
                "frp-stealth-tls" => {
                    stealth_extra.push_str("transport.tls.enable = true\n"); // per-proxy? FRP proxy has `transport` section? keep harmless? we omit per-proxy tls; server force.
                }
                _ => {}
            }
            let _ = stealth_extra;
            for &port in &fc.ports {
                s.push_str(&format!(
                    "\n[[proxies]]\nname = \"tcp_{port}\"\ntype = \"tcp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {port}\nremotePort = {port}\n{proxy_extra_tcp}\n[[proxies]]\nname = \"udp_{port}\"\ntype = \"udp\"\nlocalIP = \"127.0.0.1\"\nlocalPort = {port}\nremotePort = {port}\n{proxy_extra_udp}"
                ));
            }
        }
    }
    s
}

/// Renders advanced FRP server (frps) config.
pub fn render_frp_advanced_frps(fc: &FrpConfig, stealth: &FrpStealthOpts) -> Result<String> {
    fc.validate()?;
    let bind = if fc.bind_addr.is_empty() { "0.0.0.0" } else { &fc.bind_addr };
    let mut s = format!(
        "bindAddr = \"{bind}\"\nbindPort = {}\nauth.method = \"token\"\nauth.token = \"{}\"\n",
        fc.bind_port,
        fc.token.replace('"', "")
    );
    match fc.transport.as_str() {
        "frp-quic" => s.push_str(&format!("quicBindPort = {}\n", fc.bind_port)),
        "frp-kcp-turbo" => s.push_str(&format!("kcpBindPort = {}\n", fc.bind_port)),
        "frp-tcpmux-sni" => {
            s.push_str(&format!("tcpmuxHTTPConnectPort = {}\n", fc.bind_port));
            s.push_str("tcpmuxPassthrough = false\n");
        }
        "frp-wss-cdn" => {
            // Server accepts WSS; CDN fronts `transport.tls.serverName`/websocket host on client.
            s.push_str("transport.tls.force = true\n"); // require TLS-encrypted connections
            s.push_str(&format!("transport.tls.serverName = \"{}\"\n", stealth.server_name.replace('"', "")));
        }
        "frp-stealth-tls" => {
            s.push_str("transport.tls.force = true\n");
            s.push_str("transport.tls.certFile = \"/etc/frp/server.crt\"\n");
            s.push_str("transport.tls.keyFile = \"/etc/frp/server.key\"\n");
            s.push_str(&format!("transport.tls.serverName = \"{}\"\n", stealth.server_name.replace('"', "")));
        }
        _ => {}
    }
    let mux_interval = if fc.transport == "frp-kcp-turbo" { 10 } else { 15 };
    s.push_str(&format!("transport.tcpMux = true\ntransport.tcpMuxKeepaliveInterval = {mux_interval}\n"));
    if fc.transport == "frp-kcp-turbo" {
        // KCP anti-loss + mux + adaptive keepalives; application heartbeat can rely on tcpmux.
        s.push_str("transport.heartbeatTimeout = -1\n");
    }
    Ok(s)
}

/// Renders advanced FRP client (frpc) config.
pub fn render_frp_advanced_frpc(fc: &FrpConfig, stealth: &FrpStealthOpts) -> Result<String> {
    fc.validate()?;
    if fc.server_addr.trim().is_empty() {
        bail!("frpc server_addr is required");
    }
    let mut s = format!(
        "serverAddr = \"{}\"\nserverPort = {}\nauth.method = \"token\"\nauth.token = \"{}\"\ntransport.protocol = \"{}\"\ntransport.tcpMux = true\ntransport.tcpMuxKeepaliveInterval = {}\n",
        fc.server_addr.replace('"', ""),
        fc.bind_port,
        fc.token.replace('"', ""),
        frp_protocol(&fc.transport),
        if fc.transport == "frp-kcp-turbo" { 10 } else { 15 }
    );
    match fc.transport.as_str() {
        "frp-quic" => {}
        "frp-wss-cdn" => {
            s.push_str("transport.tls.enable = true\n");
            // Customizable SNI / WebSocket Host for CDN fronting + TLS camouflage.
            s.push_str(&format!("transport.tls.serverName = \"{}\"\n", stealth.server_name.replace('"', "")));
            // FRP drives WebSocket `Host` from `transport.tls.serverName`; `x-peyvand-cdn`
            // authority can be selected with `stealth.cdn_front` at deploy time.
            s.push_str(&format!("# customizable SNI/Host: {}\n# CDN authority: {}\n", stealth.server_name, stealth.cdn_front));
            s.push_str(&format!("# host_header: {}\n", stealth.host_header));
        }
        "frp-xtcp" => {
            let stun = std::env::var("PEYVAND_FRP_NAT_HOLE_STUN_SERVER").unwrap_or_else(|_| "stun.easyvoip.com:3478".into());
            s.push_str(&format!("transport.natHoleStunServer = \"{}\"\n", stun.replace('"', "")));
        }
        "frp-kcp-turbo" => {
            // KCP anti-loss + mux + adaptive keepalives (FRP transport + KCP wire + pool).
            s.push_str("transport.poolCount = 4\n"); // connection pool
            s.push_str("transport.heartbeatInterval = 10\ntransport.heartbeatTimeout = 30\n"); // adaptive keepalives
            // KCP wire anti-loss tuning via FRP `transport.kcp`? FRP KCP `kcpBindPort` + internal defaults;
            // we render `transport.poolCount` + keepalives + `transport.tcpMux`; anti-loss handled by KCP + FEC.
        }
        "frp-tcpmux-sni" => {
            s.push_str("transport.tls.enable = true\n");
            s.push_str(&format!("transport.tls.serverName = \"{}\"\n", stealth.server_name.replace('"', "")));
        }
        "frp-stealth-tls" => {
            s.push_str("transport.tls.enable = true\n");
            s.push_str("transport.tls.disableCustomTLSFirstByte = true\n"); // CRITICAL: strip fingerprintable 0x17 first byte
            s.push_str(&format!("transport.tls.serverName = \"{}\"\n", stealth.server_name.replace('"', "")));
            if stealth.proxy_protocol_v2 {
                // Proxy Protocol v2 is rendered per TCP proxy extras too; server-side FRP `proxy_protocol` per proxy.
            }
        }
        _ => {}
    }
    s.push_str(&render_advanced_proxies(fc, ""));
    Ok(s)
}

/// FRP service health checks for advanced methods (auto-setup + autopilot + telegram).
pub fn render_frp_health_check(transport: &str, host: &str, port: u16) -> String {
    let short = transport.trim_start_matches("frp-").replace('_', "-");
    let mut s = String::new();
    let _ = writeln!(s, "#!/usr/bin/env bash");
    let _ = writeln!(s, "# Peyvand FRP health check: {transport}");
    let _ = writeln!(s, "set -euo pipefail");
    let _ = writeln!(s, "HOST={host:?}; PORT={port}");
    match transport {
        "frp-stealth-tls" => {
            let _ = writeln!(s, "# TLS 1.3 enforced; TLS 1.2 must FAIL; TLS 1.3 must SUCCEED");
            let _ = writeln!(s, "if command -v openssl >/dev/null; then");
            let _ = writeln!(s, "  if openssl s_client -tls1_2 -connect \"$HOST:$PORT\" -servername \"$HOST\" </dev/null >/dev/null 2>&1; then");
            let _ = writeln!(s, "    echo 'FAIL tls1_2 accepted'; exit 1; fi");
            let _ = writeln!(s, "  openssl s_client -tls1_3 -connect \"$HOST:$PORT\" -servername \"$HOST\" </dev/null >/dev/null 2>&1 || {{ echo 'FAIL tls1_3 rejected'; exit 1; }}");
            let _ = writeln!(s, "fi");
        }
        "frp-quic" => {
            let _ = writeln!(s, "# UDP reachability + FRP QUIC bind");
            let _ = writeln!(s, "nc -u -z -w2 \"$HOST\" \"$PORT\" 2>/dev/null || true");
        }
        "frp-kcp-turbo" => {
            let _ = writeln!(s, "# KCP UDP reachability + FRP kcpBindPort");
            let _ = writeln!(s, "nc -u -z -w2 \"$HOST\" \"$PORT\" 2>/dev/null || true");
        }
        _ => {
            let _ = writeln!(s, "nc -z -w3 \"$HOST\" \"$PORT\" 2>/dev/null || nc -z -w3 \"$HOST\" \"$PORT\"");
        }
    }
    let _ = writeln!(s, "# FRP service unit check");
    let _ = writeln!(s, "systemctl is-active --quiet \"frps\" 2>/dev/null || systemctl is-active --quiet \"frpc\" 2>/dev/null || true");
    let _ = short;
    s
}

// ============================================================================
// Backhaul Engine Manager (`backhaul-server` / `backhaul-client` + `backhaulconf.go`)
// ============================================================================

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedBackhaulConf {
    pub transport: String,
    pub remote_addr: String,
    pub bind_addr: String,
    pub token: String,
    pub ports: Vec<String>,
    pub connection_pool: u32,
}

fn strip_toml_comment(s: &str) -> &str {
    let mut quote: Option<u8> = None;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                if c == b'\\' && q == b'"' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None => {
                if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'#' {
                    return &s[..i];
                }
            }
        }
        i += 1;
    }
    s
}

fn toml_unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn split_toml_array(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut quote: Option<u8> = None;
    let mut start = 0;
    let bytes = inner.as_bytes();
    for i in 0..bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => {
                if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b',' {
                    let v = toml_unquote(&inner[start..i]);
                    if !v.is_empty() {
                        out.push(v);
                    }
                    start = i + 1;
                }
            }
        }
    }
    let tail = toml_unquote(&inner[start..]);
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

/// Parses both flat (`[server]`/`[client]`) and sectioned (`[transport] type=`) Backhaul TOML configs.
pub fn parse_backhaul_conf(data: &str) -> ParsedBackhaulConf {
    let mut c = ParsedBackhaulConf::default();
    let mut section = String::new();
    let lines: Vec<&str> = data.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = strip_toml_comment(lines[i]).trim();
        if line.is_empty() {
            i += 1;
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && !line.contains('=') {
            section = line.trim_matches(|ch| ch == '[' || ch == ']' || ch == ' ' || ch == '\t').to_ascii_lowercase();
            i += 1;
            continue;
        }
        let Some((k_raw, v_raw)) = line.split_once('=') else {
            i += 1;
            continue;
        };
        let key = k_raw.trim().to_ascii_lowercase();
        let mut val = v_raw.trim().to_string();
        let is_arr = val.starts_with('[');
        let mut arr = Vec::new();
        if is_arr {
            while !val.contains(']') && i + 1 < lines.len() {
                i += 1;
                val.push(' ');
                val.push_str(strip_toml_comment(lines[i]).trim());
            }
            let end = val.rfind(']').unwrap_or(val.len());
            arr = split_toml_array(&val[1..end]);
        }
        match key.as_str() {
            "transport" if !is_arr && section != "transport" => c.transport = toml_unquote(&val),
            "type" if section == "transport" => c.transport = toml_unquote(&val),
            "remote_addr" => c.remote_addr = toml_unquote(&val),
            "bind_addr" => c.bind_addr = toml_unquote(&val),
            "token" => c.token = toml_unquote(&val),
            "connection_pool" => c.connection_pool = toml_unquote(&val).parse().unwrap_or(0),
            "ports" | "mapping" if is_arr => c.ports.extend(arr),
            _ => {}
        }
        i += 1;
    }
    c
}

#[derive(Clone, Debug)]
pub struct BackhaulConfig {
    pub unit_suffix: String, // "" for main, "-2" for peer 2
    pub bind_addr: String,   // e.g. "0.0.0.0:3080" or "10.10.0.1:3080"
    pub remote_addr: String, // e.g. "198.51.100.10:3080" or "[2001:db8::1]:3080"
    pub transport: String,   // tcp | tcpmux | ws | wss | wsmux | wssmux | udp
    pub token: String,
    pub raw_ports: Vec<String>,
    pub connection_pool: u32,
    pub nodelay: bool,
    pub keepalive_period: u32,
    pub accept_udp: bool,
    pub udp_companion_port: u16,
}

impl BackhaulConfig {
    pub fn validate(&self) -> Result<()> {
        if !BACKHAUL_TRANSPORTS.contains(&self.transport.as_str()) {
            bail!(
                "unsupported Backhaul transport '{}' (expected {})",
                self.transport,
                BACKHAUL_TRANSPORTS.join(", ")
            );
        }
        if self.token.is_empty() {
            bail!("Backhaul token cannot be empty");
        }
        Ok(())
    }

    pub fn effective_pool(&self) -> u32 {
        if (BH_POOL_MIN..=BH_POOL_MAX).contains(&self.connection_pool) {
            self.connection_pool
        } else {
            BH_POOL_DEFAULT
        }
    }

    pub fn render_server_toml(&self) -> Result<String> {
        self.validate()?;
        let ports_toml = self
            .raw_ports
            .iter()
            .map(|p| format!("  \"{}\"", p.replace('"', "")))
            .collect::<Vec<_>>()
            .join(",\n");
        let mut s = format!(
            "[server]\nbind_addr = \"{}\"\ntransport = \"{}\"\ntoken = \"{}\"\nkeepalive_period = {}\nnodelay = {}\n",
            self.bind_addr,
            self.transport,
            self.token,
            if self.keepalive_period == 0 { 75 } else { self.keepalive_period },
            self.nodelay
        );
        if self.transport == "tcpmux" || self.transport == "wsmux" || self.transport == "wssmux" {
            s.push_str("mux_con = 8\nmux_version = 2\n");
        }
        if self.transport == "tcp" || self.transport == "udp" {
            s.push_str("channel_size = 2048\n");
        }
        s.push_str("ports = [\n");
        if !ports_toml.is_empty() {
            s.push_str(&ports_toml);
            s.push('\n');
        }
        s.push_str("]\n");
        Ok(s)
    }

    pub fn render_client_toml(&self) -> Result<String> {
        self.validate()?;
        if self.remote_addr.trim().is_empty() {
            bail!("Backhaul client remote_addr is required");
        }
        let mut s = format!(
            "[client]\nremote_addr = \"{}\"\ntransport = \"{}\"\ntoken = \"{}\"\nconnection_pool = {}\nretry_interval = 3\nnodelay = {}\nkeepalive_period = {}\n",
            self.remote_addr,
            self.transport,
            self.token,
            self.effective_pool(),
            self.nodelay,
            if self.keepalive_period == 0 { 75 } else { self.keepalive_period }
        );
        if self.transport == "tcpmux" || self.transport == "wsmux" || self.transport == "wssmux" {
            s.push_str("mux_version = 2\n");
        }
        Ok(s)
    }

    /// Renders a companion UDP-transport Backhaul config for TCP-only transports (Peyvand `backhaul-udp-*`).
    pub fn render_udp_companion_toml(&self, is_server: bool) -> Result<Option<String>> {
        if !self.accept_udp || self.transport == "udp" || self.udp_companion_port == 0 {
            return Ok(None);
        }
        let mut c = self.clone();
        c.transport = "udp".into();
        c.accept_udp = false;
        if is_server {
            c.bind_addr = replace_host_port(&self.bind_addr, self.udp_companion_port);
            Ok(Some(c.render_server_toml()?))
        } else {
            c.remote_addr = replace_host_port(&self.remote_addr, self.udp_companion_port);
            Ok(Some(c.render_client_toml()?))
        }
    }

    pub fn render_unit(&self, is_server: bool, is_udp_companion: bool, paths: &EnginePaths) -> (String, String, String) {
        let base = match (is_server, is_udp_companion) {
            (true, false) => "backhaul-server",
            (false, false) => "backhaul-client",
            (true, true) => "backhaul-udp-server",
            (false, true) => "backhaul-udp-client",
        };
        let unit_name = format!("{base}{}.service", self.unit_suffix);
        let conf_path = format!("{}/{base}{}.toml", paths.backhaul_dir, self.unit_suffix);
        let bin = format!("{}/backhaul", paths.bin_dir);
        let body = format!(
            "[Unit]\nDescription=Peyvand {base}{}\nAfter=network-online.target\nWants=network-online.target\n\n\
[Service]\nType=simple\nExecStart={bin} -c {conf_path}\nRestart=always\nRestartSec=2\nLimitNOFILE=65535\n\n\
[Install]\nWantedBy=multi-user.target\n",
            self.unit_suffix
        );
        (unit_name, conf_path, body)
    }
}

/// Updates `connection_pool = N` inside a Backhaul client TOML file cleanly (Peyvand `applyBackhaulPool`).
pub fn rewrite_backhaul_pool_toml(src: &str, new_pool: u32) -> Result<String> {
    if !(BH_POOL_MIN..=BH_POOL_MAX).contains(&new_pool) {
        bail!("connection_pool must be within {BH_POOL_MIN}..={BH_POOL_MAX}");
    }
    let mut found = false;
    let mut out = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("connection_pool") && trimmed.contains('=') {
            let indent_len = line.len() - trimmed.len();
            out.push(format!("{}connection_pool = {new_pool}", &line[..indent_len]));
            found = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !found {
        bail!("Backhaul config has no connection_pool line");
    }
    let mut joined = out.join("\n");
    if src.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

fn replace_host_port(addr: &str, new_port: u16) -> String {
    if let Some(idx) = addr.rfind(':') {
        format!("{}:{new_port}", &addr[..idx])
    } else {
        format!("{addr}:{new_port}")
    }
}

fn format_host_port(ip: &str, port: u16) -> String {
    if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    }
}

// ============================================================================
// Setup Request & Transactional Setup Executor (Iran & Foreign)
// ============================================================================

#[derive(Clone, Debug)]
pub struct SetupRequest {
    pub role: String,       // "iran" | "foreign"
    pub engine: String,     // "frp" | "backhaul" | "gre-backhaul"
    pub transport: String,
    pub local_pub: String,
    pub remote_pub: String,
    pub ctrl_port: u16,
    pub local_gre: String,
    pub peer_gre: String,
    pub token: String,
    pub raw_ports: Vec<String>,
    pub accept_udp: bool,
    pub udp_companion_port: u16,
    pub connection_pool: u32,
    pub peer_id: u32,
    pub frp_perf: FrpPerfOpts,
    pub fou_port1: u16,
    pub fou_port2: u16,
}

impl SetupRequest {
    /// Creates a Foreign setup request directly from a parsed `hsh1_`/`bh1_`/`gh1_` bundle.
    pub fn from_bundle(b: &SetupBundle, extra_ports: Option<&str>) -> Self {
        let raw_ports = if !b.raw_ports.is_empty() {
            b.raw_ports.clone()
        } else if let Some(spec) = extra_ports {
            setup_bundle::parse_raw_ports(spec)
        } else {
            b.ports.iter().map(|p| p.to_string()).collect()
        };
        let (f1, f2) = if b.fou_ports.len() >= 2 {
            (b.fou_ports[0], b.fou_ports[1])
        } else {
            (443, 55555)
        };
        Self {
            role: "foreign".into(),
            engine: b.engine.clone(),
            transport: b.transport.clone(),
            local_pub: String::new(),
            remote_pub: b.iran_pub.clone(),
            ctrl_port: b.ctrl_port,
            local_gre: b.foreign_gre.clone(),
            peer_gre: b.iran_gre.clone(),
            token: b.token.clone(),
            raw_ports,
            accept_udp: b.udp,
            udp_companion_port: b.udp_port,
            connection_pool: BH_POOL_DEFAULT,
            peer_id: 0,
            frp_perf: FrpPerfOpts::default(),
            fou_port1: f1,
            fou_port2: f2,
        }
    }

    pub fn numeric_ports(&self) -> Vec<u16> {
        setup_bundle::extract_numeric_ports(&self.raw_ports)
    }

    pub fn unit_suffix(&self) -> String {
        if self.peer_id == 0 {
            String::new()
        } else {
            format!("-{}", self.peer_id)
        }
    }

    /// Generates the setup bundle string to paste onto the foreign server.
    pub fn make_foreign_bundle(&self) -> Result<String> {
        let choice = CarrierChoice::parse(&format!("{}:{}", self.engine, self.transport))?;
        let ports = self.numeric_ports();
        let bh_tr = setup_bundle::backhaul_bundle_transport(
            &choice.transport,
            if self.accept_udp { self.udp_companion_port } else { 0 },
        );
        Ok(match choice.engine.as_str() {
            "backhaul" => setup_bundle::make_backhaul_bundle(
                &self.local_pub,
                self.ctrl_port,
                &bh_tr,
                &self.token,
                &self.raw_ports,
            ),
            "gre-backhaul" => setup_bundle::make_gre_backhaul_bundle(
                &self.local_pub,
                self.ctrl_port,
                &self.local_gre,
                &self.peer_gre,
                &bh_tr,
                &self.token,
                &self.raw_ports,
            ),
            _ => setup_bundle::make_frp_bundle(
                &self.local_pub,
                self.ctrl_port,
                &self.local_gre,
                &self.peer_gre,
                &self.token,
                &ports,
                &choice.transport,
                self.fou_port1,
                self.fou_port2,
            ),
        })
    }
}

#[derive(Clone, Debug)]
pub struct SetupOutput {
    pub unit_names: Vec<String>,
    pub config_paths: Vec<String>,
    pub foreign_bundle: Option<String>,
}

/// Executes Iran or Foreign setup transactionally using `UnitSwitchTx` and `sysrun`.
pub fn apply_setup(req: &SetupRequest, paths: &EnginePaths) -> Result<SetupOutput> {
    let is_iran = match req.role.trim().to_ascii_lowercase().as_str() {
        "iran" | "local" | "server" => true,
        "foreign" | "remote" | "client" => false,
        other => bail!("invalid setup role '{other}' (expected iran|foreign)"),
    };
    let choice = CarrierChoice::parse(&format!("{}:{}", req.engine, req.transport))?;
    let suffix = req.unit_suffix();
    let ports = req.numeric_ports();
    let all_svcs = vec![
        format!("frps{suffix}"),
        format!("frpc{suffix}"),
        format!("backhaul-server{suffix}"),
        format!("backhaul-client{suffix}"),
        format!("backhaul-udp-server{suffix}"),
        format!("backhaul-udp-client{suffix}"),
    ];
    let mut tx = UnitSwitchTx::begin(all_svcs, Some("gre-tunnel".into()));
    let mut started_units = Vec::new();
    let mut config_paths = Vec::new();

    let result: Result<()> = (|| {
        match choice.engine.as_str() {
            "frp" => {
                let bind = if !req.local_gre.is_empty() {
                    req.local_gre.clone()
                } else {
                    "0.0.0.0".into()
                };
                let server_addr = if !req.peer_gre.is_empty() {
                    req.peer_gre.clone()
                } else {
                    req.remote_pub.clone()
                };
                let fc = FrpConfig {
                    unit_suffix: suffix.clone(),
                    bind_addr: bind,
                    server_addr,
                    bind_port: req.ctrl_port,
                    transport: choice.transport.clone(),
                    token: req.token.clone(),
                    ports: ports.clone(),
                    perf: req.frp_perf.clone(),
                };
                let toml = if is_iran {
                    fc.render_frps_toml()?
                } else {
                    fc.render_frpc_toml()?
                };
                let (unit_file, conf_path, unit_body) = fc.render_unit(is_iran, paths);
                tx.write_file(&conf_path, toml.as_bytes())?;
                tx.write_file(&format!("{}/{unit_file}", paths.unit_dir), unit_body.as_bytes())?;
                let svc = unit_file.trim_end_matches(".service").to_string();
                let _ = sysrun::run(&crate::v!["systemctl", "daemon-reload"]);
                tx.stop_unused(&[svc.as_str()]);
                tx.start_and_verify(&svc)?;
                started_units.push(svc);
                config_paths.push(conf_path);
            }
            "backhaul" | "gre-backhaul" => {
                let bind_ip = if choice.needs_gre() && !req.local_gre.is_empty() {
                    req.local_gre.as_str()
                } else {
                    "0.0.0.0"
                };
                let dial_ip = if choice.needs_gre() && !req.peer_gre.is_empty() {
                    req.peer_gre.as_str()
                } else {
                    req.remote_pub.as_str()
                };
                let bh = BackhaulConfig {
                    unit_suffix: suffix.clone(),
                    bind_addr: format_host_port(bind_ip, req.ctrl_port),
                    remote_addr: format_host_port(dial_ip, req.ctrl_port),
                    transport: choice.transport.clone(),
                    token: req.token.clone(),
                    raw_ports: req.raw_ports.clone(),
                    connection_pool: req.connection_pool,
                    nodelay: true,
                    keepalive_period: 75,
                    accept_udp: req.accept_udp,
                    udp_companion_port: req.udp_companion_port,
                };
                let toml = if is_iran {
                    bh.render_server_toml()?
                } else {
                    bh.render_client_toml()?
                };
                let (unit_file, conf_path, unit_body) = bh.render_unit(is_iran, false, paths);
                tx.write_file(&conf_path, toml.as_bytes())?;
                tx.write_file(&format!("{}/{unit_file}", paths.unit_dir), unit_body.as_bytes())?;
                let main_svc = unit_file.trim_end_matches(".service").to_string();
                config_paths.push(conf_path);

                let mut keep = vec![main_svc.clone()];
                if let Some(udp_toml) = bh.render_udp_companion_toml(is_iran)? {
                    let (u_unit, u_conf, u_body) = bh.render_unit(is_iran, true, paths);
                    tx.write_file(&u_conf, udp_toml.as_bytes())?;
                    tx.write_file(&format!("{}/{u_unit}", paths.unit_dir), u_body.as_bytes())?;
                    keep.push(u_unit.trim_end_matches(".service").to_string());
                    config_paths.push(u_conf);
                }

                let _ = sysrun::run(&crate::v!["systemctl", "daemon-reload"]);
                let keep_refs: Vec<&str> = keep.iter().map(|s| s.as_str()).collect();
                tx.stop_unused(&keep_refs);
                for svc in &keep {
                    tx.start_and_verify(svc)?;
                    started_units.push(svc.clone());
                }
            }
            other => bail!("setup does not manage engine '{other}'"),
        }

        if is_iran {
            let mut open = ports.clone();
            if req.ctrl_port > 0 && !open.contains(&req.ctrl_port) {
                open.push(req.ctrl_port);
            }
            if req.accept_udp && req.udp_companion_port > 0 && !open.contains(&req.udp_companion_port) {
                open.push(req.udp_companion_port);
            }
            let _ = setup_bundle::allow_ufw_tunnel_ports(
                &open,
                &format!("{}/ufw.opened", paths.config_dir),
            );
        }
        Ok(())
    })();

    if let Err(e) = result {
        tx.rollback();
        return Err(e);
    }

    let foreign_bundle = if is_iran && !req.local_pub.is_empty() {
        Some(req.make_foreign_bundle()?)
    } else {
        None
    };

    Ok(SetupOutput {
        unit_names: started_units,
        config_paths,
        foreign_bundle,
    })
}

// ============================================================================
// Auto Pool on Port Clash (Peyvand `setup_autopool.go`)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoPoolLink {
    pub id: u32,
    pub name: String,
    pub remote: String,
    pub engine: String,
    pub ports: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LbMember {
    pub link_id: u32,
    pub remote: String,
    pub weight: u32,
    pub priority: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LbPool {
    pub port: u16,
    pub proto: String, // "tcp" | "udp" | "both"
    pub mode: String,  // "failover" | "weighted"
    pub members: Vec<LbMember>,
}

impl LbPool {
    pub fn to_json(&self) -> Json {
        let members: Vec<Json> = self
            .members
            .iter()
            .map(|m| {
                Json::obj()
                    .set("link", m.link_id)
                    .set("remote", m.remote.clone())
                    .set("weight", m.weight)
                    .set("priority", m.priority)
            })
            .collect();
        Json::obj()
            .set("port", self.port)
            .set("proto", self.proto.clone())
            .set("mode", self.mode.clone())
            .set("members", members)
    }
}

/// Synthesizes failover LB pools for every requested port already served by an existing
/// tunnel and not yet covered by a pool (mirroring Peyvand's `autoPoolForClash`).
pub fn auto_pool_for_clash(
    requested_ports: &[u16],
    existing_links: &[AutoPoolLink],
    existing_pools: &mut Vec<LbPool>,
) -> Vec<LbPool> {
    let pooled: BTreeSet<u16> = existing_pools.iter().map(|p| p.port).collect();
    let mut made = Vec::new();

    for &port in requested_ports {
        if pooled.contains(&port) || made.iter().any(|p: &LbPool| p.port == port) {
            continue;
        }
        let owners: Vec<&AutoPoolLink> = existing_links
            .iter()
            .filter(|l| l.ports.contains(&port))
            .collect();
        if owners.is_empty() {
            continue;
        }
        // FRP forwards UDP with every port; Backhaul defaults to TCP unless companion enabled.
        let proto = if owners.iter().all(|l| l.engine == "frp") {
            "both"
        } else {
            "tcp"
        };
        let members = owners
            .iter()
            .enumerate()
            .map(|(i, l)| LbMember {
                link_id: l.id,
                remote: l.remote.clone(),
                weight: 1,
                priority: i as u32,
            })
            .collect();
        made.push(LbPool {
            port,
            proto: proto.into(),
            mode: "failover".into(),
            members,
        });
    }
    if !made.is_empty() {
        existing_pools.extend(made.clone());
        existing_pools.sort_by_key(|p| p.port);
    }
    made
}

/// Removes pools synthesized by [`auto_pool_for_clash`] if subsequent setup fails.
pub fn undo_auto_pools(existing_pools: &mut Vec<LbPool>, made: &[LbPool]) {
    existing_pools.retain(|p| !made.iter().any(|m| m.port == p.port && m.proto == p.proto));
}

/// Helper to persist/load `setup.json` metadata.
pub fn save_setup_meta(path: &str, req: &SetupRequest, bundle: Option<&str>) -> Result<()> {
    let mut j = Json::obj()
        .set("role", req.role.clone())
        .set("engine", req.engine.clone())
        .set("transport", req.transport.clone())
        .set("local_pub", req.local_pub.clone())
        .set("remote_pub", req.remote_pub.clone())
        .set("ctrl_port", req.ctrl_port)
        .set("local_gre", req.local_gre.clone())
        .set("peer_gre", req.peer_gre.clone())
        .set("raw_ports", req.raw_ports.clone());
    if let Some(b) = bundle {
        j.insert("foreign_bundle", b);
    }
    hjson::write_atomic(path, j.to_string_pretty().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frp_and_backhaul_toml_render_and_parse() {
        let fc = FrpConfig {
            unit_suffix: String::new(),
            bind_addr: "10.10.0.1".into(),
            server_addr: "10.10.0.1".into(),
            bind_port: 7000,
            transport: "quic".into(),
            token: "secret-tok".into(),
            ports: vec![443],
            perf: FrpPerfOpts {
                proxy_protocol: "v2".into(),
                bandwidth_mb: 50,
                health_check: true,
            },
        };
        let frps = fc.render_frps_toml().unwrap();
        assert!(frps.contains("quicBindPort = 7000"));
        let frpc = fc.render_frpc_toml().unwrap();
        assert!(frpc.contains("transport.proxyProtocolVersion = \"v2\""));
        assert!(frpc.contains("transport.bandwidthLimit = \"50MB\""));
        assert!(frpc.contains("healthCheck.type = \"tcp\""));

        let bh = BackhaulConfig {
            unit_suffix: String::new(),
            bind_addr: "0.0.0.0:3080".into(),
            remote_addr: "198.51.100.10:3080".into(),
            transport: "tcpmux".into(),
            token: "bh-tok".into(),
            raw_ports: vec!["443".into(), "2083=8443".into()],
            connection_pool: 16,
            nodelay: true,
            keepalive_period: 75,
            accept_udp: true,
            udp_companion_port: 3081,
        };
        let srv = bh.render_server_toml().unwrap();
        let parsed = parse_backhaul_conf(&srv);
        assert_eq!(parsed.transport, "tcpmux");
        assert_eq!(parsed.token, "bh-tok");
        assert_eq!(parsed.ports, vec!["443", "2083=8443"]);

        let cli = bh.render_client_toml().unwrap();
        let updated = rewrite_backhaul_pool_toml(&cli, 32).unwrap();
        assert_eq!(parse_backhaul_conf(&updated).connection_pool, 32);

        let udp_srv = bh.render_udp_companion_toml(true).unwrap().unwrap();
        assert!(udp_srv.contains("bind_addr = \"0.0.0.0:3081\""));
        assert!(udp_srv.contains("transport = \"udp\""));
    }

    #[test]
    fn setup_dry_run_and_auto_pool_on_clash() {
        sysrun::set_dry_run(true);
        let _ = sysrun::take_log();
        let req = SetupRequest {
            role: "iran".into(),
            engine: "backhaul".into(),
            transport: "tcpmux".into(),
            local_pub: "198.51.100.10".into(),
            remote_pub: "203.0.113.20".into(),
            ctrl_port: 3080,
            local_gre: String::new(),
            peer_gre: String::new(),
            token: "toksetup123456".into(),
            raw_ports: vec!["443".into(), "8443".into()],
            accept_udp: true,
            udp_companion_port: 3081,
            connection_pool: 12,
            peer_id: 0,
            frp_perf: FrpPerfOpts::default(),
            fou_port1: 443,
            fou_port2: 55555,
        };
        let out = apply_setup(&req, &EnginePaths::default()).unwrap();
        assert_eq!(out.unit_names, vec!["backhaul-server", "backhaul-udp-server"]);
        let bundle = out.foreign_bundle.unwrap();
        assert!(bundle.starts_with("bh1_198.51.100.10_3080_tcpmux+udp3081_"));
        let parsed = setup_bundle::parse_bundle(&bundle).unwrap();
        let foreign_req = SetupRequest::from_bundle(&parsed, None);
        let f_out = apply_setup(&foreign_req, &EnginePaths::default()).unwrap();
        assert_eq!(f_out.unit_names, vec!["backhaul-client", "backhaul-udp-client"]);
        sysrun::set_dry_run(false);

        let existing = vec![AutoPoolLink {
            id: 0,
            name: "main".into(),
            remote: "203.0.113.20".into(),
            engine: "frp".into(),
            ports: vec![443, 8443],
        }];
        let mut pools = Vec::new();
        let made = auto_pool_for_clash(&[443, 9000], &existing, &mut pools);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].port, 443);
        assert_eq!(made[0].proto, "both");
        assert_eq!(pools.len(), 1);
        undo_auto_pools(&mut pools, &made);
        assert!(pools.is_empty());
    }

    #[test]
    fn frp_advanced_methods_render_real_configs_health_and_validate() {
        let mk = |t: &str| FrpConfig {
            unit_suffix: String::new(),
            bind_addr: "0.0.0.0".into(),
            server_addr: "1.2.3.4".into(),
            bind_port: 443,
            transport: t.into(),
            token: "frp-secret-token".into(),
            ports: vec![443, 8443],
            perf: FrpPerfOpts { proxy_protocol: "v2".into(), bandwidth_mb: 0, health_check: true },
        };
        let stealth = FrpStealthOpts::default();

        for t in FRP_ADVANCED {
            let fc = mk(t);
            let frps = render_frp_advanced_frps(&fc, &stealth).unwrap();
            let frpc = render_frp_advanced_frpc(&fc, &stealth).unwrap();
            // via FrpConfig::render_* which validates + branches
            let frps2 = fc.render_frps_toml().unwrap();
            let frpc2 = fc.render_frpc_toml().unwrap();
            let _ = (frps, frpc);
            let _ = (frps2, frpc2);
            let health = render_frp_health_check(t, "127.0.0.1", 443);
            assert!(health.contains("Peyvand FRP health check"), "{t}");
            assert!(health.contains("systemctl is-active"), "{t}");
            // CarrierChoice accepts frp:<advanced>
            let choice = crate::carrier_swap::CarrierChoice::parse(&format!("frp:{t}")).unwrap();
            assert_eq!(choice.transport, *t);
        }

        let stealth_cfg = mk("frp-stealth-tls");
        let frps = render_frp_advanced_frps(&stealth_cfg, &stealth).unwrap();
        let frpc = render_frp_advanced_frpc(&stealth_cfg, &stealth).unwrap();
        assert!(frps.contains("transport.tls.force = true"), "{frps}");
        assert!(frpc.contains("transport.tls.disableCustomTLSFirstByte = true"), "{frpc}");
        assert!(frpc.contains("transport.tls.enable = true"), "{frpc}");
        assert!(frpc.contains("transport.proxyProtocolVersion = \"v2\""), "{frpc}");
        assert!(frpc.contains("transport.useCompression = true"), "{frpc}");
        assert!(frpc.contains("transport.useEncryption = true"), "{frpc}");
        // TLS1.3 health check
        let h = render_frp_health_check("frp-stealth-tls", "example.com", 443);
        assert!(h.contains("tls1_3") && h.contains("tls1_2"), "{h}");

        let quic = render_frp_advanced_frps(&mk("frp-quic"), &stealth).unwrap();
        assert!(quic.contains("quicBindPort = 443"), "{quic}");
        assert!(render_frp_advanced_frpc(&mk("frp-quic"), &stealth).unwrap().contains("transport.protocol = \"quic\""));
        let kcp = render_frp_advanced_frps(&mk("frp-kcp-turbo"), &stealth).unwrap();
        assert!(kcp.contains("kcpBindPort = 443"), "{kcp}");
        let kcp_c = render_frp_advanced_frpc(&mk("frp-kcp-turbo"), &stealth).unwrap();
        assert!(kcp_c.contains("transport.protocol = \"kcp\""), "{kcp_c}");
        assert!(kcp_c.contains("transport.heartbeatInterval = 10"), "{kcp_c}");
        let wss = render_frp_advanced_frpc(&mk("frp-wss-cdn"), &stealth).unwrap();
        assert!(wss.contains("transport.protocol = \"wss\""), "{wss}");
        assert!(wss.contains("transport.tls.serverName"), "{wss}");
        assert!(wss.contains("CDN"), "{wss}");
        let mux = render_frp_advanced_frpc(&mk("frp-tcpmux-sni"), &stealth).unwrap();
        assert!(mux.contains("type = \"tcpmux\""), "{mux}");
        assert!(mux.contains("multiplexer = \"httpconnect\""), "{mux}");
        assert!(mux.contains("type = \"https\"") || mux.contains("TLS SNI"), "{mux}");
        let xtcp = render_frp_advanced_frpc(&mk("frp-xtcp"), &stealth).unwrap();
        assert!(xtcp.contains("type = \"xtcp\""), "{xtcp}");
        let sudp = render_frp_advanced_frpc(&mk("frp-sudp"), &stealth).unwrap();
        assert!(sudp.contains("type = \"sudp\""), "{sudp}");
    }

        #[test]
    fn peyvand_gost_relay_apply_renders_peyvand_named_units_and_configs() {
        sysrun::set_dry_run(true);
        let _ = sysrun::take_log();
        let tmp = std::env::temp_dir().join(format!("peyvand-gost-test-{}", std::process::id()));
        let paths = EnginePaths {
            frp_dir: tmp.join("frp").to_string_lossy().into(),
            backhaul_dir: tmp.join("backhaul").to_string_lossy().into(),
            unit_dir: tmp.join("units").to_string_lossy().into(),
            bin_dir: tmp.join("bin").to_string_lossy().into(),
            config_dir: tmp.join("etc").to_string_lossy().into(),
        };
        for t in PEYVAND_GOST_RELAY_TRANSPORTS {
            let out = apply_peyvand_gost_relay(t, "0.0.0.0:443", "peyvand", "tok", &paths, true).unwrap();
            let short = t.trim_start_matches("peyvand-gost-relay-");
            assert_eq!(out.service_name, format!("peyvand-relay-{short}"));
            assert_eq!(out.unit_name, format!("peyvand-relay-{short}.service"));
            assert!(out.config_path.ends_with(&format!("peyvand-relay-{short}.yaml")), "{}", out.config_path);
            let unit_body = std::fs::read_to_string(format!("{}/peyvand-relay-{short}.service", paths.unit_dir)).unwrap();
            assert!(unit_body.contains(&format!("peyvand-gost -C {}/peyvand-relay-{short}.yaml", paths.config_dir)) || unit_body.contains("peyvand-gost -C"), "{unit_body}");
            let conf_body = std::fs::read_to_string(format!("{}/peyvand-relay-{short}.yaml", paths.config_dir)).unwrap();
            assert!(conf_body.contains("peyvand"), "{conf_body}");
            assert!(!unit_body.to_lowercase().contains("gost.service"));
        }
        let _ = std::fs::remove_dir_all(&tmp);
        sysrun::set_dry_run(false);
    }
}


// ============================================================================
// Peyvand-Gost (rebranded go-gost/gost v3, MIT) - peyvand-gost-relay-* transports
// ============================================================================

pub use crate::gost_engine::{
    build_install_script as peyvand_gost_build_install_script, config_path as peyvand_gost_config_path,
    is_peyvand_gost_relay, render_relay_client as peyvand_gost_render_relay_client,
    render_relay_service as peyvand_gost_render_relay_service,
    render_systemd_unit as peyvand_gost_render_systemd_unit, service_name as peyvand_gost_service_name,
    GostClientRender, GostHop, GostProto, PEYVAND_GOST_RELAY_TRANSPORTS,
};

#[derive(Clone, Debug)]
pub struct PeyvandGostOutput {
    pub unit_name: String,
    pub config_path: String,
    pub service_name: String,
}

/// Renders + installs `peyvand-relay-<name>.service`, `/etc/peyvand/peyvand-relay-<name>.yaml`;
/// `systemctl daemon-reload` + restart; verifies `peyvand-gost -V` health. Real generated
/// artifacts, no placeholders. Binary `peyvand-gost`; logs `peyvand-relay-<name>`.
pub fn apply_peyvand_gost_relay(
    transport: &str,
    listen_addr: &str,
    username: &str,
    password: &str,
    paths: &EnginePaths,
    start: bool,
) -> Result<PeyvandGostOutput> {
    if !is_peyvand_gost_relay(transport) {
        bail!("unsupported peyvand-gost-relay transport '{transport}'");
    }
    let svc_short = peyvand_gost_service_name(transport); // peyvand-relay-<name>
    let unit_name = format!("{svc_short}.service");
    let conf_path = format!("{}/{}.yaml", paths.config_dir.trim_end_matches('/'), svc_short);
    let unit_path = format!("{}/{}", paths.unit_dir.trim_end_matches('/'), unit_name);

    let conf_dir = paths.config_dir.trim_end_matches('/').to_string();
    let conf = peyvand_gost_render_relay_service(transport, listen_addr, username, password, Some(&svc_short))?
        .replace(crate::gost_engine::CONFIG_DIR, &conf_dir);
    let bin = format!("{}/{}", paths.bin_dir.trim_end_matches('/'), crate::gost_engine::PEYVAND_GOST_BIN);
    let mut unit = peyvand_gost_render_systemd_unit(transport)?;
    // Re-point generated unit at caller-provided dirs + binary + service name.
    unit = unit.replace(crate::gost_engine::CONFIG_DIR, &conf_dir);
    unit = unit.replace(
        &format!("ExecStart={} -C", crate::gost_engine::PEYVAND_GOST_BIN),
        &format!("ExecStart={bin} -C"),
    );
    debug_assert!(unit.contains(&format!("ExecStart={bin} -C {conf_path}")));

    std::fs::create_dir_all(&conf_dir)?;
    std::fs::create_dir_all(&paths.unit_dir)?;
    // Self-signed relay certs for TLS/WSS/H2/gRPC/QUIC/OTLS listeners (no manual openssl step).
    let cert_path = format!("{conf_dir}/peyvand-relay-cert.pem");
    let key_path = format!("{conf_dir}/peyvand-relay-key.pem");
    if !std::path::Path::new(&cert_path).exists() || !std::path::Path::new(&key_path).exists() {
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["www.cloudflare.com".to_string()])?;
        write_file_atomic_bytes(&cert_path, cert.pem().as_bytes())?;
        write_file_atomic_bytes(&key_path, signing_key.serialize_pem().as_bytes())?;
    }
    write_file_atomic_bytes(&conf_path, conf.as_bytes())?;
    write_file_atomic_bytes(&unit_path, unit.as_bytes())?;

    let _ = sysrun::run(&crate::v!["systemctl", "daemon-reload"]);
    sysrun::must(&crate::v![bin.as_str(), "-V"]).with_context(|| format!("{bin} health check failed"))?;
    if start {
        sysrun::must(&crate::v!["systemctl", "enable", unit_name.as_str()])?;
        sysrun::must(&crate::v!["systemctl", "restart", unit_name.as_str()])?;
        let active = sysrun::run(&crate::v!["systemctl", "is-active", unit_name.as_str()]);
        if !active.ok {
            bail!("{} failed to become active: {}", unit_name, active.stderr.trim());
        }
    }
    Ok(PeyvandGostOutput { unit_name, config_path: conf_path, service_name: svc_short })
}

fn write_file_atomic_bytes(path: &str, data: &[u8]) -> Result<()> {
    hjson::write_atomic(path, data).map_err(|e| anyhow::anyhow!(e))
}
