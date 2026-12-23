# mosaic

My builds for the [Waveshare ESP32-S3-Touch-AMOLED-2.16](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16), an all-in-one ESP32-S3 box with a square touchscreen.

## Apps

- **[Pomodoro](apps/pomodoro/README.md)**: focus timer with breaks, pause, skip and weekly statistics
- **Hello**: the starter that new apps are copied from

They share an Apple-style [UI kit](docs/ui.md) and a [system library](docs/system.md).

## The board

- ESP32-S3R8 at up to 240 MHz, with 8 MB PSRAM and 16 MB flash
- 2.16" 480 × 480 AMOLED touchscreen
- Wi-Fi and Bluetooth 5 (LE)
- Speaker and two microphones
- Motion sensor, real-time clock and microSD slot
- USB-C and 3.7 V lithium battery support

## Building

Needs ESP-IDF 6.1.1; see [setup](docs/development.md#this-projects-setup).

```bash
./dev run pomodoro
```

That compiles the app, writes it to the board and shows its log. Create your own with `./dev new my_app`, and bring back the original Waveshare app with `./dev restore`.

## Docs

- [UI kit](docs/ui.md): design rules and components
- [System library](docs/system.md): storage, sound, clock and more, plus operating the board from a computer
- [Architecture decisions](docs/adr/README.md): what was chosen, and why
- [Hardware reference](docs/hardware.md): pins, I2C addresses, peripherals and dimensions
- [Development guide](docs/development.md): Arduino and ESP-IDF setup, flashing and troubleshooting
- [Original factory firmware](firmware/factory/README.md): the demo app that came on the board, and how to restore it

## Licence

[GPL-3.0](LICENSE). The bundled fonts are [Inter](components/ui/fonts/LICENSE.inter) (OFL-1.1) and [Phosphor](components/ui/fonts/LICENSE.phosphor) (MIT).
