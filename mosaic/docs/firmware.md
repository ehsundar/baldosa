# Firmware

**Summary.** The device's own system is released as numbered versions. The server keeps the list, the bucket has the images, and
`latest.json` there says which one devices should run. Decision: [ADR-0051](../../docs/adr/0051-mosaic-firmware-updates.md). What the device does with an image,
and the key that signs it: [Updates of the system](system.md#updates-of-the-system).

**Not built yet:** the admin section. Which device runs which version: `just run mosaic devices` ([boot](boot.md#2-when-devices-are-on)).

## 1. The bucket

```
mosaic/firmware/latest.json             which version devices are offered
mosaic/firmware/<version>/mosaic.bin    its image, which never changes
```

```json
{
  "version": 19,
  "url": "https://baldosa-cdn.ehsandar.dev/mosaic/firmware/19/mosaic.bin",
  "size": 2101248,
  "sha256": "…",
  "notes": "Updates over Wi-Fi"
}
```

`url` is a URL, or a path on the address the device knows the platform by. The device learns where `latest.json` is from the field `firmware` whenever it
registers ([pairing](pairing.md)). There is no file when no version is offered.

## 2. Release a version

A release of the platform does it with everything else ([deploy](../../platform/docs/runbooks/deploy.md)). [`platform/firmware.sh`](../../platform/firmware.sh) compares the version of the code
([how it is counted](system.md#updates-of-the-system)) with the one in `latest.json`:

- **Higher:** the firmware is built and signed with the other builds. It is published after the server is live and has passed its checks.
- **Not higher:** the release leaves the firmware alone.

The message of the release's tag says what is new. From the laptop it is `FIRMWARE_NOTES`:

```bash
FIRMWARE_NOTES="Updates over Wi-Fi" just release
```

There, a machine without ESP-IDF or the signing key stops the release when there is a new version. To release without it, use `SKIP_FIRMWARE=1`: the
next release has it then.

Releases are built in `os/build-release` with settings made from `board/sdkconfig.defaults` each time, so nothing tried out with `./dev menuconfig` gets in.
The step publishes with `--if-newer`: a version that was withdrawn is not offered again, and the release goes on.

**By hand,** build it from committed code:

```bash
just device build os release
```

Then, on the machine with the server's configuration:

```bash
just run mosaic firmware publish mosaic/device/os/build-release/mosaic.bin --notes "What is new"
```

The server refuses what is not a signed release of mosaic, or is larger than the device has room for (`[limits.firmware]`). It sees that there is a signature, not
whose: that only a device can tell.

A version must be higher than every one before it, withdrawn ones included. Publishing the same image again does nothing.

```bash
just run mosaic firmware list
```

## 3. Withdraw a version

```bash
just run mosaic firmware withdraw 19
```

`latest.json` goes back to the highest version that is left. Devices that already run the withdrawn one keep it, because they only go forwards: repair them
with a higher version. Images stay in the bucket.

## 4. How it is written

The command uploads the image, then adds the row in `firmware` and an event in one transaction. The bus writes `latest.json` from the table
(subscription `mosaic.firmware`).

| Topic | Payload |
|---|---|
| `mosaic.firmware.published` | `{version}` |
| `mosaic.firmware.withdrawn` | `{version}` |
