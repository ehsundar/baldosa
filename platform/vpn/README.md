# Personal VPN · `vpn.ehsandar.dev`

A WireGuard VPN on the Baldosa Hetzner VM, for the owner's own devices. It is **not** part of the
Baldosa product. Decision and trade-offs: [ADR-0014](../../docs/adr/0014-wireguard-vpn-on-the-vm.md).

What it gives you:

- **An encrypted path off untrusted networks** (office, home ISP, cafés). Everything leaves through the VM.
- **DNS that cannot be spoofed locally.** Clients query a private, DNSSEC-validating `unbound` on the VM
  (`10.77.77.1`); it forwards upstream over DNS-over-TLS (Quad9, Cloudflare).
- **A private network between your devices.** Every device gets a fixed address and can reach the others
  (e.g. the phone, or anything on the VPN, can SSH into the laptop at `10.77.77.2`), whatever network each is on.

## Layout

| Item | Value |
|---|---|
| Endpoint | `vpn.ehsandar.dev:51820` **UDP** (WireGuard's standard port; UDP 443 on this VM is already taken by another service's HTTP/3) |
| VPN subnet | `10.77.77.0/24`, `fd77:77:77::/64` (chosen to avoid common home, office and Docker ranges) |
| Server | `10.77.77.1` / `fd77:77:77::1` — also the DNS resolver |
| Devices | `.2` onwards, allocated by `add-peer.sh` in order (`.2` laptop, `.3` phone) |
| Names | `<device>.vpn.internal` (e.g. `laptop.vpn.internal`), `server.vpn.internal` for the VM, `db.vpn.internal` for its PostgreSQL (IPv4 only); reverse lookups too |
| Crypto | WireGuard (Curve25519, ChaCha20-Poly1305) + a per-device pre-shared key (extra, post-quantum layer) |
| Client MTU | 1380 (safe on mobile, PPPoE and tunnelled office networks); the server clamps TCP MSS |

Files here:

| File | Installed as | Purpose |
|---|---|---|
| [`setup.sh`](setup.sh) | — | Installs and (re)configures everything on the VM; idempotent; keeps keys and peers |
| [`add-peer.sh`](add-peer.sh) | — | Add / list / remove devices; prints the client config and a QR code |
| [`wg0.conf.template`](wg0.conf.template) | `/etc/wireguard/wg0.conf` | Server interface, forwarding and NAT rules |
| [`unbound.conf`](unbound.conf) | `/etc/unbound/unbound.conf.d/baldosa-vpn.conf` | Resolver, VPN-only; serves the `vpn.internal` zone |
| (generated) | `/etc/unbound/baldosa-vpn-hosts.conf` | Device names, rewritten by `add-peer.sh` from the peer list on every add / remove |
| [`sysctl.conf`](sysctl.conf) | `/etc/sysctl.d/90-baldosa-vpn.conf` | IP forwarding (IPv4 + IPv6) |

**No keys are in Git.** The server key lives only in `/etc/wireguard/server.key` (mode 600) on the VM;
device private keys live only on the devices.

## 1. One-time setup [human]

1. **DNS (Cloudflare):** add `A vpn → <VM IPv4>` and `AAAA vpn → <VM IPv6>`, **DNS only (grey cloud)**.
   Cloudflare's proxy cannot carry WireGuard's UDP, so this record must not be proxied.
2. **Hetzner Cloud Firewall** (if one is attached): add an inbound rule **UDP 51820** from anywhere (IPv4 +
   IPv6). The host firewall (`ufw`) is opened by `setup.sh`: UDP 51820 from anywhere, and DNS + SSH from `wg0` only.
3. **On the VM**, from a checkout or a copy of this directory:
   ```bash
   scp -r platform/vpn deploy@<vm>:/tmp/vpn
   ssh deploy@<vm> 'sudo /tmp/vpn/setup.sh'
   ```
   It installs `wireguard-tools`, `unbound`, `qrencode`, turns on forwarding, generates the server key
   (once), writes `wg0.conf`, and enables `wg-quick@wg0` and `unbound` at boot. Keep the directory
   (e.g. `sudo mv /tmp/vpn /opt/vpn`) so `add-peer.sh` is at hand. Re-run `setup.sh` after changing any file here.
4. Back up `/etc/wireguard/server.key` to the password manager. If the VM is rebuilt, restoring it (and
   `wg0.conf`) means no device has to be reconfigured.

## 2. Adding devices

