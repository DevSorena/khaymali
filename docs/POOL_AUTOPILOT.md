# Pool, Autopilot and alerts (v0.17.0)

## Pool
```
khaymali entry ... \
  --exit 203.0.113.5:443;w=3 --exit 198.51.100.9:443;w=1 --pool-mode balance
khaymali entry ... --exit A:443;p=0 --exit B:443;p=1;standby --pool-mode failover --failback manual
khaymali pool status | drain B:443 | undrain B:443 | failback
```
Modes: failover (lowest p), balance (random by w), sticky, latency (lowest RTT), least (fewest live links per weight). `max=` caps live links (overflow goes to standby), `drain` stops new links.

## Autopilot
One --exit per carrier the Exit listens on:
```
khaymali entry ... --camo-secret S --camo-sni NAME \
  --exit HOST:443 --exit udp://HOST:444 --exit ktunnel://HOST:445 \
  --autopilot --ap-down 5 --ap-cooldown 30 --ap-per-day 6 --ap-quiet 2-5 \
  --alert-telegram BOT_TOKEN:CHAT_ID
khaymali autopilot            # history
```
Default state file: /var/lib/khaymali/autopilot.state (`--ap-state off` disables).

### What the autopilot learns (state file lines)
`E` events, `R` run times, `F` penalised carriers, `W`/`X` wins/failures per carrier, `T` smoothed seconds-to-up, `C` failed runs in a row (cooldown backoff), `H` outages per local hour. `khaymali autopilot` summarises them. Diagnosis events: `total blackout` (every carrier blocked; switching cannot help, the cooldown backs off), `selective block`, `all carriers reachable but tunnel down` (check the Exit process). A carrier that drops again within 10 minutes of a switch is logged as `flapped` and penalised.

### Learning added later
State lines `BW|block:carrier|n` / `BF|block:carrier|n` count wins/failures per 6-hour local block. In one of the three worst outage hours (>= 3 outages) the autopilot waits half of `--ap-down`. The verify window stretches to 3x a carrier's usual time-to-up (max 120 s). The tunnel's own bandit is persisted in `KHAYMALI_LEARN_STATE` (default `/var/lib/khaymali/bandit.state`, `off` disables), decays by half per day, and votes in the autopilot ranking and in `auto://` dial order.

### Canary
During a cooldown the autopilot probes every carrier once a minute (`CANARY_EVERY_SECS`); the first answer cancels the remaining cooldown (not the daily limit, quiet hours or down timer).
