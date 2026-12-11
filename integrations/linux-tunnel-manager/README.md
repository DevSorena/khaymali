# Linux Tunnel Manager (integrated into core)

This companion is **part of the main Peyvand binary** (pure Rust).

There is no separate Python/Go package anymore.

## Commands

```bash
# Interactive classic tunnels + Peyvand Light
sudo peyvand tunnels

# Boot restore / cleanup
sudo peyvand tunnels-restore
sudo peyvand tunnels-clean

# Data plane (usually managed via systemd after menu setup)
sudo peyvand light --config /etc/peyvand-light/config.json
```

## State

- Classic tunnels: `/etc/peyvand/tunnels/tunnels.json`
- Light config: `/etc/peyvand-light/config.json`
- Service: `peyvand-light.service` (ExecStart → `peyvand light --config ...`)
- Boot unit: `peyvand-tunnels-restore.service`

## Build

Built with the main crate — no extra crate required:

```bash
cargo build --release
sudo install -m 755 target/release/peyvand /usr/local/bin/peyvand
```

Source lives in `src/ltm/`.

## Automatic benchmark (iperf3)

```bash
# Peer A (server side of the tunnel inner IP)
sudo peyvand tunnels-bench --server --port 5201 --duration 5

# Peer B (client)
sudo peyvand tunnels-bench --target 10.99.1.2 --bind 10.99.1.1 --duration 5 --proto gre
```

Or from the interactive menu: `peyvand tunnels` → option **9**.

If `iperf3` is missing, a pure-TCP flood/sink fallback is used automatically.

## QoS on tunnel interfaces

```bash
# Recommended default: CAKE on the tunnel iface + host BBR/fq
sudo peyvand tunnels-qos --dev peyvand_light0 --profile cake

# Cap uplink to 80% of real bandwidth (reduces bufferbloat)
sudo peyvand tunnels-qos --dev peyvand_light0 --profile cake-limit --rate 80mbit

# Classic HTB rate limit + fq_codel classes
sudo peyvand tunnels-qos --dev gre_0 --profile htb --rate 50mbit

# Host sysctl only
sudo peyvand tunnels-qos --profile host

sudo peyvand tunnels-qos --dev peyvand_light0 --status
sudo peyvand tunnels-qos --dev peyvand_light0 --clear
```

Profiles: `host` | `low-latency` (fq_codel) | `cake` | `cake-limit` | `htb`.
