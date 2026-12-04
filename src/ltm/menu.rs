//! Interactive tunnel manager menu (integrated into `khaymali tunnels`).

use super::config::ensure_state_dir;
use super::drivers::{primary_ip, TunnelDriver};
use super::kmlight::{self, KmLightConfig};
use super::persistence::{self, SavedTunnel};
use super::registry::{by_id, PROTOCOLS};
use super::cleanup::auto_cleanup;
use anyhow::Result;
use std::io::{self, Write};

fn read_line(prompt: &str) -> String {
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut s = String::new();
    let _ = io::stdin().read_line(&mut s);
    s.trim().to_string()
}

fn need_root() -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    if uid != 0 {
        anyhow::bail!("Root privileges required. Run with sudo.");
    }
    Ok(())
}

fn banner() {
    println!("\n==================================================");
    println!(" Khaymali Tunnels v0.37 (Omega Wave Release)");
    println!(" SIMORGH + MORPH + RADIO-WAVE + BARAN + PairTest");
    println!("==================================================");
    println!(" 1) List kernel/light protocols");
    println!(" 2) Create kernel tunnel");
    println!(" 3) Khaymali Light setup");
    println!(" 4) Light status / restart");
    println!(" 5) Restore persisted tunnels");
    println!(" 6) Install boot restore service");
    println!(" 7) Optimize network (sysctl + BBR/fq)");
    println!(" 8) QoS on tunnel iface (tc)");
    println!(" 9) Benchmark peer (iperf3 / TCP)");
    println!("10) Registered carriers & capabilities (BARAN/KAVIR/SARAB/SBS-X)");
    println!("11) Network Forensics & Censorship status");
    println!("12) Generate Ed25519 Bootstrap keypair (kb2)");
    println!("13) Autopilot history, win-rates, TTR & outage hours");
    println!("14) Tactical Intelligence & Micro-Survival advice");
    println!("15) Local FEC Stress Matrix (BARAN / FNT / KAVIR under 30% loss)");
    println!("16) Flight Recorder incidents & top ranked carriers");
    println!(" c) Clean temporary interfaces");
    println!(" 0) Exit");
    println!("--------------------------------------------------");
}

pub fn run_menu() -> Result<()> {
    need_root()?;
    ensure_state_dir().ok();
    loop {
        banner();
        match read_line("Select: ").as_str() {
            "1" => list_protocols(),
            "2" => create_tunnel()?,
            "3" => light_setup()?,
            "4" => light_manage(),
            "5" => persistence::restore_all()?,
            "6" => persistence::install_restore_service()?,
            "7" => optimize_sysctl(),
            "8" => run_qos_interactive()?,
            "9" => run_bench_interactive()?,
            "10" => show_registered_transports(),
            "11" => show_censor_status(),
            "12" => generate_bootstrap_ed25519(),
            "13" => show_autopilot_status(),
            "14" => show_tactical_advice(),
            "15" => run_local_fec_matrix(),
            "16" => show_flight_recorder(),
            "c" | "C" => auto_cleanup(true),
            "0" | "q" | "Q" => {
                println!("Bye.");
                break;
            }
            _ => println!("Unknown option."),
        }
    }
    Ok(())
}

fn list_protocols() {
    println!("\nSupported protocols:");
    for (i, p) in PROTOCOLS.iter().enumerate() {
        let port = p.port.map(|x| x.to_string()).unwrap_or_else(|| "-".into());
        println!("  {:>2}. {:<16} layer={} port={}", i + 1, p.name, p.layer, port);
    }
}

fn create_tunnel() -> Result<()> {
    list_protocols();
    let id = read_line("Protocol id (gre, vxlan, wireguard, ...): ");
    let proto = match by_id(&id) {
        Some(p) => p,
        None => {
            println!("Unknown protocol.");
            return Ok(());
        }
    };
    if proto.id == "kmlight" {
        return light_setup();
    }
    let remote = read_line("Remote IP: ");
    let local = {
        let s = read_line(&format!("Local bind IP [{}]: ", primary_ip().unwrap_or_default()));
        if s.is_empty() {
            primary_ip().unwrap_or_else(|| "0.0.0.0".into())
        } else {
            s
        }
    };
    let my_ip = {
        let s = read_line("Inner local IP [10.99.1.1]: ");
        if s.is_empty() { "10.99.1.1".into() } else { s }
    };
    let peer_ip = {
        let s = read_line("Inner peer IP [10.99.1.2]: ");
        if s.is_empty() { "10.99.1.2".into() } else { s }
    };
    let mtu: u32 = read_line("MTU [1400]: ").parse().unwrap_or(1400);
    let dev = format!("{}_0", proto.id);
    println!("[*] Creating {} on {} ...", proto.name, dev);
    TunnelDriver::setup(proto.id, &dev, &local, &remote, &my_ip, &peer_ip, mtu, proto.port)?;
    persistence::add_tunnel(SavedTunnel {
        proto: proto.id.into(),
        dev: dev.clone(),
        local,
        remote: remote.clone(),
        my_ip,
        peer_ip,
        mtu,
        port: proto.port,
    })?;
    println!("[+] Tunnel {dev} is up. Mirror settings on the remote (swap inner IPs).");
    Ok(())
}

