# Pairing

**Summary.** A device and a person are paired from both sides: the person types the device's code on the website, and
enters the website's digits on the device. A device is registered once and belongs to one person at a time. The server
is `mosaic/server`, the website `mosaic/web`. Decision: [ADR-0049](../../docs/adr/0049-device-sign-in.md).

## 1. The flow

```mermaid
sequenceDiagram
    autonumber
    participant D as Device
    participant M as mosaic server
    participant P as Person on /mosaic/
    participant I as identity
    D->>M: POST /v1/devices (hardware id, secret)
    M-->>D: device code ABCD-EFGH
    P->>M: devices.add (ABCD-EFGH)
    M-->>P: six digits, for ten minutes
    P->>D: enters the digits
    D->>M: POST /v1/device/pairing (digits)
    M->>I: POST /internal/sessions (person)
    M-->>D: paired with Ana
    D->>M: POST /v1/device/token
    M->>I: POST /internal/sessions/{id}/token
    M-->>D: access token, 15 minutes
```

The device code proves that the person has the device in front of them. The digits prove that the device is talking to
that person. One without the other does nothing.

## 2. The website

`/mosaic/` lists a person's devices. **Add a device** takes the code and shows the digits. A device can be renamed and
removed. Actions are `devices.add`, `.cancel`, `.rename` and `.remove`; their permissions, `mosaic.devices.*`, are in the
role `member`. The apps of a device are there too ([Apps §7](apps.md#7-the-store-and-installs)).

## 3. The device API

Through the gateway under `/mosaic/api`. Every call but the first carries `X-Mosaic-Device: <hardware id>:<secret>`.

| Request | Answer |
|---|---|
| `POST /v1/devices` `{hardware_id, secret, firmware}` | `{code, name, owner}`, and `country` if it is known ([Time](time.md)); sent at every start. `409 device_paired` if this hardware is paired and the secret is another |
| `GET /v1/device` | `{code, name, owner}`; `owner` is a name, or `null` |
| `POST /v1/device/pairing` `{digits}` | `{code, name, owner}`, or `409`: `wrong_digits`, `no_pairing`, `pairing_ended`, `device_paired`, `account_unavailable` |
| `DELETE /v1/device/pairing` | `204`; the device lets go of its owner |
| `POST /v1/device/token` | `{access_token, expires_in}`, or `409 not_paired` |
| `POST /v1/device/apps` | The apps it should have ([Apps §7](apps.md#7-the-store-and-installs)) |
| `POST /v1/device/starts` | `204`; once after every start ([Boot §2](boot.md#2-when-devices-are-on)); also without an owner |
| `POST /v1/device/notifications` | What it is to show, and when to ask again ([Notifications §3](notifications.md#3-the-device-api)); also without an owner |
| `/v1/device/ui/…` | The store's screens and actions, with the owner's access token as well |

Every answer with a `code` also has `packages`: where the bucket is, as a URL or a path on the server's address, and `firmware`: where to see which [version of the system](firmware.md) there is, in the same form.

`hardware_id` is 12 and `secret` 64 lower-case hexadecimal digits. Errors are `{"error": {"code", "message"}}`; `401
unknown_device` means that the device has to register again.

## 4. Who owns a device

| Situation | What happens |
|---|---|
| Nobody owns it | Whoever has the code and enters the digits. A second person starting replaces the first one's digits |
| Someone owns it | Nobody can add it. The website says so, without saying who |
| Its owner removes it, or it lets go | Its session ends at once, and it is free |
| Its owner signs out everywhere or is suspended | The session has ended; at its next request the device is free |
| It was erased while nobody owned it | It gets a new code; unfinished pairings are void |
| Its owner deleted their account | It is nobody's again and gets a new code ([ADR-0070](../../docs/adr/0070-deleting-an-account.md)) |
| It was erased while someone owned it | It is refused until the owner removes it on the website |

## 5. Limits

In `[limits.devices]`: 20 devices per person, digits for 10 minutes and 5 tries, and 10,000 devices that nobody has
paired, of which those not seen for 30 days make room for new ones.

## 6. Trying it with a real device

Run identity, mosaic and the website (`just serve identity mosaic`, `pnpm -C mosaic/web dev`) and point the device at this
machine, from `mosaic/device/`. Put the address back afterwards:

```bash
./dev send "platform http://192.168.1.26:8000"
```

```bash
./dev send "platform https://baldosa.app"
```

Through the machine's address, the development gateway answers only the device APIs of mosaic and Tasks and the public bucket (`/cdn`). For Tasks, `just serve` needs `todos` too. The website is at
`http://localhost:8000/mosaic/`.

## 7. Production

Live since 2026-12-24 at <https://baldosa.app/mosaic/>, switched on with [this runbook](../../platform/docs/runbooks/mosaic.md).

## Open questions

- An admin action that frees a device whose owner cannot be reached.
- Should pairing tell the previous owner, by message, that the device was let go?
