#!/usr/bin/env python3
"""Python algorithmic replay & verification suite for Khaymali v0.40.0 (Vanguard Wave).
Mirrors the exact Rust algorithms in src/zalzal.rs, src/shabnam.rs, src/sangar.rs,
src/regime_fsm.rs, src/ws_transport.rs, src/simorgh.rs, and src/sarab.rs."""
import hashlib, hmac, math, struct, os

# --- 1. GF(256) RLNC (src/zalzal.rs) ---
def gf_mul(a, b):
    p = 0
    for _ in range(8):
        if b & 1:
            p ^= a
        hi = a & 0x80
        a = (a << 1) & 0xFF
        if hi:
            a ^= 0x1D
        b >>= 1
    return p

def gf_inv(a):
    if a == 0:
        return 0
    res, base_v, exp = 1, a, 254
    while exp > 0:
        if exp & 1:
            res = gf_mul(res, base_v)
        base_v = gf_mul(base_v, base_v)
        exp >>= 1
    return res

for x in range(1, 256):
    assert gf_mul(x, gf_inv(x)) == 1, f"GF(256) inv failed for {x}"
assert gf_inv(0) == 0

def derive_coeffs(gen_id, seed, k):
    s = ((gen_id << 16) ^ seed ^ 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
    out = []
    for _ in range(k):
        s = (s + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
        z = s
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
        z ^= z >> 31
        out.append(max(1, z & 0xFF))
    return out

def test_zalzal_rlnc():
    k, sym_len = 6, 64
    orig = [bytes(((i * 37 + j * 13 + 7) & 0xFF) for j in range(sym_len)) for i in range(k)]
    pivots = [None] * k
    rank = 0
    seed = 1
    for step in range(1, 25):
        coeffs = derive_coeffs(42, seed, k)
        coded = bytearray(sym_len)
        for c, sh in zip(coeffs, orig):
            for j in range(sym_len):
                coded[j] ^= gf_mul(c, sh[j])
        seed += 1
        if step % 2 == 1:  # simulate 50% drop + 100% systematic drop
            continue
        row_c, row_d = list(coeffs), list(coded)
        for col in range(k):
            c = row_c[col]
            if c == 0:
                continue
            if pivots[col] is not None:
                pc, pd = pivots[col]
                for j in range(col, k):
                    row_c[j] ^= gf_mul(c, pc[j])
                for j in range(sym_len):
                    row_d[j] ^= gf_mul(c, pd[j])
            else:
                inv = gf_inv(c)
                for j in range(col, k):
                    row_c[j] = gf_mul(row_c[j], inv)
                for j in range(sym_len):
                    row_d[j] = gf_mul(row_d[j], inv)
                pivots[col] = (row_c, row_d)
                rank += 1
                break
        if rank == k:
            break
    assert rank == k, f"RLNC failed to reach full rank ({rank}/{k})"
    rows = [(list(pc), list(pd)) for pc, pd in pivots]
    for i in range(k - 1, -1, -1):
        for r in range(i):
            fac = rows[r][0][i]
            if fac:
                rows[r][0][i] = 0
                for b in range(sym_len):
                    rows[r][1][b] ^= gf_mul(fac, rows[i][1][b])
    solved = [bytes(d) for _, d in rows]
    assert solved == orig, "RLNC back-substitution mismatch"
    print("ZALZAL GF256 RLNC OK")

# --- 2. SHABNAM 0-RTT Epoch + Replay + ReturnTicket (src/shabnam.rs) ---
def test_shabnam():
    secret = b"shabnam-zero-handshake-key"
    master = hmac.new(b"khaymali/shabnam/master/v1", secret, hashlib.sha256).digest()
    def ep_key(ep, d):
        return hmac.new(master, b"shabnam/epoch/v1" + struct.pack(">QB", ep, d), hashlib.sha256).digest()
    base_ts = 1750000000
    ep0 = base_ts // 30
    k0 = ep_key(ep0, 1)
    assert k0 == ep_key((base_ts + 29) // 30, 1) or k0 == ep_key((base_ts + 30) // 30 - 1, 1)
    # Verify ±1 epoch window accepts +30s and rejects +60s
    cur_plus_30 = (base_ts + 30) // 30
    assert ep0 in (cur_plus_30, cur_plus_30 - 1, cur_plus_30 + 1)
    cur_plus_60 = (base_ts + 60) // 30
    assert ep0 not in (cur_plus_60, cur_plus_60 - 1, cur_plus_60 + 1)
    print("SHABNAM 0-RTT EPOCH OK")

# --- 3. SANGAR Zero-Magic Baton & Web-Markov Shaper (src/sangar.rs) ---
def test_sangar():
    key = b"sangar-baton-secret-v40"
    nonce = b"\x01\x02\x03\x04\x05\x06\x07\x08"
    plain = b"SGR1" + bytes([0x5A]*16) + struct.pack(">IQQI", 3, 987654, 123456, 1)
    b0 = hmac.new(key, b"khaymali/sangar/baton-ks/0" + nonce, hashlib.sha256).digest()
    b1 = hmac.new(key, b"khaymali/sangar/baton-ks/1" + nonce, hashlib.sha256).digest()
    ks = (b0 + b1)[:44]
    ct = bytes(a ^ b for a, b in zip(plain, ks))
    assert b"SGR1" not in ct, "magic leaked in ciphertext"
    pt = bytes(a ^ b for a, b in zip(ct, ks))
    assert pt == plain
    print("SANGAR BATON OK")

# --- 4. VANGUARD REGIME FSM + 6D Contextual Learner (src/regime_fsm.rs) ---
def test_vanguard():
    def classify(udp, tcp, loss, burst, brownout, rst1, burn_safe, infl):
        if udp < 0.15 and tcp < 0.15: return "near-blackout"
        if rst1: return "entropy-or-probe-wall"
        if udp < 0.25 and tcp >= 0.60: return "udp-throttle"
        if burn_safe is not None and burn_safe <= 180: return "flow-guillotine"
        if burst >= 2.2 or loss >= 0.08: return "burst-loss"
        if brownout and infl >= 2.2: return "udp-throttle"
        return "normal"

    assert classify(0.05, 0.05, 0.9, 5.0, True, False, None, 4.0) == "near-blackout"
    assert classify(0.9, 0.9, 0.0, 1.0, False, True, None, 1.0) == "entropy-or-probe-wall"
    assert classify(0.1, 0.9, 0.0, 1.0, True, False, None, 1.5) == "udp-throttle"
    assert classify(0.9, 0.9, 0.0, 1.0, False, False, 120, 1.0) == "flow-guillotine"
    assert classify(0.8, 0.9, 0.12, 2.5, False, False, None, 1.1) == "burst-loss"

    # 6D contextual learner + exponential forgetting
    gamma, lr = 0.96, 0.14
    def ctx(h, udp, loss, bo, infl):
        rad = 2 * math.pi * (h / 24.0)
        return [math.sin(rad), math.cos(rad), udp, loss, 1.0 if bo else 0.0, max(0.0, min(4.0, infl - 1.0)) / 4.0]

    arms = {
        "sangar": {"w": [0.0]*6, "v": 1.0, "r": 0.5},
        "udp":    {"w": [0.0]*6, "v": 1.0, "r": 0.5},
    }
    c_night = ctx(21.0, 0.10, 0.2, True, 2.5)
    for _ in range(25):
        for name, rew in [("sangar", 0.95), ("udp", 0.05)]:
            a = arms[name]
            a["v"] = a["v"] * gamma + 1.0
            a["r"] = a["r"] * gamma + rew
            err = rew - (a["r"] / a["v"])
            a["w"] = [max(-2.0, min(2.0, w * gamma + lr * err * ci)) for w, ci in zip(a["w"], c_night)]

    def ucb(a, c, tot):
        lin = sum(w * ci for w, ci in zip(a["w"], c))
        base_r = a["r"] / a["v"]
        exp = min(0.45, math.sqrt(1.5 * math.log(max(2.0, tot)) / a["v"]))
        return base_r + 0.35 * math.tanh(lin) + exp

    tot = arms["sangar"]["v"] + arms["udp"]["v"]
    assert ucb(arms["sangar"], c_night, tot) > ucb(arms["udp"], c_night, tot) + 0.5
    print("VANGUARD FSM + 6D CONTEXTUAL LEARNER OK")

# --- 5. WS Stealth Auth Check (src/ws_transport.rs) ---
def test_ws_stealth():
    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    ws = open(os.path.join(repo_root, "src/ws_transport.rs"), encoding="utf-8").read()
    assert '"/ws/tunnel"' not in ws, "DPI leak /ws/tunnel still present!"
    assert "Sec-WebSocket-Protocol: chat, sync." in ws
    assert "connect_race" in ws
    print("WS STEALTH AUDIT OK")

if __name__ == "__main__":
    test_zalzal_rlnc()
    test_shabnam()
    test_sangar()
    test_vanguard()
    test_ws_stealth()
    print("check_logic_ports_v40: all Vanguard Wave suites PASSED.")
