#!/usr/bin/env bash
# Offline coverage checks for the interactive menu: every displayed item must have a
# dispatch arm, and every menu must render/exercise without unbound variables or
# calls to nonexistent subcommands. No root, no network, no services needed.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
M="$ROOT/scripts/peyvand-manager"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
PASS=0; FAIL=0
ok(){ PASS=$((PASS+1)); }
bad(){ FAIL=$((FAIL+1)); printf '  FAIL: %s\n' "$1"; }
check(){ if "$@" >/dev/null 2>&1; then ok; else bad "$*"; fi; }

bash -n "$M" && ok || bad "bash -n peyvand-manager"
if LC_ALL=C grep -qP '[^\x00-\x7f]' "$M"; then bad "peyvand-manager not strictly ASCII"; else ok; fi
python3 -m py_compile "$ROOT/scripts/peyvand-tui" && ok || bad "py_compile peyvand-tui"

# Static: every numbered option shown by a menu has a matching case arm in that menu.
python3 - "$M" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
fails = []
# collect menu function bodies
funcs = {}
for m in re.finditer(r'^(menu_[A-Za-z0-9_]+|menu)\(\)\s*\{', src, re.M):
    name = m.group(1); i = m.end(); depth = 1
    while i < len(src) and depth:
        if src[i] == '{': depth += 1
        elif src[i] == '}': depth -= 1
        i += 1
    funcs[name] = src[m.start():i]
for name, body in funcs.items():
    shown = set(re.findall(r'^\s*(?:item|m_row)\s+([0-9]+)\b', body, re.M))
    arms = set(re.findall(r'\b([0-9]+)\s*(?:\||\))', body))
    # main menu dispatch is a separate function; its displayed rows are in render_main_menu
    if name == 'menu':
        main = funcs.get('render_main_menu', '')
        shown |= set(re.findall(r'^\s*(?:item|m_row)\s+([0-9]+)\b', main, re.M))
    missing = sorted(shown - arms, key=int)
    if missing:
        fails.append(f'{name}: items without case arm: {",".join(missing)}')
if fails:
    print('\n'.join(fails)); sys.exit(1)
PY
if [ $? -eq 0 ]; then ok; else bad "numbered menu items missing case arms"; fi

# Dynamic smoke: source with stubs and drive each menu back out immediately.
mkdir -p "$T/etc" "$T/units" "$T/bin" "$T/ltm"
cat >"$T/bin/peyvand" <<'STUB'
#!/usr/bin/env bash
case "${1:-}" in
  version) echo "peyvand 0.45.0" ;;
  keygen)  echo "private: $(printf '11%.0s' {1..32})"; echo "public: $(printf '22%.0s' {1..32})" ;;
  secret)  echo "deadbeefdeadbeefdeadbeefdeadbeef" ;;
  transports) echo "sbsx mux=true fec=true bias=+0.0" ;;
  usage|--help|help) echo "usage: peyvand <subcommand>" ;;
  *) echo "ok" ;;
esac
exit 0
STUB
chmod +x "$T/bin/peyvand"
export PEYVAND_MANAGER_SOURCED=1 PEYVAND_CONF="$T/etc" PEYVAND_UNITDIR="$T/units" \
       PEYVAND_BINPATH="$T/bin/peyvand" PEYVAND_BACKUP_DIR="$T/bk" PEYVAND_LTM_DIR="$T/ltm" \
       PEYVAND_LIGHT_DIR="$T/light" COLUMNS=120
# shellcheck disable=SC1090
source "$M"
# restore harness counters (manager defines its own ok/bad for UI output)
ok(){ PASS=$((PASS+1)); }
bad(){ FAIL=$((FAIL+1)); printf '  FAIL: %s\n' "$1"; }
systemctl(){ return 0; }
journalctl(){ echo "stub-log"; }
curl(){ echo "# HELP stub"; echo "peyvand_links_ready 0"; }
apply_role(){ return 0; }
conf_set entry LISTEN 0.0.0.0:443
conf_set entry SOCKS 127.0.0.1:1080
conf_set entry EXIT_PUB "$(printf '22%.0s' {1..32})"
conf_set entry EXIT "127.0.0.1:443"
conf_set exit LISTEN 0.0.0.0:443
conf_set bridge ENTRY 127.0.0.1:443
conf_set bridge ENTRY_PUB "$(printf '22%.0s' {1..32})"
conf_set bridge EXIT 127.0.0.1:443

SMOKE_ERR="$T/smoke.err"; : >"$SMOKE_ERR"
smoke(){ local name="$1" input="$2" rc=0
  printf '%b' "$input" | timeout 10 "$name" >/dev/null 2>>"$SMOKE_ERR" || rc=$?
  if [ "$rc" -eq 124 ]; then bad "$name timed out"; else ok; fi
}
smoke render_main_menu ''
smoke menu_setup '0\n'
smoke menu_manage '0\n'
smoke menu_conntest '0\n'
smoke menu_forensics '0\n'
smoke menu_intel '0\n'
smoke menu_sbsx '0\n'
smoke menu_optimize '0\n'
smoke menu_ltm '0\n'
smoke menu_tunnel_suite '0\n'
smoke menu_advanced '0\n'
smoke menu_role_config '0\n'
smoke menu_runtime_env '0\n'
smoke menu_choose_tunnel '0\n'
smoke menu_candidate_pool '0\n'
smoke menu_gost '0\n'
smoke menu_peyvand_gost_relay '0\n'
smoke menu_advanced_frp '0\n'
smoke menu_cli_runner 'q\n'

# Dynamically exercise every numbered option in every menu with stubbed services.
drive_all(){ local name="$1" max="$2" n i
  local rc=0
  for n in $(seq 1 "$max"); do
    { printf '%s\n' "$n"; for i in $(seq 1 30); do printf '0\n'; done; } | \
      timeout 15 "$name" >/dev/null 2>>"$SMOKE_ERR" || rc=$?
    if [ "$rc" -eq 124 ]; then bad "$name option $n timed out"; rc=0; fi
  done
  ok
}
drive_all menu_setup 6
drive_all menu_manage 9
drive_all menu_conntest 9
drive_all menu_forensics 5
drive_all menu_intel 13
drive_all menu_sbsx 9
drive_all menu_optimize 10
drive_all menu_ltm 7
drive_all menu_tunnel_suite 12
drive_all menu_advanced 14
drive_all menu_role_config 13
drive_all menu_runtime_env 3
drive_all menu_choose_tunnel 1
drive_all menu_candidate_pool 8

if grep -qE 'unbound variable|command not found|syntax error' "$SMOKE_ERR"; then
  bad "menu smoke produced shell errors"; grep -E 'unbound variable|command not found|syntax error' "$SMOKE_ERR" | head -5 >&2
else ok; fi

printf 'menu coverage: %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" = 0 ]
