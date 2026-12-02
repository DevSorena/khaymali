#!/usr/bin/env bash
# Offline unit tests for khaymali-manager helpers (no root, no systemd needed).
set -uo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
export KHAYMALI_MANAGER_SOURCED=1 KHAYMALI_CONF="$T/etc" KHAYMALI_UNITDIR="$T/units" KHAYMALI_LOG="$T/log" \
       KHAYMALI_BACKUP_DIR="$T/bk" KHAYMALI_BINPATH=/bin/true
mkdir -p "$T/etc" "$T/units"
# shellcheck disable=SC1091
. "$HERE/scripts/khaymali-manager"
systemctl() { return 0; }   # stub: no systemd in CI

PASS=0; FAILN=0
ok()   { PASS=$((PASS+1)); }
bad()  { FAILN=$((FAILN+1)); echo "  FAIL: $1"; }
t()    { local name="$1"; shift; if "$@" >/dev/null 2>&1; then ok; else bad "$name"; fi; }
tn()   { local name="$1"; shift; if "$@" >/dev/null 2>&1; then bad "$name"; else ok; fi; }

t  "valid ipv4"            valid_ipv4 203.0.113.7
tn "ipv4 octet > 255"      valid_ipv4 300.1.1.1
tn "ipv4 garbage"          valid_ipv4 abc
t  "private 10/8"          is_private_ip 10.1.2.3
t  "private 172.16/12"     is_private_ip 172.20.0.1
tn "public not private"    is_private_ip 8.8.8.8

# forwards
SOCKS="127.0.0.1:1080"; BRIDGE_LISTEN="0.0.0.0:4444"; METRICS="127.0.0.1:9090"; EXITS="198.51.100.9:443"
t  "fwd simple"            validate_forward "8443@name=A,target=127.0.0.1:8080"
t  "fwd remap"             validate_forward "8080=80@target=127.0.0.1:80"
t  "fwd udp"               validate_forward "2053/udp@target=127.0.0.1:2053"
tn "fwd collides socks"    validate_forward "1080@target=127.0.0.1:80"
tn "fwd collides bridge"   validate_forward "4444@target=127.0.0.1:80"
tn "fwd loop to exit port" validate_forward "9000@target=198.51.100.9:443"
tn "fwd loop loopback"     validate_forward "9000@target=127.0.0.1:443"
tn "fwd bad spec"          validate_forward "abc"
tn "fwd spaces"            validate_forward "80 @x"
[ "$(fwd_local_ports 2000-2003@target=1.1.1.1 | wc -l)" = 4 ] && ok || bad "fwd range expand"

# config validation (the file is sourced by root => strict format only)
printf 'LISTEN="0.0.0.0:443"\nALLOW="a b"\n# c\n\n' > "$T/c1"; t  "conf valid"  conf_valid "$T/c1"
printf 'LISTEN="x"\n$(rm -rf /)\n' > "$T/c2";            tn "conf injection" conf_valid "$T/c2"
printf 'LISTEN="x"; id\n' > "$T/c3";                      tn "conf chained cmd" conf_valid "$T/c3"
printf 'LISTEN="unterminated\n' > "$T/c4";                tn "conf syntax" conf_valid "$T/c4"

# timers
[ "$(interval_spec 1hour)" = hourly ] && ok || bad "interval 1hour"
tn "interval bogus" interval_spec 5years

# unit generation
save_kv "$(conf entry)" EXIT_PUB "$(printf 'a%.0s' {1..64})" EXITS "198.51.100.9:443" SOCKS "127.0.0.1:1080" POOL 8 METRICS "127.0.0.1:9090" SELF_PUB x
write_env entry "$(printf 'b%.0s' {1..64})" ""
write_unit entry >/dev/null 2>&1
U="$T/units/khaymali-entry.service"
t "unit written"          test -s "$U"
t "unit StartLimit off"   grep -q '^StartLimitIntervalSec=0' "$U"
t "unit hardening"        grep -q '^CapabilityBoundingSet=CAP_NET_BIND_SERVICE' "$U"
t "unit state dir"        grep -q '^StateDirectory=khaymali-entry' "$U"
t "unit adapt-state arg"  grep -q -- '--adapt-state /var/lib/khaymali-entry/adapt.state' "$U"
t "unit runtime preserve" grep -q '^RuntimeDirectoryPreserve=yes' "$U"
[ "$(stat -c %a "$U")" = 644 ] && ok || bad "unit mode 644"
[ "$(stat -c %a "$(envf entry)")" = 600 ] && ok || bad "env mode 600"

