//! Pure-Rust RFC 8032 Ed25519 digital signatures (`src/ed25519.rs`).
//!
//! Zero external dependencies beyond `sha2::Sha512` (already in `Cargo.toml`), keeping
//! `cargo build --locked` intact while giving `bootstrap.rs` real asymmetric public-key
//! authentication (`kb2` bundles) so extracting a client binary can never forge exit lists.
//!
//! Field arithmetic uses radix-2^51 limbs over p = 2^255 - 19 and fixed-width 256-bit
//! reduction modulo the subgroup order L = 2^252 + 27742317777372353535851937790883648493.

use crate::util::rand_bytes;
use sha2::{Digest, Sha512};

const MASK51: u64 = (1u64 << 51) - 1;

/// Curve order L in little-endian u64 limbs.
const L_U64: [u64; 4] = [
    0x5812_631a_5cf5_d3ed,
    0x14de_f9de_a2f7_9cd6,
    0x0000_0000_0000_0000,
    0x1000_0000_0000_0000,
];

/// Field prime p = 2^255 - 19 in little-endian u64 limbs (for canonical y < p checks).
const P_U64: [u64; 4] = [
    0xffff_ffff_ffff_ffed,
    0xffff_ffff_ffff_ffff,
    0xffff_ffff_ffff_ffff,
    0x7fff_ffff_ffff_ffff,
];

/// 2*p in radix-2^51 limbs (added before subtraction to prevent underflow).
const P2_LIMBS: [u64; 5] = [
    0x000f_ffff_ffff_ffda,
    0x000f_ffff_ffff_fffe,
    0x000f_ffff_ffff_fffe,
    0x000f_ffff_ffff_fffe,
    0x000f_ffff_ffff_fffe,
];

type Fe = [u64; 5];

const FE_ZERO: Fe = [0, 0, 0, 0, 0];
const FE_ONE: Fe = [1, 0, 0, 0, 0];
const FE_D: Fe = [
    929_955_233_495_203,
    466_365_720_129_213,
    1_662_059_464_998_953,
    2_033_849_074_728_123,
    1_442_794_654_840_575,
];
const FE_D2: Fe = [
    1_859_910_466_990_425,
    932_731_440_258_426,
    1_072_319_116_312_658,
    1_815_898_335_770_999,
    633_789_495_995_903,
];
const FE_SQRT_M1: Fe = [
    1_718_705_420_411_056,
    234_908_883_556_509,
    2_233_514_472_574_048,
    2_117_202_627_021_982,
    765_476_049_583_133,
];
const BASE_X: Fe = [
    1_738_742_601_995_546,
    1_146_398_526_822_698,
    2_070_867_633_025_821,
    562_264_141_797_630,
    587_772_402_128_613,
];
const BASE_Y: Fe = [
    1_801_439_850_948_184,
    1_351_079_888_211_148,
    450_359_962_737_049,
    900_719_925_474_099,
    1_801_439_850_948_198,
];
const BASE_T: Fe = [
    1_841_354_044_333_475,
    16_398_895_984_059,
    755_974_180_946_558,
    900_171_276_175_154,
    1_821_297_809_914_039,
];

#[derive(Clone, Copy)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

const BASE_POINT: Point = Point {
    x: BASE_X,
    y: BASE_Y,
    z: FE_ONE,
    t: BASE_T,
};

const IDENTITY_POINT: Point = Point {
    x: FE_ZERO,
    y: FE_ONE,
    z: FE_ONE,
    t: FE_ZERO,
};

#[inline]
fn fe_carry_u128(mut t: [u128; 5]) -> Fe {
    for _ in 0..2 {
        let c = t[0] >> 51;
        t[1] += c;
        t[0] &= MASK51 as u128;
        let c = t[1] >> 51;
        t[2] += c;
        t[1] &= MASK51 as u128;
        let c = t[2] >> 51;
        t[3] += c;
        t[2] &= MASK51 as u128;
        let c = t[3] >> 51;
        t[4] += c;
        t[3] &= MASK51 as u128;
        let c = t[4] >> 51;
        t[0] += c * 19;
        t[4] &= MASK51 as u128;
    }
    [
        t[0] as u64,
        t[1] as u64,
        t[2] as u64,
        t[3] as u64,
        t[4] as u64,
    ]
}

