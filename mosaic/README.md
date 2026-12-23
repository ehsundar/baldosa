# mosaic

My builds for the [Waveshare ESP32-S3-Touch-AMOLED-2.16](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16), an all-in-one ESP32-S3 box with a square touchscreen.

No builds of my own yet, just the board documentation and a copy of its original firmware.

## The board

- ESP32-S3R8 at up to 240 MHz, with 8 MB PSRAM and 16 MB flash
- 2.16" 480 × 480 AMOLED touchscreen
- Wi-Fi and Bluetooth 5 (LE)
- Speaker and two microphones
- Motion sensor, real-time clock and microSD slot
- USB-C and 3.7 V lithium battery support

## Docs

- [Hardware reference](docs/hardware.md): pins, I2C addresses, peripherals and dimensions
- [Development guide](docs/development.md): Arduino and ESP-IDF setup, flashing and troubleshooting
- [Original factory firmware](firmware/factory/README.md): the demo app that came on the board, and how to restore it

## Licence

[GPL-3.0](LICENSE)
