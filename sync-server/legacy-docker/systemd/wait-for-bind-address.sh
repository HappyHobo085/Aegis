#!/usr/bin/env bash

set -uo pipefail

ADDR="${AEGIS_SYNC_BIND:-127.0.0.1}"
TIMEOUT="${AEGIS_SYNC_WAIT_TIMEOUT:-120}"

case "$ADDR" in
  0.0.0.0 | :: | '[::]' | localhost | 127.* | ::1 | '[::1]') exit 0 ;;
esac

BARE="${ADDR#[}"
BARE="${BARE%]}"

has_addr() {
  ip -o addr show 2>/dev/null | grep -qF -e "inet ${BARE}/" -e "inet6 ${BARE}/"
}

if has_addr; then
  echo "wait-for-bind-address: ${ADDR} is already present"
  exit 0
fi

echo "wait-for-bind-address: waiting up to ${TIMEOUT}s for ${ADDR} to appear on this host"
deadline=$((SECONDS + TIMEOUT))
while ((SECONDS < deadline)); do
  sleep 1
  if has_addr; then
    echo "wait-for-bind-address: ${ADDR} is present after $((SECONDS))s"
    exit 0
  fi
done

echo "wait-for-bind-address: TIMEOUT after ${TIMEOUT}s — ${ADDR} never appeared on this host." >&2
echo "  If this address is a Tailscale node address, the tailnet is not up yet or" >&2
echo "  the node is logged out. Check: systemctl status tailscaled; tailscale status." >&2
exit 1
