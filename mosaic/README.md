# mosaic

The Baldosa platform on a device: a small operating system with an app store for the [Waveshare ESP32-S3-Touch-AMOLED-2.16](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16), an all-in-one ESP32-S3 box with a square touchscreen.

## Apps

An app is one JSON file of BUI screens, without code. The device gets apps from the store and keeps them up to date. See [apps](docs/apps.md).

- **Home, Settings and Store**: the system's own, updated like any other app
- **Timer** and **Counter**: from the store
- **Scribe**: what is said at the desk as live text, and later on the web; never the sound

What needs code is a [native module](docs/modules.md) in C, installed over USB:

- **Tasks**: today's tasks on the desk, with a timer that writes down the time, and voice memos
- **[Baldosa](docs/tiles.md)**: the wall of tiles. Drag, zoom, and tap a tile to see what it is about
- **Battleship**: tilt to steer through asteroids, shoot some of them
- **Pomodoro**: turn the device to start. Its screens are JSON, too
- **Hello**: the starter that new modules are copied from
- **Sensors**: a ball that rolls when you tilt the device, and every event it notices

They share an Apple-style [UI kit](docs/ui.md) and a [system library](docs/system.md).

## The board

- ESP32-S3R8 at up to 240 MHz, with 8 MB PSRAM and 16 MB flash
- 2.16" 480 × 480 AMOLED touchscreen
- Wi-Fi and Bluetooth 5 (LE)
- Speaker and two microphones
- Motion sensor, real-time clock and microSD slot
- USB-C and 3.7 V lithium battery support

## Building

Everything runs from `mosaic/device/`. Needs ESP-IDF 6.1.1; see [setup](docs/development.md#this-projects-setup).

Write the system to the board. **This replaces the original firmware and its settings**, so [back up first](docs/development.md#restoring-it).

```bash
./dev run os
```

Then install an app over USB:

```bash
./dev run timer
```

## Docs

- [Wi-Fi](docs/wifi.md) and [time](docs/time.md): setting up a new device
- [The SDK](docs/sdk.md): start here to write an app
- [Apps](docs/apps.md): writing and publishing them, what the system offers, updates and installs
- [Native modules](docs/modules.md): apps in C
- [UI kit](docs/ui.md): design rules and components
- [System library](docs/system.md): storage, sound, clock and more, plus operating the board from a computer
- [mosaic on the platform](docs/platform.md): how it joins Baldosa through BUI and the platform sign-in
- Architecture decisions: ADR-0045 onwards in the [index](../docs/README.md#architecture-decision-records)
- [Hardware reference](docs/hardware.md): pins, I2C addresses, peripherals and dimensions
- [Development guide](docs/development.md): Arduino and ESP-IDF setup, flashing and troubleshooting
- [Original factory firmware](device/firmware/factory/README.md): the demo app that came on the board, and how to restore it

## Licence

[GPL-3.0](LICENSE). The bundled fonts are [Inter](device/components/ui/fonts/LICENSE.inter) (OFL-1.1) and [Phosphor](device/components/ui/fonts/LICENSE.phosphor) (MIT), and the name on the splash screen is drawn from [Cormorant Garamond](device/os/main/LICENSE.cormorant) (OFL-1.1).