#[inline]
fn fe_add(a: Fe, b: Fe) -> Fe {
    fe_carry_u128([
        a[0] as u128 + b[0] as u128,
        a[1] as u128 + b[1] as u128,
        a[2] as u128 + b[2] as u128,
        a[3] as u128 + b[3] as u128,
        a[4] as u128 + b[4] as u128,
    ])
}

#[inline]
fn fe_sub(a: Fe, b: Fe) -> Fe {
    fe_carry_u128([
        a[0] as u128 + P2_LIMBS[0] as u128 - b[0] as u128,
        a[1] as u128 + P2_LIMBS[1] as u128 - b[1] as u128,
        a[2] as u128 + P2_LIMBS[2] as u128 - b[2] as u128,
        a[3] as u128 + P2_LIMBS[3] as u128 - b[3] as u128,
        a[4] as u128 + P2_LIMBS[4] as u128 - b[4] as u128,
    ])
}

#[inline]
fn fe_mul(a: Fe, b: Fe) -> Fe {
    let a0 = a[0] as u128;
    let a1 = a[1] as u128;
    let a2 = a[2] as u128;
    let a3 = a[3] as u128;
    let a4 = a[4] as u128;

    let b0 = b[0] as u128;
    let b1 = b[1] as u128;
    let b2 = b[2] as u128;
    let b3 = b[3] as u128;
    let b4 = b[4] as u128;

    let b1_19 = b1 * 19;
    let b2_19 = b2 * 19;
    let b3_19 = b3 * 19;
    let b4_19 = b4 * 19;

    let t0 = a0 * b0 + a1 * b4_19 + a2 * b3_19 + a3 * b2_19 + a4 * b1_19;
    let t1 = a0 * b1 + a1 * b0 + a2 * b4_19 + a3 * b3_19 + a4 * b2_19;
    let t2 = a0 * b2 + a1 * b1 + a2 * b0 + a3 * b4_19 + a4 * b3_19;
    let t3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + a4 * b4_19;
    let t4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0;
    fe_carry_u128([t0, t1, t2, t3, t4])
}

#[inline]
fn fe_sq(a: Fe) -> Fe {
    fe_mul(a, a)
}

fn fe_pow2523(z: Fe) -> Fe {
    let mut t0 = fe_sq(z);
    let mut t1 = fe_sq(fe_sq(t0));
    t1 = fe_mul(z, t1);
    t0 = fe_mul(t0, t1);
    t0 = fe_sq(t0);
    t0 = fe_mul(t1, t0);
    t1 = t0;
    for _ in 0..5 {
        t1 = fe_sq(t1);
    }
    t0 = fe_mul(t1, t0);
    t1 = t0;
    for _ in 0..10 {
        t1 = fe_sq(t1);
    }
    t1 = fe_mul(t1, t0);
    let mut t2 = t1;
    for _ in 0..20 {
        t2 = fe_sq(t2);
    }
    t1 = fe_mul(t2, t1);
    for _ in 0..10 {
        t1 = fe_sq(t1);
    }
    t0 = fe_mul(t1, t0);
    t1 = t0;
    for _ in 0..50 {
        t1 = fe_sq(t1);
    }
    t1 = fe_mul(t1, t0);
    t2 = t1;
    for _ in 0..100 {
        t2 = fe_sq(t2);
    }
    t1 = fe_mul(t2, t1);
    for _ in 0..50 {
        t1 = fe_sq(t1);
    }
    t0 = fe_mul(t1, t0);
    t0 = fe_sq(fe_sq(t0));
    fe_mul(t0, z)
}

fn fe_inv(z: Fe) -> Fe {
    let mut t = fe_pow2523(z);
    t = fe_sq(fe_sq(fe_sq(t)));
    let z2 = fe_sq(z);
    let z3 = fe_mul(z2, z);
    fe_mul(t, z3)
}

