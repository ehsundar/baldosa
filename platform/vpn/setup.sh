#!/usr/bin/env bash
# Install or update the WireGuard VPN (vpn.ehsandar.dev) on the Hetzner VM.
#
#   sudo ./setup.sh
#
# Idempotent: re-running re-renders the [Interface] section, sysctl and unbound config, and keeps
# the server key and every peer. Needs the files next to it (copy the whole platform/vpn/ directory).
set -euo pipefail

VPN_HOST="${VPN_HOST:-vpn.ehsandar.dev}"
LISTEN_PORT="${LISTEN_PORT:-51820}"
SUBNET4="10.77.77.0/24"
SUBNET6="fd77:77:77::/64"
ADDR4="10.77.77.1/24"
ADDR6="fd77:77:77::1/64"

HERE="$(cd "$(dirname "$0")" && pwd)"
WG_DIR=/etc/wireguard
WG_CONF="$WG_DIR/wg0.conf"
MARKER="# ---- peers (managed by add-peer.sh) ----"

[[ $EUID -eq 0 ]] || { echo "run as root (sudo $0)" >&2; exit 1; }

echo "==> packages"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq wireguard-tools unbound qrencode iptables >/dev/null

echo "==> sysctl"
install -m 644 "$HERE/sysctl.conf" /etc/sysctl.d/90-baldosa-vpn.conf
sysctl -q --system

WAN_IF="${WAN_IF:-$(ip -4 route show default | awk '{print $5; exit}')}"
[[ -n "$WAN_IF" ]] || { echo "cannot detect the public interface; set WAN_IF" >&2; exit 1; }
echo "    public interface: $WAN_IF"

echo "==> server key"
install -d -m 700 "$WG_DIR"
umask 077
if [[ ! -s "$WG_DIR/server.key" ]]; then
  wg genkey > "$WG_DIR/server.key"
  echo "    generated a new server key"
fi
wg pubkey < "$WG_DIR/server.key" > "$WG_DIR/server.pub"

# Settings add-peer.sh needs to write client configs.
cat > "$WG_DIR/baldosa-vpn.env" <<EOF
VPN_HOST=$VPN_HOST
LISTEN_PORT=$LISTEN_PORT
DNS4=${ADDR4%/*}
DNS6=${ADDR6%/*}
VPN_DOMAIN=vpn.internal
EOF

echo "==> $WG_CONF"
peers=""
if [[ -f "$WG_CONF" ]] && grep -qxF "$MARKER" "$WG_CONF"; then
  peers="$(sed -n "/^$MARKER\$/,\$p" "$WG_CONF" | tail -n +2)"
fi
tmp="$(mktemp "$WG_DIR/.wg0.XXXXXX")"
sed -e "s|@PRIVATE_KEY@|$(cat "$WG_DIR/server.key")|" \
    -e "s|@WAN_IF@|$WAN_IF|g" \
    -e "s|@LISTEN_PORT@|$LISTEN_PORT|g" \
    -e "s|@SUBNET4@|$SUBNET4|g" \
    -e "s|@SUBNET6@|$SUBNET6|g" \
    -e "s|@ADDR4@|$ADDR4|g" \
    -e "s|@ADDR6@|$ADDR6|g" \
    "$HERE/wg0.conf.template" > "$tmp"
[[ -n "$peers" ]] && printf '%s\n' "$peers" >> "$tmp"
chmod 600 "$tmp"
mv "$tmp" "$WG_CONF"

echo "==> unbound"
install -m 644 "$HERE/unbound.conf" /etc/unbound/unbound.conf.d/baldosa-vpn.conf
"$HERE/add-peer.sh" --sync-dns --no-reload
unbound-checkconf >/dev/null
systemctl enable -q unbound
systemctl restart unbound

if command -v ufw >/dev/null && ufw status | grep -q "^Status: active"; then
  echo "==> ufw"
  # The port itself, plus DNS and SSH to the VM from VPN devices only. Forwarding is allowed by the
  # PostUp rules in wg0.conf, which sit ahead of ufw's routed chains.
  ufw allow "$LISTEN_PORT/udp" comment 'wireguard' >/dev/null
  ufw allow in on wg0 to any port 53 comment 'vpn dns' >/dev/null
  ufw allow in on wg0 to any port 22 proto tcp comment 'vpn ssh' >/dev/null
fi

echo "==> wg-quick@wg0"
systemctl enable -q wg-quick@wg0
if systemctl is-active -q wg-quick@wg0; then
  # Restart (not syncconf) so changed PostUp rules apply; peers reconnect within seconds.
  systemctl restart wg-quick@wg0
else
  systemctl start wg-quick@wg0
fi

echo
echo "Server public key: $(cat "$WG_DIR/server.pub")"
echo "Listening on udp/$LISTEN_PORT. Add a device with: sudo $HERE/add-peer.sh <name>"
wg show wg0 | head -n 4
