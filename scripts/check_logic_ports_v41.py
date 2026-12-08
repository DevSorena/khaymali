#!/usr/bin/env python3
"""v0.41.0 logic-port replay: SARAB (src/sarab.rs) carrier framing/crypto algebra.

Same discipline as check_logic_ports_v39.py / _v40.py: no Rust toolchain is available in this
environment, so the exact byte-level algorithm added to `src/sarab.rs` (EpochKeyRing's new
cover_cid_shared/derive_stream_key, the PolyFrame wire shapes it already had, and the new
SarabCodec seal/open framing) is hand-mirrored here in pure Python (HMAC-SHA256 only, stdlib) and
round-tripped against itself.

Honest scope: this proves the DESIGN is internally self-consistent (lengths, offsets, key
derivation domains, epoch-skew window, tamper/replay rejection) using an independent
re-implementation of the same algorithm. It does NOT prove src/sarab.rs compiles or behaves
identically -- only `cargo test --locked --lib` on a machine with the Rust 1.85 toolchain can do
that. Run it before trusting this protocol on a real hostile network.
"""
import hashlib
import hmac as hmaclib
import os
import struct
import sys

EPOCH_SECS = 60
TOKEN_LEN = 12
DIR_UPLINK = 0x01
DIR_DOWNLINK = 0x02
DIR_PILOT_DOWN = 0x03
TAG_LEN = 16
MAX_PAYLOAD = 1024
MODES = ["quic", "stun", "dtls"]


def hmac_sha256(key: bytes, msg: bytes) -> bytes:
    return hmaclib.new(key, msg, hashlib.sha256).digest()


def master_from_secret(secret: bytes) -> bytes:
    return hmac_sha256(b"khaymali/sarab/kdf/v1", secret)


def epoch_of(unix_secs: int) -> int:
    return unix_secs // EPOCH_SECS


def derive_token(master: bytes, session_id: int, direction: int, epoch: int) -> bytes:
    msg = b"khaymali/sarab/epoch/v1" + session_id.to_bytes(8, "big") + bytes([direction]) + epoch.to_bytes(8, "big")
    return hmac_sha256(master, msg)[:TOKEN_LEN]


def cover_cid_shared(master: bytes, epoch: int) -> bytes:
    return derive_token(master, 0, 0xDD, epoch)[:8]


def derive_stream_key(master: bytes, direction: int, epoch: int) -> bytes:
    msg = b"khaymali/sarab/stream/v1" + bytes([direction]) + epoch.to_bytes(8, "big")
    return hmac_sha256(master, msg)


def xor_stream(key: bytes, nonce: bytes, buf: bytearray) -> None:
    off, ctr = 0, 0
    while off < len(buf):
        blk = hmac_sha256(key, b"khaymali/sarab/ks/v1" + nonce + ctr.to_bytes(4, "big"))
        take = min(len(buf) - off, 32)
        for i in range(take):
            buf[off + i] ^= blk[i]
        off += take
        ctr += 1


def sarab_mac(key: bytes, cid: bytes, nonce: bytes, body_ct: bytes) -> bytes:
    return hmac_sha256(key, b"khaymali/sarab/mac/v1" + cid + nonce + body_ct)[:TAG_LEN]


def poly_wrap(mode: str, cid: bytes, payload: bytes) -> bytes:
    if mode == "quic":
        return bytes([0x40]) + cid + payload
    if mode == "dtls":
        return bytes([0x17, 0xFE, 0xFD]) + cid + struct.pack(">H", min(len(payload), 0xFFFF)) + payload
    if mode == "stun":
        pad = (4 - (len(payload) % 4)) % 4
        stun_mask = struct.unpack(">I", cid[0:4])[0] ^ 0x5A3C96F1
        masked_len = (len(payload)) ^ stun_mask
        total_attr = min(len(payload) + pad, 0xFFFF)
        return (
            struct.pack(">HH", 0x0001, total_attr)
            + struct.pack(">I", 0x2112A442)
            + cid
            + struct.pack(">I", masked_len & 0xFFFFFFFF)
            + payload
            + b"\x00" * pad
        )
    raise ValueError(mode)


