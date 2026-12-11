//! Peyvand `peyvand-gost-relay-*` transports backed by `peyvand-gost`.
//!
//! Each dial spawns a short-lived `peyvand-gost` client (rendered config) that
//! opens a local TCP forwarder; the local TCP connection is wrapped in a stream
//! that tears down the child process + temp config on close/drop. Peyvand Noise
//! runs *inside* the relayed stream; Gost relays opaque bytes. No orphaned
//! processes; no locks across `.await`; bounded readiness checks.

use crate::gost_engine::{render_relay_client, GostClientRender, GostProto, PEYVAND_GOST_RELAY_TRANSPORTS};
use crate::util::{rand_bytes, BoxRw};
use anyhow::{bail, Context, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::{Child, Command};
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

type HmacSha256 = Hmac<Sha256>;

pub fn scheme_of(addr: &str) -> Option<&'static str> {
    let scheme = addr.split("://").next()?;
    PEYVAND_GOST_RELAY_TRANSPORTS.iter().copied().find(|t| *t == scheme)
}

fn find_binary() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("PEYVAND_GOST_BIN_PATH") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Ok(p);
        }
    }
    // PATH search
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(crate::gost_engine::PEYVAND_GOST_BIN);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    let cand = PathBuf::from(format!("/usr/local/bin/{}", crate::gost_engine::PEYVAND_GOST_BIN));
    if cand.is_file() {
        return Ok(cand);
    }
    bail!(
        "peyvand-gost binary not found; install it (scripts/peyvand-gost-install.sh install) or set PEYVAND_GOST_BIN_PATH"
    )
}

fn derive_token(secret: &[u8]) -> String {
    if let Ok(t) = std::env::var("PEYVAND_GOST_TOKEN") {
        if !t.is_empty() {
            return t;
        }
    }
    let mut m = <HmacSha256 as Mac>::new_from_slice(secret).expect("hmac any key");
    m.update(b"peyvand/peyvand-gost-relay/token/v1");
    let bytes = m.finalize().into_bytes();
    let mut s = String::with_capacity(32);
    for b in &bytes[..16] {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for kv in query.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

pub async fn connect(addr: &str, secret: &[u8], connect_timeout: Duration) -> Result<BoxRw> {
    let scheme = scheme_of(addr).ok_or_else(|| anyhow::anyhow!("unknown peyvand-gost-relay scheme"))?;
    let clean = addr.split_once("://").map(|(_, r)| r).unwrap_or(addr);
    let (remote_relay_addr, query) = match clean.split_once('?') {
        Some((h, q)) => (h.to_string(), q),
        None => (clean.to_string(), ""),
    };
    if remote_relay_addr.is_empty() {
        bail!("peyvand-gost-relay: empty relay address");
    }
    let target_addr = query_param(query, "target").unwrap_or(&remote_relay_addr).to_string();
    let cover_host = query_param(query, "sni").or_else(|| query_param(query, "host")).map(|s| s.to_string());

    // Find a free local port.
    let local_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").context("peyvand-gost-relay: bind local scratch")?;
        l.local_addr()?.port()
    };
    let local_addr = format!("127.0.0.1:{local_port}");

    let token = derive_token(secret);
    let rendered = render_relay_client(&GostClientRender {
        transport: scheme.to_string(),
        local_addr: local_addr.clone(),
        remote_relay_addr,
        relay_username: "peyvand".into(),
        relay_password: token,
        target_addr,
        proto: GostProto::Tcp,
        extra_hops: vec![],
        cover_host,
        kcp_turbo: true,
    })?;

    let tmp_dir = std::env::temp_dir().join(format!(
        "peyvand-gost-{:016x}",
        u64::from_be_bytes(rand_bytes::<8>())
    ));
    std::fs::create_dir_all(&tmp_dir).context("peyvand-gost: create temp dir")?;
    let config_path = tmp_dir.join("client.yaml");
    std::fs::write(&config_path, rendered).context("peyvand-gost: write rendered config")?;

    let bin = find_binary()?;
    let child = Command::new(bin)
        .arg("-C")
        .arg(&config_path)
        .spawn()
        .context("peyvand-gost: spawn")?;

    // Readiness check: wait for local listener; drop test connection.
    let ready_deadline = std::time::Instant::now() + connect_timeout;
    let mut ready = false;
    while std::time::Instant::now() < ready_deadline {
        match tokio::time::timeout(Duration::from_millis(250), TcpStream::connect(&local_addr)).await {
            Ok(Ok(_test)) => {
                ready = true;
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    if !ready {
        // kill child + clean temp, then error
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&tmp_dir);
        bail!("peyvand-gost: local forwarder not ready");
    }

    let inner = match tokio::time::timeout(connect_timeout, crate::util::connect_race(&local_addr, Duration::from_millis(250)))
        .await
        .context("peyvand-gost: connect timeout")?
    {
        Ok(s) => s,
        Err(e) => {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err(e).context("peyvand-gost: connect local forwarder");
        }
    };
    crate::link::tune(&inner);

    Ok(Box::new(GostRelayStream { inner, child: Some(child), tmp_dir }))
}

/// Stream wrapper tearing down the `peyvand-gost` child + temp config on drop.
pub struct GostRelayStream {
    inner: TcpStream,
    child: Option<Child>,
    tmp_dir: PathBuf,
}

impl AsyncRead for GostRelayStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for GostRelayStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>, bufs: &[std::io::IoSlice<'_>]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

impl Drop for GostRelayStream {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

/// `Transport` impl wiring for `peyvand-gost-relay-*://`.
pub struct GostRelayTransport {
    pub scheme: &'static str,
    pub auth_key: Vec<u8>,
    pub connect_timeout: Duration,
}

impl crate::transport::Transport for GostRelayTransport {
    fn name(&self) -> &'static str {
        self.scheme
    }
    fn dial<'a>(&'a self, addr: &'a str) -> Pin<Box<dyn Future<Output = Result<BoxRw>> + Send + 'a>> {
        Box::pin(async move { connect(addr, &self.auth_key, self.connect_timeout).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_detection_and_token_derivation() {
        assert_eq!(scheme_of("peyvand-gost-relay-tls://1.2.3.4:443"), Some("peyvand-gost-relay-tls"));
        assert_eq!(scheme_of("peyvand-gost-relay-kcp://1.2.3.4:443"), Some("peyvand-gost-relay-kcp"));
        assert!(scheme_of("tcp://1.2.3.4").is_none());
        assert!(scheme_of("sadaf://1.2.3.4").is_none());
        let a = derive_token(b"secret-a");
        let b = derive_token(b"secret-b");
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        // query parsing
        assert_eq!(query_param("target=x&sni=y", "target"), Some("x"));
        assert_eq!(query_param("target=x&sni=y", "sni"), Some("y"));
        assert!(query_param("target=x", "nope").is_none());
    }
}