**Laptop (macOS).** Install *WireGuard* from the Mac App Store. Best practice is to let the device make its
own key: in the app, *Add Empty Tunnel…* shows a public key; then on the VM:

```bash
sudo /opt/vpn/add-peer.sh laptop --pubkey '<public key from the app>'
```

In the app, keep its own `PrivateKey` line and paste the rest of the printed config around it (drop the
placeholder `PrivateKey` line). Then in the tunnel settings:

- **On-demand:** tick Wi-Fi and Ethernet, so the VPN is up whenever you are on a network.
- **Exclude private IPs:** tick it if you need printers / NAS on the home LAN; leave it off at the office.
- macOS: *System Settings → General → Sharing → Remote Login* on, so you can SSH in over the VPN.
  `PersistentKeepalive = 25` keeps the laptop reachable behind home NAT.

**Phone (iOS / Android).** Install *WireGuard*, then on the VM:

```bash
sudo /opt/vpn/add-peer.sh phone
```

Scan the QR code from the app (*+ → Create from QR code*). The private key is generated on the VM, shown
once and not stored. Turn on *On-demand* for Wi-Fi and cellular.

**Only reaching other devices, not routing all traffic:** add `--split`.

## 3. Device names

While on the VPN, every device is `<name>.vpn.internal`; the name is the one given to `add-peer.sh`.
The `.internal` top-level domain is reserved for private use, so it never clashes with a real domain, and
the zone is answered only by the VPN resolver (unknown names are NXDOMAIN, never sent upstream).

- Client configs list `vpn.internal` as a **search domain** (`DNS = 10.77.77.1, fd77:77:77::1, vpn.internal`),
  so short names work: `ssh laptop`, `ping phone`. Configs made before this was added: append
  `, vpn.internal` to the `DNS` line.
- The VM resolves the zone too (`wg0` gets `~vpn.internal` routing in `systemd-resolved`), so jumping
  through it by name works: `ssh -J root@vpn.ehsandar.dev <user>@laptop.vpn.internal`.
- `--split` devices keep their own DNS, so the names don't resolve there; use the IPs.

## 4. Checks

```bash
# on the VM
sudo /opt/vpn/add-peer.sh --list          # devices, addresses, last handshake
sudo wg show wg0                           # transfer counters per peer
# on a connected device
curl -4 https://ifconfig.me ; curl -6 https://ifconfig.me   # both show the VM's addresses
dig +short laptop.vpn.internal             # 10.77.77.2
dig dnssec-failed.org                      # SERVFAIL = DNSSEC validation works
ping 10.77.77.2                            # another device
```

Also check <https://dnsleaktest.com> shows only Quad9/Cloudflare, and that `nmap -sU -p 51820 <vm>` from
outside reports `open|filtered` (WireGuard never answers unauthenticated packets).

## 5. Operations

- **Lost or retired device:** `sudo /opt/vpn/add-peer.sh --remove <name>` — effective immediately.
- **Rotate the server key:** delete `/etc/wireguard/server.key`, re-run `setup.sh`, and re-add every device.
- **Updates:** WireGuard is in the kernel and `unbound` is an Ubuntu package; unattended upgrades cover both.
- **Client log says `DNS resolution failed for … vpn.ehsandar.dev`:** the local resolver (often the home
  router) is still caching a "no such name" answer. Put the VM's IP in its place (`Endpoint = <ip>:51820`,
  from `dig +short vpn.ehsandar.dev @1.1.1.1`); this is safe, as the server is authenticated by its key,
  not its address. Update it by hand if the VM's IP ever changes.
- **If the office blocks UDP 51820:** WireGuard has no TCP mode. Use the phone's hotspot, or the SSH route below.

## 6. Reaching the laptop from the office MacBook (no installs)

The office MacBook cannot run WireGuard, but it has `ssh`. The VM is on the VPN, so it can be the jump host:

```bash
ssh -J deploy@vpn.ehsandar.dev <laptop-user>@laptop.vpn.internal
# or forward a port from the laptop:  ssh -J deploy@vpn.ehsandar.dev -L 8080:localhost:8080 <laptop-user>@laptop.vpn.internal
```

This needs the office key in `authorized_keys` on the VM **and** the laptop. Before relying on it,
prefer a dedicated, shell-less jump account on the VM limited to `10.77.77.2:22` (`PermitOpen`,
`ForceCommand /bin/false`) instead of `deploy`, which can control Docker. Not set up yet.
