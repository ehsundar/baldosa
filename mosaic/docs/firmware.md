# Firmware

**Summary.** The device's own system is released as numbered versions. The server keeps the list, the bucket has the images, and
`latest.json` there says which one devices should run. Decision: [ADR-0051](../../docs/adr/0051-mosaic-firmware-updates.md). What the device does with an image,
and the key that signs it: [Updates of the system](system.md#updates-of-the-system).

**Not built yet:** the step in `just release`, the device looking at `latest.json` by itself, and the admin section.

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

## 2. Publish a version

Build it from committed code:

```bash
just device build os release
```

Then, on the machine with the server's configuration:

```bash
just run mosaic firmware publish mosaic/device/os/build/mosaic.bin --notes "What is new"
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