fn light_setup() -> Result<()> {
    let role = read_line("Role [server/client]: ");
    let role = if role == "client" { "client" } else { "server" };
    let secret = {
        let s = read_line("Shared key (blank = auto): ");
        if s.is_empty() { kmlight::gen_secret() } else { s }
    };
    let tun_name = {
        let s = read_line("Interface [kmlight0]: ");
        if s.is_empty() { "kmlight0".into() } else { s }
    };
    let tun_ip = {
        let s = read_line("Inner IP [10.200.0.1]: ");
        if s.is_empty() { "10.200.0.1".into() } else { s }
    };
    let peer_ip = {
        let s = read_line("Peer inner IP [10.200.0.2]: ");
        if s.is_empty() { "10.200.0.2".into() } else { s }
    };
    let mtu: u32 = read_line("MTU [1400]: ").parse().unwrap_or(1400);
    let mut cfg = KmLightConfig {
        role: role.into(),
        listen: String::new(),
        remote: String::new(),
        local: String::new(),
        secret: secret.clone(),
        tun_name,
        tun_ip,
        peer_ip,
        prefix: 30,
        mtu,
        keepalive: 3,
    };
    if role == "server" {
        let port = {
            let s = read_line("Listen port [2096]: ");
            if s.is_empty() { "2096".into() } else { s }
        };
        let bind = {
            let s = read_line("Listen address [0.0.0.0]: ");
            if s.is_empty() { "0.0.0.0".into() } else { s }
        };
        cfg.listen = format!("{bind}:{port}");
    } else {
        cfg.remote = read_line("Remote host:port: ");
        cfg.local = read_line("Local bind IP (optional): ");
    }
    kmlight::save_config(&cfg)?;
    kmlight::install_service()?;
    println!("[+] Khaymali Light configured. Secret: {secret}");
    Ok(())
}

fn light_manage() {
    println!("a) status  b) restart  c) stop");
    match read_line("Light> ").as_str() {
        "a" => kmlight::service_status(),
        "b" => kmlight::service_restart(),
        "c" => kmlight::service_stop(),
        _ => {}
    }
}

fn optimize_sysctl() {
    match super::qos::apply_host_perf() {
        Ok(_) => {}
        Err(e) => eprintln!("[!] perf apply: {e}"),
    }
}

fn run_qos_interactive() -> Result<()> {
    use super::qos::{self, QosProfile};
    let dev = read_line("Tunnel interface [kmlight0]: ");
    let dev = if dev.is_empty() { "kmlight0".into() } else { dev };
    println!("Profiles:");
    println!("  1) host only (BBR + fq sysctl)");
    println!("  2) low-latency (fq_codel on iface)");
    println!("  3) cake (best default)");
    println!("  4) cake + bandwidth limit");
    println!("  5) HTB rate limit + fq_codel");
    println!("  s) status");
    println!("  c) clear qdisc");
    match read_line("QoS> ").as_str() {
        "1" => qos::apply_profile(&dev, QosProfile::Host, None)?,
        "2" => qos::apply_profile(&dev, QosProfile::LowLatency, None)?,
        "3" => qos::apply_profile(&dev, QosProfile::Cake, None)?,
        "4" => {
            let r = read_line("Bandwidth [100mbit]: ");
            let r = if r.is_empty() { "100mbit".into() } else { r };
            qos::apply_profile(&dev, QosProfile::CakeLimited, Some(&r))?;
        }
        "5" => {
            let r = read_line("Rate [50mbit]: ");
            let r = if r.is_empty() { "50mbit".into() } else { r };
            qos::apply_profile(&dev, QosProfile::RateLimit, Some(&r))?;
        }
        "s" | "S" => qos::status(&dev),
        "c" | "C" => qos::clear(&dev)?,
        _ => println!("Unknown."),
    }
    Ok(())
}