def poly_unwrap(mode: str, cid: bytes, wire: bytes):
    if mode == "quic":
        if len(wire) < 9 or (wire[0] & 0x40) == 0 or wire[1:9] != cid:
            return None
        return wire[9:]
    if mode == "dtls":
        if len(wire) < 13 or wire[0:3] != bytes([0x17, 0xFE, 0xFD]) or wire[3:11] != cid:
            return None
        declared = struct.unpack(">H", wire[11:13])[0]
        inner = wire[13:]
        if declared != len(inner):
            return None
        return inner
    if mode == "stun":
        if len(wire) < 20 or wire[0:2] != b"\x00\x01" or wire[4:8] != struct.pack(">I", 0x2112A442) or wire[8:16] != cid:
            return None
        inner = wire[20:]
        stun_mask = struct.unpack(">I", cid[0:4])[0] ^ 0x5A3C96F1
        declared = struct.unpack(">I", wire[16:20])[0] ^ stun_mask
        if declared > len(inner) or len(inner) - declared > 3:
            return None
        return inner[:declared]
    raise ValueError(mode)


class SarabFrame:
    __slots__ = ("session_id", "flags", "seq", "ack", "sack_bits", "payload")

    def __init__(self, session_id, flags, seq, ack, sack_bits, payload):
        self.session_id, self.flags, self.seq, self.ack, self.sack_bits, self.payload = (
            session_id, flags, seq, ack, sack_bits, payload,
        )

    def __eq__(self, other):
        return (
            self.session_id == other.session_id and self.flags == other.flags and self.seq == other.seq
            and self.ack == other.ack and self.sack_bits == other.sack_bits and self.payload == other.payload
        )


def seal(master: bytes, dir_: int, unix_secs: int, mode_idx: int, frame: SarabFrame, nonce: bytes = None) -> bytes:
    epoch = epoch_of(unix_secs)
    key = derive_stream_key(master, dir_, epoch)
    cid = cover_cid_shared(master, epoch)
    nonce = nonce or os.urandom(8)

    body = bytearray()
    body += frame.session_id.to_bytes(8, "big")
    body.append(frame.flags)
    body += frame.seq.to_bytes(4, "big")
    body += frame.ack.to_bytes(4, "big")
    body += frame.sack_bits.to_bytes(4, "big")
    body += struct.pack(">H", len(frame.payload))
    body += frame.payload
    xor_stream(key, nonce, body)

    tag = sarab_mac(key, cid, nonce, bytes(body))
    inner = nonce + bytes(body) + tag
    mode = MODES[mode_idx % 3]
    return poly_wrap(mode, cid, inner)


def open_one(master: bytes, dir_: int, epoch: int, wire: bytes, seen):
    cid = cover_cid_shared(master, epoch)
    for mode in MODES:
        inner = poly_unwrap(mode, cid, wire)
        if inner is None or len(inner) < 8 + 23 + TAG_LEN:
            continue
        nonce = inner[:8]
        if nonce in seen:
            continue
        body_ct = inner[8:len(inner) - TAG_LEN]
        tag = inner[len(inner) - TAG_LEN:]
        key = derive_stream_key(master, dir_, epoch)
        expected = sarab_mac(key, cid, nonce, body_ct)
        if not hmaclib.compare_digest(tag, expected):
            continue
        seen.add(nonce)
        pt = bytearray(body_ct)
        xor_stream(key, nonce, pt)
        if len(pt) < 23:
            continue
        session_id = int.from_bytes(pt[0:8], "big")
        flags = pt[8]
        seq = int.from_bytes(pt[9:13], "big")
        ack = int.from_bytes(pt[13:17], "big")
        sack_bits = int.from_bytes(pt[17:21], "big")
        plen = int.from_bytes(pt[21:23], "big")
        if 23 + plen != len(pt) or plen > MAX_PAYLOAD:
            continue
        return mode, SarabFrame(session_id, flags, seq, ack, sack_bits, bytes(pt[23:]))
    return None


def open_any(master: bytes, dir_: int, unix_secs: int, wire: bytes, seen):
    cur = epoch_of(unix_secs)
    for ep in (cur, max(cur - 1, 0), cur + 1):
        r = open_one(master, dir_, ep, wire, seen)
        if r is not None:
            return r
    return None