fn fe_to_bytes(a: Fe) -> [u8; 32] {
    let mut h = fe_carry_u128([
        a[0] as u128,
        a[1] as u128,
        a[2] as u128,
        a[3] as u128,
        a[4] as u128,
    ]);
    let mut q = (h[0] + 19) >> 51;
    q = (h[1] + q) >> 51;
    q = (h[2] + q) >> 51;
    q = (h[3] + q) >> 51;
    q = (h[4] + q) >> 51;
    h[0] += 19 * q;
    h[1] += h[0] >> 51;
    h[0] &= MASK51;
    h[2] += h[1] >> 51;
    h[1] &= MASK51;
    h[3] += h[2] >> 51;
    h[2] &= MASK51;
    h[4] += h[3] >> 51;
    h[3] &= MASK51;
    h[4] &= MASK51;

    // Pack 5x51-bit limbs into 4x64-bit little-endian words
    let w0 = h[0] | (h[1] << 51);
    let w1 = (h[1] >> 13) | (h[2] << 38);
    let w2 = (h[2] >> 26) | (h[3] << 25);
    let w3 = (h[3] >> 39) | (h[4] << 12);
    let mut out = [0u8; 32];
    out[0..8].copy_from_slice(&w0.to_le_bytes());
    out[8..16].copy_from_slice(&w1.to_le_bytes());
    out[16..24].copy_from_slice(&w2.to_le_bytes());
    out[24..32].copy_from_slice(&w3.to_le_bytes());
    out
}

fn fe_from_bytes(b: &[u8; 32]) -> Fe {
    let w0 = u64::from_le_bytes(b[0..8].try_into().unwrap());
    let w1 = u64::from_le_bytes(b[8..16].try_into().unwrap());
    let w2 = u64::from_le_bytes(b[16..24].try_into().unwrap());
    let w3 = u64::from_le_bytes(b[24..32].try_into().unwrap()) & 0x7fff_ffff_ffff_ffff;
    [
        w0 & MASK51,
        ((w0 >> 51) | (w1 << 13)) & MASK51,
        ((w1 >> 38) | (w2 << 26)) & MASK51,
        ((w2 >> 25) | (w3 << 39)) & MASK51,
        (w3 >> 12) & MASK51,
    ]
}

fn pt_add(p: Point, q: Point) -> Point {
    let a = fe_mul(fe_sub(p.y, p.x), fe_sub(q.y, q.x));
    let b = fe_mul(fe_add(p.y, p.x), fe_add(q.y, q.x));
    let c = fe_mul(fe_mul(p.t, FE_D2), q.t);
    let d = fe_mul(fe_add(p.z, p.z), q.z);
    let e = fe_sub(b, a);
    let f = fe_sub(d, c);
    let g = fe_add(d, c);
    let h = fe_add(b, a);
    Point {
        x: fe_mul(e, f),
        y: fe_mul(g, h),
        z: fe_mul(f, g),
        t: fe_mul(e, h),
    }
}

fn pt_mul(pt: Point, scalar: &[u8; 32]) -> Point {
    let mut acc = IDENTITY_POINT;
    let mut cur = pt;
    for &byte in scalar.iter() {
        for bit in 0..8 {
            if ((byte >> bit) & 1) != 0 {
                acc = pt_add(acc, cur);
            }
            cur = pt_add(cur, cur);
        }
    }
    acc
}

fn pt_encode(pt: Point) -> [u8; 32] {
    let zi = fe_inv(pt.z);
    let x = fe_to_bytes(fe_mul(pt.x, zi));
    let mut y = fe_to_bytes(fe_mul(pt.y, zi));
    y[31] |= (x[0] & 1) << 7;
    y
}

fn u256_lt(a: &[u8; 32], bound: &[u64; 4]) -> bool {
    for i in (0..4).rev() {
        let w = u64::from_le_bytes(a[8 * i..8 * (i + 1)].try_into().unwrap());
        if w < bound[i] {
            return true;
        }
        if w > bound[i] {
            return false;
        }
    }
    false
}

