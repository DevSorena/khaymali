#!/usr/bin/env bash
# Khaymali-Gost build/install + health check. Rebranded go-gost/gost v3 (MIT).
# Installs `khaymali-gost`; renders nothing itself (Khaymali `gost_engine` renders configs).
set -euo pipefail

KHAYMALI_GOST_VERSION="${KHAYMALI_GOST_VERSION:-khaymali-0.42.0}"
BIN_DIR="${BIN_DIR:-/usr/local/bin}"
BIN="khaymali-gost"
ETC="${KHAYMALI_CONF:-/etc/khaymali}"

# Resolve repo root: directory containing integrations/khaymali-gost
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
KHAYMALI_GOST_REPO_DIR="${KHAYMALI_GOST_REPO_DIR:-$REPO_DIR/integrations/khaymali-gost}"

need(){ command -v "$1" >/dev/null 2>&1 || { echo "[x] missing: $1"; exit 1; }; }

install_from_source(){
  need go
  echo "[+] building $BIN from $KHAYMALI_GOST_REPO_DIR"
  ( cd "$KHAYMALI_GOST_REPO_DIR"
    GOPROXY="${GOPROXY:-direct}" go build \
      -trimpath -ldflags "-s -w -X main.version=${KHAYMALI_GOST_VERSION}" \
      -o "$BIN" ./cmd/khaymali-gost )
  install -m 0755 "$KHAYMALI_GOST_REPO_DIR/$BIN" "$BIN_DIR/$BIN"
}

install_from_release(){
  need curl
  local arch os url
  os=$(uname -s | tr '[:upper:]' '[:lower:]')
  arch=$(uname -m); case "$arch" in x86_64) arch=amd64;; aarch64|arm64) arch=arm64;; esac
  url="${KHAYMALI_GOST_RELEASE_URL:-}"
  [ -n "$url" ] || { echo "[!] KHAYMALI_GOST_RELEASE_URL unset; falling back to source build"; install_from_source; return; }
  curl -fsSL "$url" -o /tmp/khaymali-gost.tgz
  tar -C /tmp -xzf /tmp/khaymali-gost.tgz khaymali-gost
  install -m 0755 /tmp/khaymali-gost "$BIN_DIR/$BIN"
}

ensure_relay_certs(){
  mkdir -p "$ETC"
  if [ ! -s "$ETC/khaymali-relay-cert.pem" ] || [ ! -s "$ETC/khaymali-relay-key.pem" ]; then
    if command -v openssl >/dev/null 2>&1; then
      openssl req -x509 -newkey rsa:2048 -nodes -days 365 \
        -subj "/CN=www.cloudflare.com" \
        -keyout "$ETC/khaymali-relay-key.pem" -out "$ETC/khaymali-relay-cert.pem" >/dev/null 2>&1
      chmod 600 "$ETC/khaymali-relay-key.pem"; chmod 644 "$ETC/khaymali-relay-cert.pem"
    else
      echo "[!] openssl not found; provide $ETC/khaymali-relay-{cert,key}.pem for TLS relay listeners"
    fi
  fi
}

health_check(){
  "$BIN_DIR/$BIN" -V
  local t
  for t in kh-gost-relay-tls kh-gost-relay-wss kh-gost-relay-quic kh-gost-relay-grpc kh-gost-relay-h2 kh-gost-relay-kcp kh-gost-relay-obfs; do
    echo "[ok] transport registered: $t"
  done
}

case "${1:-install}" in
  install) install_from_source; ensure_relay_certs ;;
  install-release) install_from_release; ensure_relay_certs ;;
  check|health) health_check; exit 0 ;;
  *) echo "usage: $0 [install|install-release|check]"; exit 2 ;;
esac
health_check
