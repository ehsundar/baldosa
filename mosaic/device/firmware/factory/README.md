# Original factory firmware

The Waveshare demo that came on my ESP32-S3-Touch-AMOLED-2.16, read from the board on 2026-12-23.

- App version `v1.0.1-14-ga795c78-dirty`, built 29 October 2026 with ESP-IDF 6.1
- Older than the image Waveshare publishes (`v1.0.1-39`, built 18 December 2026)
- This is the compiled app. Waveshare's [factory source](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/tree/main/examples/factory) is public, but it may not match this exact build.

## Contents

| File | Flash address | What it is |
| --- | --- | --- |
| `bootloader.bin` | `0x0` | Bootloader |
| `partition-table.bin` | `0x8000` | Partition table; readable version in `partitions.csv` |
| `model.bin` | `0x110000` | Wake-word model |
| `app.bin` | `0x200000` | The app |
| `files/` | - | Files unpacked from the board: voice prompts, fonts and the wake-word model |

## Left out on purpose

- **Settings (`nvs`)**: contained Wi-Fi credentials. The app recreates its settings on first start.
- **Music and `storage.bin`**: one of the three built-in tracks is marked "All Rights Reserved" and the others carry no licence information. The storage area on this board is byte-for-byte the same as in Waveshare's published image, so it can be taken from there.

The complete dump and the music are in `/backup/factory/`, which git ignores. That folder exists only on the computer that made the dump.

## Restoring

If the board has only run apps from this repository, run `./dev restore` from the repository root. It rewrites the app and leaves the saved Wi-Fi and music in place.

### Full restore

Use this if the whole flash was erased or changed. This erases everything on the board, including saved Wi-Fi. Run from this folder and replace `PORT` with the serial port.

Download Waveshare's image and cut out the storage area:

```bash
curl -L -o waveshare.bin https://raw.githubusercontent.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/main/firmware/ESP32-S3-Touch-AMOLED-2.16_FactoryOnly_20261218.bin
```

```bash
dd if=waveshare.bin of=storage.bin bs=4096 skip=2560
```

Check all the files:

```bash
shasum -a 256 -c SHA256SUMS
```

Erase and write:

```bash
uvx esptool --chip esp32s3 --port PORT erase-flash
```

```bash
uvx esptool --chip esp32s3 --port PORT write-flash 0x0 bootloader.bin 0x8000 partition-table.bin 0x110000 model.bin 0x200000 app.bin 0xa00000 storage.bin
```

The files have been checked against the dump, but this restore has not been tried on the board.

## Licence

Waveshare's repository is under the Apache License 2.0, copied in `LICENSE.waveshare`. Bundled third-party parts keep their own licences.