fn pt_decode(b: &[u8; 32]) -> Option<Point> {
    let sign = (b[31] >> 7) & 1;
    let mut y_canon = *b;
    y_canon[31] &= 0x7f;
    if !u256_lt(&y_canon, &P_U64) {
        return None;
    }
    let y = fe_from_bytes(b);
    let y2 = fe_sq(y);
    let u = fe_sub(y2, FE_ONE);
    let v = fe_add(fe_mul(FE_D, y2), FE_ONE);
    let v3 = fe_mul(fe_sq(v), v);
    let v7 = fe_mul(fe_sq(v3), v);
    let mut x = fe_mul(fe_mul(u, v3), fe_pow2523(fe_mul(u, v7)));

    let vx2 = fe_to_bytes(fe_mul(v, fe_sq(x)));
    let ub = fe_to_bytes(u);
    if vx2 != ub {
        if vx2 == fe_to_bytes(fe_sub(FE_ZERO, u)) {
            x = fe_mul(x, FE_SQRT_M1);
        } else {
            return None;
        }
    }
    let xb = fe_to_bytes(x);
    if xb == [0u8; 32] && sign == 1 {
        return None;
    }
    if (xb[0] & 1) != sign {
        x = fe_sub(FE_ZERO, x);
    }
    Some(Point {
        x,
        y,
        z: FE_ONE,
        t: fe_mul(x, y),
    })
}

fn rem_ge_l(rem: &[u64; 5]) -> bool {
    if rem[4] != 0 {
        return true;
    }
    for i in (0..4).rev() {
        if rem[i] > L_U64[i] {
            return true;
        }
        if rem[i] < L_U64[i] {
            return false;
        }
    }
    true
}

fn rem_sub_l(rem: &mut [u64; 5]) {
    let mut borrow: u128 = 0;
    for i in 0..4 {
        let lhs = rem[i] as u128;
        let rhs = L_U64[i] as u128 + borrow;
        if lhs >= rhs {
            rem[i] = (lhs - rhs) as u64;
            borrow = 0;
        } else {
            rem[i] = ((1u128 << 64) + lhs - rhs) as u64;
            borrow = 1;
        }
    }
    rem[4] -= borrow as u64;
}

fn reduce_512_mod_l(b64: &[u8; 64]) -> [u8; 32] {
    let mut rem = [0u64; 5];
    for &byte in b64.iter().rev() {
        for bit in (0..8).rev() {
            let mut carry = ((byte >> bit) & 1) as u64;
            for limb in rem.iter_mut() {
                let next_carry = *limb >> 63;
                *limb = (*limb << 1) | carry;
                carry = next_carry;
            }
            if rem_ge_l(&rem) {
                rem_sub_l(&mut rem);
            }
        }
    }
    let mut out = [0u8; 32];
    for i in 0..4 {
        out[8 * i..8 * (i + 1)].copy_from_slice(&rem[i].to_le_bytes());
    }
    out
}

fn scalar_mul_add_mod_l(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let mut au = [0u64; 4];
    let mut bu = [0u64; 4];
    let mut acc = [0u64; 8];
    for i in 0..4 {
        au[i] = u64::from_le_bytes(a[8 * i..8 * (i + 1)].try_into().unwrap());
        bu[i] = u64::from_le_bytes(b[8 * i..8 * (i + 1)].try_into().unwrap());
        acc[i] = u64::from_le_bytes(c[8 * i..8 * (i + 1)].try_into().unwrap());
    }
    for i in 0..4 {
        let mut carry: u128 = 0;
        for j in 0..4 {
            let prod = (au[i] as u128) * (bu[j] as u128) + (acc[i + j] as u128) + carry;
            acc[i + j] = prod as u64;
            carry = prod >> 64;
        }
        let mut k = i + 4;
        while carry != 0 && k < 8 {
            let sum = (acc[k] as u128) + carry;
            acc[k] = sum as u64;
            carry = sum >> 64;
            k += 1;
        }
    }
    let mut b64 = [0u8; 64];
    for i in 0..8 {
        b64[8 * i..8 * (i + 1)].copy_from_slice(&acc[i].to_le_bytes());
    }
    reduce_512_mod_l(&b64)
}