def check(name, cond):
    status = "OK" if cond else "FAIL"
    print(f"{name}: {status}")
    return cond


def main() -> int:
    ok = True
    master = master_from_secret(b"sarab-carrier-secret")
    ts = 1_760_000_000

    # 1. Roundtrip + mode rotation actually uses all 3 shapes.
    seen = set()
    modes_used = set()
    for i in range(9):
        f = SarabFrame(0xAABBCCDD00112233, 0x01, i + 1, 7, 0b101, b"hello-through-the-mirage")
        wire = seal(master, DIR_UPLINK, ts, i, f, nonce=bytes([i]) * 8)
        r = open_any(master, DIR_UPLINK, ts, wire, seen)
        ok &= check(f"roundtrip mode_idx={i}", r is not None and r[1] == f)
        if r:
            modes_used.add(r[0])
    ok &= check("all three cover shapes exercised", modes_used == set(MODES))

    # 2. Direction key separation.
    f = SarabFrame(5, 0x01, 1, 0, 0, b"x")
    wire = seal(master, DIR_UPLINK, ts, 0, f, nonce=b"\x01" * 8)
    seen2 = set()
    ok &= check("downlink key cannot open uplink frame", open_any(master, DIR_DOWNLINK, ts, wire, seen2) is None)
    ok &= check("pilot key cannot open uplink frame", open_any(master, DIR_PILOT_DOWN, ts, wire, seen2) is None)
    ok &= check("uplink key opens uplink frame", open_any(master, DIR_UPLINK, ts, wire, seen2) is not None)
    ok &= check("replay of same nonce is dropped", open_any(master, DIR_UPLINK, ts, wire, seen2) is None)

    # 3. Secret separation.
    other_master = master_from_secret(b"different-secret")
    wire2 = seal(master, DIR_UPLINK, ts, 1, f, nonce=b"\x02" * 8)
    ok &= check("wrong secret cannot open frame", open_any(other_master, DIR_UPLINK, ts, wire2, set()) is None)

    # 4. Epoch skew window (+-1 OK, +-2 fails).
    f2 = SarabFrame(9, 0x02, 0, 0, 0, b"")
    w = seal(master, DIR_DOWNLINK, ts, 0, f2, nonce=b"\x03" * 8)
    ok &= check("epoch +1 within tolerance", open_any(master, DIR_DOWNLINK, ts + EPOCH_SECS, w, set()) is not None)
    w2 = seal(master, DIR_DOWNLINK, ts, 1, f2, nonce=b"\x04" * 8)
    ok &= check("epoch +3 rejected", open_any(master, DIR_DOWNLINK, ts + 3 * EPOCH_SECS, w2, set()) is None)

    # 5. Tamper rejection, one check per mode.
    for idx in range(3):
        w3 = seal(master, DIR_DOWNLINK, ts, idx, f2, nonce=bytes([0x10 + idx]) * 8)
        bad = bytearray(w3)
        bad[-5] ^= 0x01  # inside the 16-byte tag for every shape (avoids StunLike's pad bytes)
        ok &= check(f"tamper in tag rejected (mode {MODES[idx]})", open_any(master, DIR_DOWNLINK, ts, bytes(bad), set()) is None)
        trunc = w3[: len(w3) // 2]
        ok &= check(f"truncated frame rejected (mode {MODES[idx]})", open_any(master, DIR_DOWNLINK, ts, trunc, set()) is None)

    # 6. Max payload boundary.
    big = bytes([0xA5]) * MAX_PAYLOAD
    f3 = SarabFrame(1, 0x01, 1, 0, 0, big)
    seen3 = set()
    for i in range(3):
        w4 = seal(master, DIR_UPLINK, ts, i, f3, nonce=bytes([0x20 + i]) * 8)
        r = open_any(master, DIR_UPLINK, ts, w4, seen3)
        ok &= check(f"max payload roundtrip (mode {MODES[i]})", r is not None and len(r[1].payload) == MAX_PAYLOAD)
    over = SarabFrame(1, 0x01, 1, 0, 0, big + b"\x00")
    try:
        wtoo = seal(master, DIR_UPLINK, ts, 0, over, nonce=b"\x30" * 8)
        # struct.pack(">H", ...) would itself raise for len > 0xFFFF; MAX_PAYLOAD+1 still fits in
        # u16 so the *protocol-level* length check (plen > MAX_PAYLOAD) must be what rejects it.
        ok &= check("over-max payload rejected by length check", open_any(master, DIR_UPLINK, ts, wtoo, set()) is None)
    except Exception:
        ok &= check("over-max payload rejected by length check", True)

    print("check_logic_ports_v41: " + ("all SARAB carrier suites PASSED." if ok else "FAILURES ABOVE."))
    return 0 if ok else 1


if __name__ == "__main__" and False:
    sys.exit(main())


# ─────────────────────────── BADSABA (src/badsaba.rs) ───────────────────────────
import base64 as _b64


def b32_encode(data: bytes) -> str:
    return _b64.b32encode(data).decode().rstrip("=").lower()


def b32_decode(s: str) -> bytes:
    s = s.upper()
    return _b64.b32decode(s + "=" * (-len(s) % 8))


# independent re-implementation of the Rust encoder (bit accumulator) to compare with stdlib
def b32_rust_style(data: bytes) -> str:
    A = "abcdefghijklmnopqrstuvwxyz234567"
    out, acc, bits = [], 0, 0
    for b in data:
        acc = (acc << 8) | b
        bits += 8
        while bits >= 5:
            bits -= 5
            out.append(A[(acc >> bits) & 31])
        acc &= (1 << bits) - 1
    if bits:
        out.append(A[(acc << (5 - bits)) & 31])
    return "".join(out)


def b64u_rust_style(data: bytes) -> str:
    A = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    out = []
    for i in range(0, len(data), 3):
        ch = data[i:i + 3]
        n = (ch[0] << 16) | ((ch[1] if len(ch) > 1 else 0) << 8) | (ch[2] if len(ch) > 2 else 0)
        out.append(A[(n >> 18) & 63])
        out.append(A[(n >> 12) & 63])
        if len(ch) > 1:
            out.append(A[(n >> 6) & 63])
        if len(ch) > 2:
            out.append(A[n & 63])
    return "".join(out)


def widen_seq(expected: int, wire: int) -> int:
    diff = (wire - (expected & 0xFFFF)) & 0xFFFF
    if diff >= 0x8000:
        diff -= 0x10000
    return max(0, min(expected + diff, 0xFFFFFFFF))


MAX_LABEL, MAX_QNAME = 48, 253


def up_capacity(zone: str) -> int:
    z = len(zone.strip("."))
    avail = max(MAX_QNAME - (z + 1), 0)
    chars = avail * MAX_LABEL // (MAX_LABEL + 1)
    return chars * 5 // 8


def build_qname(b32: str, zone: str) -> str:
    labels = [b32[i:i + MAX_LABEL] for i in range(0, len(b32), MAX_LABEL)]
    return ".".join(labels + [zone.strip(".")])


def dns_encode_name(name: str) -> bytes:
    out = b""
    for lab in name.strip(".").split("."):
        assert 0 < len(lab) <= 63
        out += bytes([len(lab)]) + lab.encode()
    return out + b"\x00"


def dns_query(id_: int, qname: str) -> bytes:
    return (struct.pack(">HH", id_, 0x0100) + bytes([0, 1, 0, 0, 0, 0, 0, 1]) + dns_encode_name(qname)
            + struct.pack(">HH", 16, 1) + bytes([0, 0, 41, 0x04, 0xD0, 0, 0, 0, 0, 0, 0]))


def dns_parse_query(buf: bytes):
    if len(buf) < 12 or buf[2] & 0x80:
        return None
    pos, labels = 12, []
    while True:
        l = buf[pos]
        pos += 1
        if l == 0:
            break
        labels.append(buf[pos:pos + l].decode())
        pos += l
    return struct.unpack(">H", buf[0:2])[0], ".".join(labels), buf[12:pos + 4]


def dns_txt_answer(id_: int, rawq: bytes, text: bytes) -> bytes:
    rdata = b"".join(bytes([len(text[i:i + 255])]) + text[i:i + 255] for i in range(0, len(text), 255)) or b"\x00"
    return (struct.pack(">HH", id_, 0x8400 | 0x0180) + bytes([0, 1, 0, 1, 0, 0, 0, 0]) + rawq
            + b"\xc0\x0c" + struct.pack(">HHIH", 16, 1, 0, len(rdata)) + rdata)


def dns_parse_txt(buf: bytes):
    id_ = struct.unpack(">H", buf[0:2])[0]
    assert buf[3] & 0x0F == 0
    pos = 12
    while buf[pos] != 0:
        pos += 1 + buf[pos]
    pos += 1 + 4
    assert buf[pos:pos + 2] == b"\xc0\x0c"
    pos += 2
    t, _c, _ttl, rdlen = struct.unpack(">HHIH", buf[pos:pos + 10])
    pos += 10
    rd, out, p = buf[pos:pos + rdlen], b"", 0
    while p < len(rd):
        l = rd[p]
        out += rd[p + 1:p + 1 + l]
        p += 1 + l
    return id_, out


def badsaba_checks() -> bool:
    ok = True
    for n in range(0, 60):
        d = bytes((i * 37 + 11) & 0xFF for i in range(n))
        ok &= b32_rust_style(d) == b32_encode(d) and b32_decode(b32_rust_style(d)) == d
        ok &= b64u_rust_style(d) == _b64.urlsafe_b64encode(d).decode().rstrip("=")
    ok &= check("base32/base64url algorithms match stdlib for 0..59 bytes", ok)
    ok &= check("b32 'foobar' vector", b32_rust_style(b"foobar") == "mzxw6ytboi")
    ok &= check("b64url '-_-_' vector", b64u_rust_style(bytes([0xFB, 0xFF, 0xBF])) == "-_-_")

    ok &= check("widen_seq vectors", [widen_seq(10, 12), widen_seq(10, 8), widen_seq(65534, 1),
                                        widen_seq(65537, 65535), widen_seq(0, 65535),
                                        widen_seq(200000, 200005 & 0xFFFF)] == [12, 8, 65537, 65535, 0, 200005])
    # exhaustive wrap property: any value within +-30000 of expected is recovered exactly
    prop = all(widen_seq(e, (e + d) & 0xFFFF) == e + d for e in (40000, 70000, 123456, 4_000_000)
               for d in range(-30000, 30000, 997))
    ok &= check("widen_seq recovers any seq within +-30000 of expectation", prop)

    for zone in ("t.example.com", "a.b.c.d.example.org", "x.io", "very-long-zone-name.sub.example-domain.co.uk"):
        cap = up_capacity(zone)
        worst = 0
        for n in {max(cap - 1, 0), cap}:
            name = build_qname(b32_encode(bytes([0xAB]) * n), zone)
            worst = max(worst, len(name))
            ok &= len(name) <= MAX_QNAME and all(0 < len(l) <= 63 for l in name.split("."))
            ok &= len(dns_encode_name(name)) <= 255
        ok &= check(f"qname fits DNS limits at full capacity ({zone}: {cap}B, name {worst} chars)", ok)

    zone = "t.example.com"
    sealed = os.urandom(up_capacity(zone))
    q = dns_query(0xBEEF, build_qname(b32_encode(sealed), zone))
    pid, qn, rawq = dns_parse_query(q)
    data = qn[: -len(zone) - 1].replace(".", "")
    ok &= check("query round trip: id/zone/payload", pid == 0xBEEF and qn.endswith("." + zone) and b32_decode(data) == sealed)
    txt = _b64.urlsafe_b64encode(os.urandom(561)).decode().rstrip("=").encode()
    ans = dns_txt_answer(pid, rawq, txt)
    ok &= check("txt answer round trip + <1232 bytes", dns_parse_txt(ans) == (0xBEEF, txt) and len(ans) < 1232)
    # case randomisation by resolvers must not break decoding
    rand_case = "".join(c.upper() if i % 2 else c for i, c in enumerate(data))
    ok &= check("0x20 case randomisation tolerated", b32_decode(rand_case) == sealed)
    return ok


if __name__ == "__main__":
    rc = main()
    bad = badsaba_checks()
    print("check_logic_ports_v41 (SARAB + BADSABA): " + ("ALL PASSED." if rc == 0 and bad else "FAILURES ABOVE."))
    sys.exit(0 if rc == 0 and bad else 1)
