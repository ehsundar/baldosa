# ADR-0051 · mosaic updates its own firmware from the bucket, released with everything else

- **Status:** Accepted (the owner's direction; the details are this ADR's). The device's base, the server and the release step are built
- **Date:** 2026-12-24
- **Amended by:** [ADR-0052](0052-releases-on-github-from-a-tag.md): releases are built on GitHub, which has the key as a secret
- **Builds on:** [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md) §5, [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0024](0024-admin-site-assembled-from-app-sections.md), [ADR-0041](0041-every-queue-is-the-bus.md), [ADR-0050](0050-mosaic-apps-are-bui-packages.md)

## Context

Apps reach the device through the bucket ([ADR-0050](0050-mosaic-apps-are-bui-packages.md)), but a change to its C code still needs a
USB cable. The owner wants every such change to become a versioned build in the bucket, managed in the admin site and possibly
automated in CI, so that one release updates everything.

What is there, checked on 2026-12-24 with ESP-IDF 6.1.1:

- The flash has two places of 3 MB for the system. The firmware is 2.07 MB, 66% of one. Apps and settings are in other partitions.
- The device already asks the bucket for newer packages over HTTPS and tells the server its firmware version.
- Rollback is off in the bootloader, and an update over the internet does not replace the bootloader or the partition table.
- `net.c` keeps an answer in memory, 128 KB at most. The version is `git describe`, which has no usable order.
- Production is released from a local build, without GitHub Actions. The repository is public.

## Decision

1. **The version is a whole number:** how many commits touched `mosaic/device/os`, `components` or `board`. It only goes up, and nobody has
   to raise it. A build made with `./dev` is marked as a development build; the device never replaces one by itself, only
   after "Check for updates".
2. **`just release` releases the firmware too.** If the number is higher than the published one, it builds and signs the firmware on the
   releasing machine. The server goes live first, then `baldosa mosaic firmware publish` runs on the VM. If the
   firmware changed and the machine has no ESP-IDF or key, the release stops, unless told to skip the firmware. The build is one script,
   so that CI could run it later.
3. **The bucket holds every version:** `mosaic/firmware/<version>/mosaic.bin`, which never changes, and `mosaic/firmware/latest.json` with
   the version, address, size, SHA-256 and notes. Postgres has a row per version, not the image; the publish command uploads
   the image, and the bus writes `latest.json`.
4. **Images are signed** with ESP-IDF's signed app images without hardware secure boot (RSA-3072). The running firmware checks the
   next one. The private key is never in the repository, the bucket or on the VM.
5. **The device updates itself.** It asks for `latest.json` at start, once a day and with "Check for updates". It downloads a higher version
   in the background, straight into the unused place, then offers *Restart now* or *Later*, which means the next start.
   It does not install on a low battery.
6. **A new version has to prove itself.** It counts as good once the launcher is up and the bucket has answered; without a known Wi-Fi
   network in range, once it has run for a while. If it restarts before that, the bootloader goes back to the old one. After two failed attempts
   the device leaves that version alone and reports it.
7. **Only forwards.** Withdrawing a version points `latest.json` at the one before, which stops it from spreading. Devices that have it are
   repaired by a higher version, never by an older one.
8. **mosaic gets an admin section** (`mosaic.admin.*`): versions with their notes, which device runs which, failed updates, and withdraw.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Build in GitHub Actions | Clean, repeatable, independent of the laptop | The signing key and access to production on GitHub; a second way to release. Not now; §2 keeps it possible |
| Build on the VM | One place | 2 vCPUs and 4 GB shared with production, and ESP-IDF to maintain there |
| A version number raised by hand | The meaning of a release is chosen | Forgotten once, and devices silently stay behind |
| The server tells each device what to install | Gradual roll-outs, a version per device | Updates stop with the server; the bucket is already the channel for apps |
| Unsigned, trusting HTTPS and our bucket, as packages are | No key to look after | Whoever can write to the bucket would own every device. Packages hold no code; firmware does |
| Hardware secure boot | Also protects against someone with the device in hand | Burnt into the chip for ever; a mistake or lost key ends the board |
| Allow going back to older versions | Withdrawing repairs devices at once | Older code would have to read newer settings and files, and old holes could be brought back |
| Install without asking | Everyone is up to date | Restarts under a running timer |

## Consequences

- Easier: one command updates the server, the websites, the apps and the firmware.
- Easier: a fix in `ui`, `box` or the BUI renderer reaches devices without a cable.
- Harder: **every device needs one last USB flash**, for the bootloader with rollback and the first signed firmware. Later changes to the bootloader or
  the partition table need a cable again.
- Harder: a lost key means USB for every device. Keep a backup outside the laptop. Development builds must be signed with
  the same key, or the device cannot check the next release.
- Watch out: the server must keep serving older firmware, because devices update when they like.
- Watch out: rollback catches a firmware that does not start or connect, not one that is merely wrong.
- Watch out: writing flash may make the screen stutter, which only the board can show. Erase in steps as the download goes, not 3 MB at once.
- Watch out: the image has to stay under 3 MB; the build should warn well before.

**Follow-up,** in this order: the device's base (rollback, signing, version, streamed downloads), the server and the step
in `just release`, done on 2026-12-24; updates on the device, and with them the last USB flash, because only then does a device look for updates itself; the admin section. Before the first real release, test on the board: a good update,
a build that crashes on purpose, a wrong signature, and losing power or Wi-Fi halfway.