fn hash512(parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// Generates a fresh 32-byte Ed25519 private seed and its 32-byte public key.
pub fn keygen() -> ([u8; 32], [u8; 32]) {
    let seed = rand_bytes::<32>();
    let pk = public_key(&seed);
    (seed, pk)
}

/// Derives the 32-byte Ed25519 public key from a 32-byte private seed (RFC 8032 §5.1.5).
pub fn public_key(seed: &[u8; 32]) -> [u8; 32] {
    let mut h = hash512(&[seed]);
    h[0] &= 248;
    h[31] &= 127;
    h[31] |= 64;
    let a: [u8; 32] = h[0..32].try_into().unwrap();
    pt_encode(pt_mul(BASE_POINT, &a))
}

/// Produces a deterministic 64-byte RFC 8032 Ed25519 signature.
pub fn sign(seed: &[u8; 32], msg: &[u8]) -> [u8; 64] {
    let mut h = hash512(&[seed]);
    h[0] &= 248;
    h[31] &= 127;
    h[31] |= 64;
    let a: [u8; 32] = h[0..32].try_into().unwrap();
    let prefix = &h[32..64];
    let pk = pt_encode(pt_mul(BASE_POINT, &a));

    let r_hash = hash512(&[prefix, msg]);
    let r = reduce_512_mod_l(&r_hash);
    let r_enc = pt_encode(pt_mul(BASE_POINT, &r));

    let k_hash = hash512(&[&r_enc, &pk, msg]);
    let k = reduce_512_mod_l(&k_hash);
    let s = scalar_mul_add_mod_l(&k, &a, &r);

    let mut sig = [0u8; 64];
    sig[0..32].copy_from_slice(&r_enc);
    sig[32..64].copy_from_slice(&s);
    sig
}

/// Verifies a 64-byte RFC 8032 Ed25519 signature against a 32-byte public key.
pub fn verify(pubkey: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    let Some(a_pt) = pt_decode(pubkey) else {
        return false;
    };
    let r_bytes: [u8; 32] = sig[0..32].try_into().unwrap();
    let s_bytes: [u8; 32] = sig[32..64].try_into().unwrap();
    let Some(r_pt) = pt_decode(&r_bytes) else {
        return false;
    };
    // Canonical S < L check (prevents signature malleability)
    if !u256_lt(&s_bytes, &L_U64) {
        return false;
    }
    let k_hash = hash512(&[&r_bytes, pubkey, msg]);
    let k = reduce_512_mod_l(&k_hash);
    let lhs = pt_encode(pt_mul(BASE_POINT, &s_bytes));
    let rhs = pt_encode(pt_add(r_pt, pt_mul(a_pt, &k)));
    crate::util::ct_eq(&lhs, &rhs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unhex;

    fn hex32(s: &str) -> [u8; 32] {
        unhex(s).unwrap().try_into().unwrap()
    }

    fn hex64(s: &str) -> [u8; 64] {
        unhex(s).unwrap().try_into().unwrap()
    }

    #[test]
    fn rfc8032_test_vectors_1_2_3() {
        let vectors: [(&str, &str, &[u8], &str); 3] = [
            (
                "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
                "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
                b"",
                "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
            ),
            (
                "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
                "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
                &[0x72],
                "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
            ),
            (
                "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
                "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
                &[0xaf, 0x82],
                "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
            ),
        ];

        for (sk_h, pk_h, msg, sig_h) in vectors {
            let sk = hex32(sk_h);
            let pk = hex32(pk_h);
            let expected_sig = hex64(sig_h);
            assert_eq!(public_key(&sk), pk);
            let sig = sign(&sk, msg);
            assert_eq!(sig, expected_sig);
            assert!(verify(&pk, msg, &sig));
            let mut tampered = sig;
            tampered[17] ^= 0x01;
            assert!(!verify(&pk, msg, &tampered));
            assert!(!verify(&pk, b"wrong-msg", &sig));
        }
    }

    #[test]
    fn keygen_roundtrip_and_non_canonical_s_rejected() {
        let (sk, pk) = keygen();
        let msg = b"kb2|1700000000|sbsx://1.2.3.4:4443";
        let mut sig = sign(&sk, msg);
        assert!(verify(&pk, msg, &sig));
        // Set S >= L (all 0xFF) -> must reject
        sig[32..64].fill(0xff);
        assert!(!verify(&pk, msg, &sig));
    }
}
