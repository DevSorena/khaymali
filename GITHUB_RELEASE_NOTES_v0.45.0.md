# Peyvand v0.45.0 — Complete Menu, Gost Tunnel & Core Resilience

## Full changelog

### Menu completeness
- Fixed numbered key lists with no numeric handlers in role config and allowed-keys menus: typing a listed number now edits/removes that item.
- Made `write_unit` safe under `set -u`: sourced variables default correctly and required keys are validated before restart; config unset can no longer crash the service restart.
- Added real runtime-environment unset action (the advertised `u` option now exists) and a loop instead of a one-shot setter.
- Fixed built-in Control Center Connection Test options 3/4 running `full` instead of `wartime`/`quick`.
- Fixed TUI `f` key and Uninstall action that opened the general menu: both now dispatch real manager CLI actions (`forwards`, `uninstall`).
- Exposed GRE wrap (`direct|wss|6to4|4in6`) and path-MTU keeper (`show|set|step-down`) from Tunneling Suite option 6.
- Added manager CLI `uninstall`, `forwards`, `clock`; added menu Clock Status; corrected stale option descriptions and per-exit pool defaults.

### First-class `gost` tunnel
- Added `gost://RELAY?target=HOST:PORT` as a first-class `CarrierKind::Gost` mapped to Peyvand-Gost `relay+tls`, with full registry, scoring, family, Vanguard priority, Connection Test, Auto-Setup, Auto-Optimize and Autopilot wiring.
- Auto-Setup Exit renders/installs a Gost relay with generated self-signed certs and shared token; Entry receives the token into `PEYVAND_GOST_TOKEN` and tests the `gost://` candidate.
- Added repeating `hop=` query for multi-hop chains, target requirement to avoid relay self-loops, TLS `insecure: true` for generated relay certs, and relay apply that checks binary health, enable, restart and active state.
- Hardened Gost transport with RAII child/temp cleanup across cancellation and errors, child stderr capture, early exit detection and scratch-port retry.

### Core / Autopilot resilience
- `select_best` now filters non-dialable carriers; hysteresis compares candidate and incumbent with the same scoring path.
- Benchmark samples expire (TTL) and learned bias decays with a half-life.
- Fresh-link verification requires a real success after a forced switch; global traffic no longer masks a dead active carrier.
- Quality-drop detector resets on hard outage; self-healing clears failure streak and stale spares and forces reselection.
- Autopilot failover has a bounded total-run deadline and faster readiness polling.
- Added `gost` rank metrics and coverage aliases.

### Release
- Version `0.44.0` -> `0.45.0`; release tag `v0.45.0`; GitHub Release notes.


- **Autopilot quality sentinel:** added confirmed latency / jitter / packet-loss / goodput regression detection with recovery hysteresis; sustained quality drops feed safe `voluntary_switch`, still bounded by existing dwell, retry, thrash, emission, anti-flapping, failover and self-healing checks.
- **Connection Test output:** added explicit `AVAIL` column alongside packet loss, RTT, jitter, stability, speed, score and verdict; per-tunnel availability is `received / sent`, and stability uses measured availability + jitter + loss.
- **Auto-setup ranking:** order reachable candidates by score, then real handshake/data stability, jitter, loss and latency; all tested + currently blocked candidates remain in the Autopilot pool; no legacy old-name references remain.


## Verification
- `cargo test --locked`: full suite passing.
- `cargo check --locked --all-targets --features full`: passing.
- `bash tests/manager.sh` and `tests/scripts_selftest.sh`: passing.
- `bash -n scripts/peyvand-manager`, `python3 -m py_compile scripts/peyvand-tui`: passing.
- Release workflow builds static amd64/arm64 tarballs + SHA-256 files and attaches them to this release.
