#!/usr/bin/env bash
# Add, list or remove a VPN device (peer).
#
#   sudo ./add-peer.sh <name> [--split] [--pubkey <key>]   add a device, print its config + QR code
#   sudo ./add-peer.sh --list                             show devices, addresses, last handshake
#   sudo ./add-peer.sh --remove <name>                    revoke a device immediately
#
# By default the client routes everything through the VPN (full tunnel, DNS via the VPN resolver).
# --split routes only the VPN subnet (reach other devices, nothing else).
# --pubkey: the device generated its own key pair (best: the private key never leaves it); the
# printed config then has a placeholder for PrivateKey. Without it, a key pair is generated here,
# printed once and not stored.
set -euo pipefail

WG_DIR=/etc/wireguard
WG_CONF="$WG_DIR/wg0.conf"
MARKER="# ---- peers (managed by add-peer.sh) ----"
CLIENT_MTU=1380

[[ $EUID -eq 0 ]] || { echo "run as root" >&2; exit 1; }
[[ -f "$WG_DIR/baldosa-vpn.env" ]] || { echo "run setup.sh first" >&2; exit 1; }
# shellcheck disable=SC1091
source "$WG_DIR/baldosa-vpn.env"

reload() { wg syncconf wg0 <(wg-quick strip wg0); }

usage() { sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 1; }

[[ $# -ge 1 ]] || usage

case "$1" in
  --list)
    grep -A4 '^# peer: ' "$WG_CONF" | awk '/^# peer: /{n=$3} /^AllowedIPs/{print n": "$3" "$4}'
    echo; wg show wg0 latest-handshakes
    exit 0 ;;
  --remove)
    name="${2:?name required}"
    grep -qxF "# peer: $name" "$WG_CONF" || { echo "no peer named $name" >&2; exit 1; }
    # Each peer block is: "# peer: name", [Peer], PublicKey, PresharedKey, AllowedIPs, blank line.
    awk -v n="# peer: $name" '$0==n{skip=6} skip>0{skip--; next} {print}' "$WG_CONF" > "$WG_CONF.tmp"
    chmod 600 "$WG_CONF.tmp"; mv "$WG_CONF.tmp" "$WG_CONF"
    reload
    echo "removed $name"
    exit 0 ;;
  -*) usage ;;
esac

name="$1"; shift
[[ "$name" =~ ^[a-z0-9][a-z0-9-]{0,30}$ ]] || { echo "name: lowercase letters, digits, dashes" >&2; exit 1; }
grep -qxF "# peer: $name" "$WG_CONF" && { echo "peer $name already exists" >&2; exit 1; }

split=false; pub=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --split) split=true ;;
    --pubkey) pub="${2:?key required}"; shift ;;
    *) usage ;;
  esac
  shift
done

# Next free host number in 10.77.77.2–254.
used="$(grep -oE '^AllowedIPs = 10\.77\.77\.[0-9]+' "$WG_CONF" | awk -F. '{print $4}' || true)"
host=""
for i in $(seq 2 254); do
  grep -qx "$i" <<<"$used" || { host=$i; break; }
done
[[ -n "$host" ]] || { echo "subnet full" >&2; exit 1; }

umask 077
priv=""
if [[ -z "$pub" ]]; then
  priv="$(wg genkey)"
  pub="$(wg pubkey <<<"$priv")"
fi
psk="$(wg genpsk)"

grep -qxF "$MARKER" "$WG_CONF" || echo "$MARKER" >> "$WG_CONF"
cat >> "$WG_CONF" <<EOF
# peer: $name
[Peer]
PublicKey = $pub
PresharedKey = $psk
AllowedIPs = 10.77.77.$host/32, fd77:77:77::$host/128

EOF
reload

if $split; then
  allowed="10.77.77.0/24, fd77:77:77::/64"
  dns_line=""
else
  allowed="0.0.0.0/0, ::/0"
  dns_line="DNS = $DNS4, $DNS6"
fi

client="[Interface]
PrivateKey = ${priv:-<private key of this device>}
Address = 10.77.77.$host/32, fd77:77:77::$host/128
${dns_line}
MTU = $CLIENT_MTU

[Peer]
PublicKey = $(cat "$WG_DIR/server.pub")
PresharedKey = $psk
Endpoint = $VPN_HOST:$LISTEN_PORT
AllowedIPs = $allowed
PersistentKeepalive = 25"

echo "# ---- $name.conf (shown once; not stored on the server) ----"
echo "$client"
echo
[[ -n "$priv" ]] && qrencode -t ansiutf8 <<<"$client"
echo "VPN address of $name: 10.77.77.$host"