fn run_bench_interactive() -> Result<()> {
    use super::benchmark::{self, STREAM_PORT, DEFAULT_DURATION};
    let role = read_line("Role [client/server]: ");
    if role == "server" {
        let port: u16 = read_line(&format!("Port [{STREAM_PORT}]: ")).parse().unwrap_or(STREAM_PORT);
        let dur: u64 = read_line(&format!("Duration seconds [{DEFAULT_DURATION}]: ")).parse().unwrap_or(DEFAULT_DURATION);
        return benchmark::run_server_bench(port, dur);
    }
    let target = read_line("Peer inner IP (e.g. 10.99.1.2): ");
    if target.is_empty() {
        println!("No target.");
        return Ok(());
    }
    let bind = {
        let s = read_line("Bind inner IP (optional): ");
        if s.is_empty() { None } else { Some(s) }
    };
    let proto = {
        let s = read_line("Label/protocol name [manual]: ");
        if s.is_empty() { "manual".into() } else { s }
    };
    let dur: u64 = read_line(&format!("Duration seconds [{}]: ", super::benchmark::DEFAULT_DURATION))
        .parse()
        .unwrap_or(super::benchmark::DEFAULT_DURATION);
    let port: u16 = read_line(&format!("iperf port [{}]: ", super::benchmark::STREAM_PORT))
        .parse()
        .unwrap_or(super::benchmark::STREAM_PORT);
    let r = benchmark::run_client_bench(&proto, &target, bind.as_deref(), dur, port);
    let mut list = vec![r];
    benchmark::rank(&mut list);
    benchmark::print_table(&list);
    Ok(())
}

fn show_registered_transports() {
    let reg = crate::transport_engine::TransportRegistry::global();
    println!("\nRegistered Native Transports (incl. SBS-X):");
    for d in reg.list_descriptors() {
        println!(
            "  {:<12} mux={:<5} mig={:<5} fec={:<5} mtu={:<5} loss_res={:.2} censor_res={:.2} bias={:+.1}",
            d.kind.as_str(),
            d.supports_multiplex,
            d.supports_migration,
            d.supports_fec,
            d.max_payload_bytes,
            d.loss_resilience,
            d.censor_resistance,
            reg.learned_bias_for(d.kind),
        );
    }
}

fn show_censor_status() {
    let json = crate::censor::CensorMonitor::global()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .status_json();
    println!("\nNetwork Censorship Forensics: {json}");
}

fn generate_bootstrap_ed25519() {
    let (seed, pk) = crate::bootstrap::keygen_ed25519();
    println!("\nNew Ed25519 Bootstrap Keypair (kb2):");
    println!("  seed (KEEP SECRET on operator): {}", crate::util::hex(&seed));
    println!("  pubkey (embed in clients):      {}", crate::util::hex(&pk));
}

fn show_autopilot_status() {
    let default_path = std::env::var("KHAYMALI_AUTOPILOT_STATE")
        .unwrap_or_else(|_| "/var/lib/khaymali/autopilot.state".into());
    let path = {
        let s = read_line(&format!("Autopilot state path [{default_path}]: "));
        if s.is_empty() { default_path } else { s }
    };
    println!("\n{}", crate::autopilot::status_text(&path));
}

fn show_tactical_advice() {
    let mode = match crate::stats::INTELLIGENCE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => crate::intelligence::NetworkMode::Watch,
        2 => crate::intelligence::NetworkMode::Degraded,
        3 => crate::intelligence::NetworkMode::Critical,
        _ => crate::intelligence::NetworkMode::Normal,
    };
    let loss_pct = crate::stats::UDP_LOSS_PER_MILLE.load(std::sync::atomic::Ordering::Relaxed) as f64 / 10.0;
    let advice = crate::intelligence::TacticalAdvice::compute(mode, loss_pct, 0, false);
    let surv = crate::pacer::MicroSurvivalProfile::evaluate(mode, loss_pct, 0.0);
    let top = crate::transport_engine::TransportRegistry::global().select_top_n(4);
    let top_s: Vec<&'static str> = top.into_iter().map(|c| c.as_str()).collect();
    println!("\nTactical Intelligence Recommendation:");
    println!("  mode:               {} (loss={:.1}%)", mode.as_str(), loss_pct);
    println!("  top carriers:       {}", top_s.join(" > "));
    println!("  FEC confidence:     {:.3}  (open_loop_rain={})", advice.fec_confidence, advice.force_open_loop_rain);
    println!("  low-entropy cover:  {} (PolyFrame QUIC/STUN)", advice.enable_low_entropy_cover);
    println!("  suggested wire MTU: {} B  |  KAVIR stride={}", advice.suggested_wire_mtu, advice.kavir_stride);
    println!("  canary gate:        {}  |  micro-survival={} (chaff={})", advice.require_canary_probe, surv.active, surv.allow_chaff);
    println!("  SIMORGH swarm:      microflow_rot={}  |  p90_hedge={}", advice.enable_microflow_rotation, advice.enable_speculative_hedge);
    println!("  MORPH & RadioWave:  morph={}  |  chirp_sf={}  |  dtn_ark={}", advice.recommended_morph, advice.radio_spread_factor, advice.dtn_store_forward);
}

