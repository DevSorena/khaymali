# Peyvand v0.44.0 — Complete Rebranding + Full Connection Test + Autopilot

## Highlights

### 1. Complete rebranding to `peyvand`
- **Zero** case-insensitive old-name references in source, docs, configs, scripts, tests, release/workflow files, service units, generated installers, protocol labels, identifiers, log output, URLs, package/binary names, and GitHub metadata.
- Package/binary/library name `peyvand`; `peyvand-manager`; `peyvand-tui`; `peyvand-gost`; `peyvand-gost-relay-*`; old aliases removed.
- `PEYVAND_*`; `/etc/peyvand`; `/var/lib/peyvand`; `/run/peyvand`; `peyvand-*.service`; repo URLs `https://github.com/DevSorena/peyvand`.
- Related abbreviations/names renamed: `peyvand_light`, `peyvand-pair://`, `X-Peyvand-*`, `PEYVAND_GOST_*`, `peyvand-light`, Persian project name → `پیوند`.
- Rebranding only; all existing tunnels, carriers, engines, protocols, configuration keys, menu features, release workflows, scripts, docs and tests are preserved.

### 2. Complete menu overhaul + every feature
- New **Complete Feature Console** (main menu item 12).
- Full transport catalog; choose currently selected tunnel; build URIs for TCP, TCP+Camo, UDP, Ktunnel, WS, WSS, SSH, Spoof, ZALZAL, SHABNAM, SARAB, BADSABA, SANGAR, SADAF, NAFAS, TUFAN, PEYGHAM, SBS-X, MORPH, FNT, Auto, Peyvand-Gost relays, advanced FRP, Mirage, Siphon, Chrono, Phantom, Ghost, and more.
- Candidate pool management; add/remove/replace/clear; per-exit `w`, `p`, `max`, `standby`, `drain`; `pool-mode`; `failback`.
- Complete per-role configuration editor + runtime `PEYVAND_*` environment editor; set/unset; validation; restart/verify; no manual editing; no external editor.
- Autopilot tuning; thresholds; cooldown; per-day; quiet; carriers; timezone; path test; monitor-only; spare; hysteresis; brownout; rotate; MORPH; Vanguard; NLP; PathIntel; Predict; Bootstrap.
- Peyvand-Gost relay manager (all 7); advanced FRP + Backhaul; Xray; SSH; cluster; mesh; LB; Carrier Swap; rescue; revpath; Pathtest; FEC; LTM; Light; QoS; backup; update; doctor; CLI command runner.
- **CLI Command Runner** can invoke any `peyvand` subcommand + flags without a shell; hard-to-undo operations require confirmation; output, return code, operation result shown.
- Fixed broken options, stale labels/counts, quoting, numeric input, case handling, `menu_ltm`, `menu_choose_tunnel`, `menu_intel`, `menu_conntest`, conf parsing, `--camo-fallback`, bridge camo, per-exit policy, active status, currently selected tunnel, result display.
- `write_unit` renders Exit / Entry / Bridge options: all listeners, camo, pool, autopilot, alerts, adaptive, session, mux, forwards, dial, TUN, reverse, relay, FRP/Peyvand-Gost addresses, runtime env knobs.
- Built-in `peyvand tunnels` Control Center + `peyvand-manager` + `peyvand-tui` rebranded and version-aligned.

### 3. Complete Connection Test
- Every registered `CarrierKind`, transport family, Peyvand-Gost relay, advanced FRP method, diagnostic, profile-only / helper / external-relay carrier, LTM/kernel/Light helper, Mirage/Siphon/Chrono/Phantom/Ghost name is **reported, not silently skipped**. Untestable/unreachable methods are marked `BLOCKED`, `NOT_TESTED`, or `probe`, never falsely `PASS`.
- Added live tested **sadaf, nafas, tufan, peygham, spoof**; **all 7 `peyvand-gost-relay-*`**; **all 7 `frp-*`**; **sadaf/nafas/tufan/peygham** full-duplex metrics; remote relay checks run when matching relay/listener is deployed.
- Metrics per tunnel: reachability, RTT latency, jitter, packet loss, stability, throughput, score, verdict, family, tier, note.
- Rankings + winners: `best_primary`, `best_failover`, `best_harsh`, `best_wartime`, ranked pool, network assessment, PMTU, recommended MORPH/SBSX/Vanguard/Badsaba; `STAB` column.
- Connection test scheme renamed to `peyvand-pair://`; `23` hardcoded counts replaced with all registered methods.