# backup / restore safety
backup_conf quiet; B="$(ls "$T"/bk/khaymali-conf-*.tar.gz | head -1)"
t  "backup created"       test -f "$B"
[ "$(stat -c %a "$B")" = 600 ] && ok || bad "backup mode 600"
mkdir -p "$T/evil/etc/x"; echo hi > "$T/evil/etc/x/y"; tar -czf "$T/evil.tgz" -C "$T/evil" etc/x
EL=$(tar -tzf "$T/evil.tgz"); grep -qvE "^${CONF#/}(/|$)" <<<"$EL" && ok || bad "foreign archive detected"
# restore() must really refuse it (this used to depend on a SIGPIPE race)
mkdir -p "$T/evil2/other/x"; echo hi > "$T/evil2/other/x/y"; tar -czf "$T/evil2.tgz" -C "$T/evil2" other
restore "$T/evil2.tgz" >/dev/null 2>&1 && bad "restore refuses foreign archive" || ok
[ -e "$T/other/x/y" ] && bad "foreign archive was NOT extracted" || ok
mkdir -p "$T/trav/$(basename "$CONF")"; echo x > "$T/trav/f"
tar -czf "$T/trav.tgz" --transform "s,^f,$(basename "$CONF")/../../escape," -C "$T/trav" f 2>/dev/null
restore "$T/trav.tgz" >/dev/null 2>&1 && bad "restore refuses .. paths" || ok

# tuning list only contains key=value pairs
tune_pairs | grep -qvE '^[a-z0-9_.-]+=.+$' && bad "tune_pairs format" || ok

# v0.16.0
[ "$(list_dedup "k1 k2 k1  k2")" = "k1 k2" ] && ok || bad "dedup keys"
[ "$(list_add "k1" "k1")" = "k1" ] && ok || bad "no duplicate add"
J='khaymali://v1?ep=1.2.3.4:443&pk=aa&sni=s&sec=bb&ek=cc&epk=dd'
[ "$(qparam "$J" ep)" = "1.2.3.4:443" ] && [ "$(qparam "$J" epk)" = dd ] && ok || bad "join params"
tn "join bad scheme" join_check "http://x"
[ "$(lc Bridge)" = bridge ] && ok || bad "case-insensitive mode"
LC_ALL=C grep -q '[^ -~[:space:]]' "$HERE/scripts/khaymali-manager" && bad "manager not ASCII" || ok
# v0.25 SBS-X manager helpers & unit generation
[ "$(strip_uri_host "sbsx://1.2.3.4:4443+5.6.7.8:4443")" = "1.2.3.4" ] && ok || bad "strip_uri_host sbsx dual"
[ "$(strip_uri_port "sbsx://1.2.3.4:4443+5.6.7.8:4443")" = "4443" ] && ok || bad "strip_uri_port sbsx dual"
[ "$(strip_uri_host "auto://9.8.7.6:443")" = "9.8.7.6" ] && ok || bad "strip_uri_host auto"
save_kv "$(conf exit)" LISTEN "0.0.0.0:443" SBSX_LISTEN "0.0.0.0:4443" SBSX_PROFILE "stealth" SBSX_POLICY "parity" ALLOW "aa" CAMO "bb" FALLBACK "example.com:443"
write_env exit "$(printf 'c%.0s' {1..64})" ""
write_unit exit >/dev/null 2>&1
t "exit unit sbsx-listen" grep -q -- '--sbsx-listen 0.0.0.0:4443' "$T/units/khaymali-exit.service"
t "exit unit sbsx profile" grep -q '^Environment=KHAYMALI_SBSX_PROFILE=stealth' "$T/units/khaymali-exit.service"
t "exit unit sbsx policy"  grep -q '^Environment=KHAYMALI_SBSX_POLICY=parity' "$T/units/khaymali-exit.service"
# v0.28 manager env helpers, full feature wiring & TUI syntax
env_set entry KHAYMALI_ALERT_TELEGRAM "123:ABC:999"
[ "$(env_get entry KHAYMALI_ALERT_TELEGRAM)" = "123:ABC:999" ] && ok || bad "env_set/env_get"
[ "$(stat -c %a "$(envf entry)")" = 600 ] && ok || bad "env_set keeps mode 600"
save_kv "$(conf entry)" AUTOPILOT "on" AP_CARRIERS "sbsx,wss,tcp" PADDING "heavy" STEALTH_IDLE "on" STEALTH_IDLE_TIMEOUT "240" PREDICT "on" CENSOR_COOLDOWN "180" BOOTSTRAP_PUBKEY "abcd" BOOTSTRAP_CHANNELS "dns:x@1.1.1.1"
write_unit entry >/dev/null 2>&1
t "entry unit autopilot"   grep -q -- '--autopilot --ap-state /var/lib/khaymali-entry/autopilot.state --ap-carriers sbsx,wss,tcp' "$U"
t "entry unit padding"     grep -q '^Environment=KHAYMALI_PADDING=heavy' "$U"
t "entry unit stealth"     grep -q '^Environment=KHAYMALI_STEALTH_IDLE=on' "$U"
t "entry unit stealth sec" grep -q '^Environment=KHAYMALI_STEALTH_IDLE_TIMEOUT_SECS=240' "$U"
t "entry unit predict"     grep -q '^Environment=KHAYMALI_PREDICTIVE_RECONNECT=on' "$U"
t "entry unit cooldown"    grep -q '^Environment=KHAYMALI_CENSOR_ALERT_COOLDOWN_SECS=180' "$U"
t "entry unit kb2 pubkey"  grep -q '^Environment=KHAYMALI_BOOTSTRAP_PUBKEY=abcd' "$U"
tn "entry token off argv"  grep -q "123:ABC:999" "$U"
t "tui python compiles"    python3 -m py_compile "$HERE/scripts/khaymali-tui"

echo "manager tests: $PASS passed, $FAILN failed"
[ "$FAILN" = 0 ]
