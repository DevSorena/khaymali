#!/usr/bin/env python3
"""Static cross-reference check for environments without a Rust toolchain.

For every `crate::module::item` path used in the listed source files, verify that
src/<module>.rs declares `pub ... item`. Catches typos and missing `pub` early; it does NOT
type-check anything. Usage: python3 scripts/check_xrefs.py  (run from the repo root)."""
import os, re, sys

FILES = [
    "mayfly", "brutal", "cartographer", "fragpolicy", "hydra", "caravan", "ladder",
    "mailbag", "chameleon", "brain", "camo", "mux", "autopilot", "evasion",
    "phantom_split", "ghost_tcp", "mirage_edge", "siphon", "dropbox",
    "cusum", "world_oracle", "bandit", "swarm_iq", "causality", "arbitrator",
    "chrono_hop", "spectral_shape", "deadman_mesh", "decoy_replay", "covert_pulse", "blackbox_flight",
    "burn_clock", "thrash_guard", "brownout", "entropy_guard",
    "zalzal", "shabnam", "sangar", "badsaba", "replay_guard", "regime_fsm", "transport", "exit", "ws_transport", "simorgh", "sarab", "ktunnel", "sbsx",
    "ltm/menu", "main",
]
SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src")
bad, seen = 0, set()
for f in FILES:
    s = open(os.path.join(SRC, f + ".rs"), encoding="utf-8").read()
    for m in re.finditer(r"crate::(\w+)::(\w+)", s):
        mod, name = m.group(1), m.group(2)
        if (mod, name) in seen:
            continue
        seen.add((mod, name))
        p = os.path.join(SRC, mod + ".rs")
        if not os.path.exists(p):
            if os.path.isdir(os.path.join(SRC, mod)):
                continue
            print("no module", mod, "(used in", f + ")"); bad += 1; continue
        t = open(p, encoding="utf-8").read()
        if re.search(r"pub(?:\(crate\))?\s+(?:async\s+)?(?:const\s+)?(?:fn|struct|enum|const|static|mod|type|trait)\s+" + re.escape(name) + r"\b", t):
            continue
        print("missing or not pub:", mod + "::" + name, "(used in", f + ")"); bad += 1
print("unresolved:", bad)
sys.exit(1 if bad else 0)