### 4. Autopilot core + tunnel intelligence
- **QualityDropDetector:** confirmed sustained latency / jitter / packet-loss / goodput regression detection with baseline EWMA, non-finite rejection, three consecutive bad samples to trigger, three consecutive healthy samples to recover, event latching, and recovery hysteresis.
- Sustained `quality-drop` events feed existing `voluntary_switch`, which verifies a better alternative and rolls back; all anti-flapping, dwell, retry, hourly budget, emission, thrash, failover, verify, rollback, self-healing guards remain.
- Connection Test adds explicit `AVAIL` + clearer `STAB`, `LOSS`, `RTT`, `JITTER`, `SPEED`, `SCR`, `VERDICT`; availability `received/sent`, stability from measured availability + jitter + loss, `score_pct`, per-tunnel real metrics.
- Auto-setup ranking prefers score, real stability, jitter, loss, latency; currently blocked candidates remain enrolled; honest `NOT_TESTED`, `BLOCKED`, probe-only results.
- Added `apply_self_healing_reset`: clear sticky failure penalties, release forced bad carrier, automatic best reconnect, re-scan + re-rank, `self_heal` event + Telegram.
- `Diagnosis::AllReachable` triggers self-healing reconnection when network paths answer but encrypted session is stuck.
- Retained + verified continuous active + candidate health/quality; RTT; jitter; loss; CUSUM; regime FSM; brownout; throttle; stalls; resets; intelligence; candidate scoring; spare checks.
- Smart degradation + outage detection; `Brownout`; `CUSUM`; `regime_fsm`; adaptive thresholds; smart reconnect; unexpected-drop failover; process crash recovery (`Restart=always`, `RestartSec=3`, `StartLimitIntervalSec=0`); rollback; verification.
- Anti-flapping / hysteresis; `ThrashGuard`; `PROBATION`; `VOLUNTARY_DWELL`; `VOLUNTARY_RETRY`; `MAX_SWITCHES_PER_WINDOW`; `MIN dwell`; score margin `HYSTERESIS_RATIO`; challenger confirmations; backoff; cooldown; daily budget; probation; flap penalty.
- Safe automatic failover to best-performing alternative; orthogonal family; ranked candidates; learned scores; hot spares; shadow race; rollback; restored previous choice; `MAX_TRIES_PER_RUN`.
- Ongoing parameter optimization: `auto_optimize_entry`, `AutoProbe`, `bandit`, `regime_fsm`, `MORPH`, `SBSX`, `PADDING`, `STEALTH`, `FEC`, `Sangar`, `Zalzal`, `Shabnam`, `Sarab`, `Badsaba`, `Vanguard`, `Mirage`, `Spectral`, `Playbook`, `Siphon`, `Fleet`, `Burn`, `Chrono`, learned verify, TTR, hourly affinity, time-of-day, path-test learning, adapt state.
- Menu **Self-Healing Service** check / restart / restart-if-down / recover + verify.

### 5. Auto-Setup wired to full Connection Test + Autopilot
- Auto-Setup Exit creates all multi-carrier listeners; Auto-Setup Entry tests **all available tunnels**.
- Candidates include base, Camo, SBS-X, ZALZAL, SHABNAM variants, SARAB, SANGAR, SADAF, NAFAS, TUFAN, PEYGHAM, FNT, Spoof, WSS, WS, Ktunnel, UDP, Badsaba, FNT, Peyvand-Gost relays, advanced FRP, created listeners; merged external `PEYVAND_GOST_RELAY_ADDRS`, `FRP_ADVANCED_ADDRS`, `KH...` legacy not retained.
- Full test measures live quality; best + stable primary, orthogonal failover, harsh, wartime, ranked pool selected; scoring chooses best; recommendations applied.
- `BEST_EXIT_POOL`, `BEST_PRIMARY_CARRIER`, `BEST_FAILOVER_CARRIER`, `BEST_HARSH`, `BEST_WARTIME`, MORPH, SBSX, Vanguard, Badsaba hints applied where supported.
- `AUTOPILOT=on`, `PREDICT=on`, `AUTOPILOT_SPARE=1`, `AUTOPILOT_BROWNOUT=act`, `AUTOPILOT_ROTATE=on`, `AUTO_VANGUARD`, `NLP_MODE=active`, `PATH_INTEL=active`.
- `apply_role entry` starts `peyvand-entry --autopilot`; immediate `status`; optional Telegram notification; **Auto-Optimize** re-tests all + reapplies + retrains + applies `BBR/FQ`.
- Auto-Setup + Auto-Optimize + Connection Test `1-Click Auto-Setup` hand control to Autopilot.

## Verification
- `cargo check --locked --all-targets --features full`: PASS
- `cargo test --locked`: **639 passed, 0 failed, 1 ignored** + **22** + **5** + **3** integration tests; **0 failed**
- `cargo test --locked --lib --features full`: **639 passed, 0 failed, 1 ignored**
- `cargo build --locked --release --features full`: PASS
- `bash -n scripts/peyvand-manager`: PASS
- strictly 7-bit ASCII `scripts/peyvand-manager`: PASS
- `python3 -m py_compile scripts/peyvand-tui`: PASS
- `tests/manager.sh`: **66 passed, 0 failed**
- `tests/scripts_selftest.sh`: **11 passed, 0 failed**
- `git diff --check`: PASS
- Case-insensitive old-name scan, tracked-file scan, file-name scan, Persian old-name scan: **0 matches**

## Release
- Version `0.42.0` → `0.44.0`.
- Tag `v0.44.0`.
- GitHub Release `v0.44.0`.
- Release workflow builds `peyvand-linux-amd64.tar.gz`, `peyvand-linux-arm64.tar.gz`, `.sha256`, `RELEASE_MANIFEST.sha256`; provenance attestations (best-effort) are attempted best-effort when Sigstore is available; attaches artifacts automatically.