fn run_local_fec_matrix() {
    use std::time::Instant;
    println!("\nRunning local in-memory 30% packet-loss FEC benchmark (32 x 256B symbols)...");
    let payload: Vec<u8> = (0..(32 * 256)).map(|i| ((i * 73 + 19) & 0xFF) as u8).collect();

    let t0 = Instant::now();
    let mut rng = crate::baran::SplitMix(0xB4A4_2026);
    let b_ok = (|| -> bool {
        let Ok(enc) = crate::baran::Encoder::new(1, &payload, 256) else { return false };
        let Ok(mut dec) = crate::baran::Decoder::new(1, payload.len(), 256) else { return false };
        let budget = crate::baran::packets_to_send(enc.k(), 0.30, 0.99);
        for seq in 0..budget as u32 {
            if rng.unit() >= 0.30 {
                let _ = dec.push(seq, &enc.symbol(seq));
                if dec.is_complete() { break; }
            }
        }
        dec.finish().as_deref() == Some(payload.as_slice())
    })();
    let b_us = t0.elapsed().as_micros();

    let t1 = Instant::now();
    let mut rng2 = crate::baran::SplitMix(0xF017_2026);
    let f_ok = (|| -> bool {
        let Some(enc) = crate::fountain::GenEncoder::new(1, &payload, 256) else { return false };
        let mut dec = crate::fountain::GenDecoder::new(enc.k(), 256, payload.len() as u32);
        for idx in 0..90u32 {
            if rng2.unit() >= 0.30 {
                let _ = dec.push(1, idx, &enc.symbol(idx));
                if dec.is_done() { break; }
            }
        }
        dec.take_result().as_deref() == Some(payload.as_slice())
    })();
    let f_us = t1.elapsed().as_micros();

    let t2 = Instant::now();
    let k_ok = (|| -> bool {
        let Ok(mut enc) = crate::kavir::KavirEncoder::new(256, 24, 2) else { return false };
        let mut dec = crate::kavir::KavirDecoder::new(256);
        let mut recovered = 0usize;
        for i in 0..16u64 {
            let msg = format!("interactive-burst-pkt-{i:02}").into_bytes();
            let Ok(frames) = enc.push_data(&msg) else { return false };
            for f in frames {
                if !f.is_repair && (4..=7).contains(&f.seq) { continue; }
                if let Ok(sol) = dec.push_frame(&f) { recovered += sol.len(); }
            }
        }
        for _ in 0..3 {
            let r = enc.emit_repair();
            if let Ok(sol) = dec.push_frame(&r) { recovered += sol.len(); }
        }
        recovered == 16
    })();
    let k_us = t2.elapsed().as_micros();

    println!("  BARAN (GF(2) rateless spray, 30% random loss): {}  ({} us)", if b_ok { "PASS" } else { "FAIL" }, b_us);
    println!("  FNT   (GF(2) fountain codec, 30% random loss): {}  ({} us)", if f_ok { "PASS" } else { "FAIL" }, f_us);
    println!("  KAVIR (0-RTT sliding RLNC, 4-pkt burst fade):  {}  ({} us)", if k_ok { "PASS" } else { "FAIL" }, k_us);
}

fn show_flight_recorder() {
    let summary = crate::intelligence::global_flight_recorder()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .summary_text(15);
    println!("\n{summary}");
    let top = crate::transport_engine::TransportRegistry::global().select_top_n(6);
    println!("Current top carriers (TransportRegistry):");
    for (i, c) in top.iter().enumerate() {
        let bias = crate::transport_engine::TransportRegistry::global().learned_bias_for(*c);
        println!("  {}. {:<12} bias={:+.2}", i + 1, c.as_str(), bias);
    }
}
