//! Anti-DPI first-flight evasion.
//!
//! Many national filters (Russian TSPU, Iranian DPI, parts of the GFW, Korean SNI filtering) match
//! the TLS `server_name` inside the very first TCP segment of a connection and do not reassemble
//! TCP. Sending the ClientHello as several small segments with tiny gaps makes that match fail while
//! every real TLS/camo server (which reads with `read_exact`) reassembles it transparently.
//!
//! Set `KHAYMALI_FRAGMENT=off` to disable (default: on).

use crate::util::rand_range;
use std::io;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

/// Upper bound on pieces so a fragmented hello still completes within ~50 ms.
const MAX_PIECES: usize = 10;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("KHAYMALI_FRAGMENT")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

/// Splits `len` bytes into randomized chunk sizes (always sums to `len`).
///
/// The first chunk is 5..=40 bytes: it always carries the complete 5-byte TLS record header (so
/// naive length-prefix readers stay happy) but stops well before the SNI, which sits >100 bytes in.
pub fn plan(len: usize) -> Vec<usize> {
    if len < 48 {
        return vec![len];
    }
    let first = rand_range(5, 40).min(len);
    let mut out = vec![first];
    let mut left = len - first;
    while left > 0 {
        let slots_left = MAX_PIECES.saturating_sub(out.len());
        let take = if slots_left <= 1 { left } else { rand_range(40, 160).min(left) };
        out.push(take);
        left -= take;
    }
    out
}

/// Upper bound on pieces for the `Deep` plan: 24 pieces with 1..8 ms gaps still finish in ~200 ms.
const MAX_DEEP_PIECES: usize = 24;

/// Prism's `Deep` arm: the 5-byte TLS record header alone, then 6..=24-byte pieces, so the SNI
/// itself straddles several segments. Always sums to `len`.
pub fn plan_deep(len: usize) -> Vec<usize> {
    if len < 48 {
        return vec![len];
    }
    let mut out = vec![5usize];
    let mut left = len - 5;
    while left > 0 {
        let slots_left = MAX_DEEP_PIECES.saturating_sub(out.len());
        let take = if slots_left <= 1 { left } else { rand_range(6, 24).min(left) };
        out.push(take);
        left -= take;
    }
    out
}

/// Writes `data` as separate TCP segments of the given sizes (`TCP_NODELAY` + 1..=8 ms gaps).
/// `sizes` must sum to `data.len()`.
pub async fn write_planned(tcp: &mut TcpStream, data: &[u8], sizes: Vec<usize>) -> io::Result<()> {
    let _ = tcp.set_nodelay(true);
    let last = sizes.len().saturating_sub(1);
    let mut off = 0usize;
    for (i, n) in sizes.into_iter().enumerate() {
        let end = (off + n).min(data.len());
        tcp.write_all(&data[off..end]).await?;
        tcp.flush().await?;
        off = end;
        if i != last {
            tokio::time::sleep(Duration::from_millis(rand_range(1, 8) as u64)).await;
        }
    }
    if off < data.len() {
        tcp.write_all(&data[off..]).await?;
        tcp.flush().await?;
    }
    Ok(())
}

/// Writes `data` as separate TCP segments (`TCP_NODELAY` + 1..=8 ms gaps between them).
pub async fn write_fragmented(tcp: &mut TcpStream, data: &[u8]) -> io::Result<()> {
    let sizes = plan(data.len());
    write_planned(tcp, data, sizes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_plan_sums_to_len_starts_with_the_record_header_and_is_bounded() {
        for len in [0usize, 1, 47, 48, 49, 200, 517, 1400, 16384] {
            for _ in 0..50 {
                let p = plan_deep(len);
                assert_eq!(p.iter().sum::<usize>(), len, "len {len}");
                assert!(p.len() <= MAX_DEEP_PIECES, "len {len}: {} pieces", p.len());
                if len >= 48 {
                    assert_eq!(p[0], 5);
                    assert!(p.iter().skip(1).all(|&n| n >= 1));
                }
            }
        }
    }

    #[test]
    fn plan_always_sums_to_len_and_respects_bounds() {
        for len in [0usize, 1, 47, 48, 49, 200, 517, 1400, 16384] {
            for _ in 0..50 {
                let p = plan(len);
                assert_eq!(p.iter().sum::<usize>(), len, "len {len}");
                assert!(p.len() <= MAX_PIECES, "too many pieces for {len}: {}", p.len());
                assert!(p.iter().all(|&n| n > 0) || len == 0);
                if len >= 48 {
                    assert!((5..=40).contains(&p[0]), "first piece {} out of range", p[0]);
                }
            }
        }
    }
}
