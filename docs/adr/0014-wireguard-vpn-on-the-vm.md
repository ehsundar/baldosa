# ADR-0014 · Personal WireGuard VPN on the production VM

- **Status:** Accepted
- **Date:** 2026-12-04

## Context

The owner wants a fast, private VPN for their own devices (laptop, phone) so that traffic and DNS on
the office and home networks cannot be read or spoofed, and so their devices can reach each other —
in particular SSH into the home laptop from elsewhere. A Hetzner VM already runs Baldosa
([ADR-0006](0006-cloudflare-tunnel-and-flat-subdomains.md)); its firewall allows inbound TCP 22 only and
Cloudflare Tunnel keeps its IP out of public DNS. The VPN is personal infrastructure, not a Baldosa feature.

## Decision

1. Run **WireGuard** (kernel module, `wg-quick@wg0` under systemd) directly on the host, not in Docker.
2. Endpoint `vpn.ehsandar.dev`, **UDP 51820**, as a **DNS-only** (unproxied) A/AAAA record. The host
   firewall (and the Hetzner Cloud Firewall, if attached) gains one inbound rule: UDP 51820. This amends
   ADR-0006's "only SSH inbound". UDP 443 (most likely to pass office firewalls) was the first choice, but
   it is already used for HTTP/3 by another service on the VM.
3. Subnet `10.77.77.0/24` + `fd77:77:77::/64`; full tunnel by default (IPv4 and IPv6 NAT, so neither leaks);
   peers may reach each other; nothing from the internet may open a connection into the VPN.
4. Clients use a VPN-only, DNSSEC-validating `unbound` on `10.77.77.1`, forwarding over DNS-over-TLS.
5. Every peer has a pre-shared key in addition to its key pair. No private key is ever committed; device
   keys are generated on the device where the client allows it.
6. All configuration and its documentation live in `platform/vpn/`, applied by an idempotent `setup.sh`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Tailscale / Headscale | NAT traversal, easy device sharing, no open port | Third-party coordination (or another service to run); more moving parts than one config file |
| Cloudflare WARP / Zero Trust | No open port, fits the existing tunnel | Traffic exits at Cloudflare, not the VM; account-bound; device enrolment heavier |
| OpenVPN over TCP 443 | Passes TCP-only firewalls | Slower, larger attack surface, TLS stack to maintain |
| WireGuard in a container | Same isolation as the app | Needs `NET_ADMIN`, host networking and kernel modules anyway; no real gain |
| Separate VM | Fault and blast-radius isolation | Second machine to patch and pay for |

## Consequences

- The VM's public IP is now in public DNS. The API is still unreachable directly (no published ports),
  and WireGuard is silent to unauthenticated packets, so scans see nothing new — but the host can now be
  targeted by volumetric attacks that Cloudflare would otherwise absorb.
- VPN load and Baldosa share one small VM; heavy use could affect the API. Watch CPU and bandwidth.
- A VM rebuild must restore `/etc/wireguard/server.key` and `wg0.conf` (password manager), or every
  device is re-enrolled.
- Networks that block all UDP cannot use the VPN; the SSH jump through the VM is the fallback.
- Follow-up: SSH could later be restricted to the VPN subnet, closing public TCP 22 (keep the Hetzner
  console as the way back in).
