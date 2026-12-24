# Development guide: Waveshare ESP32-S3-Touch-AMOLED-2.16

Toolchains, flashing and examples. For pins, I2C addresses and dimensions, see [hardware.md](hardware.md).

Condensed from Waveshare's [documentation](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16) and [example repository](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16), retrieved 2026-12-23.

## This project's setup

Apps are built with ESP-IDF 6.1.1 through the `./dev` script in `mosaic/device/`. Run every `./dev` command in these docs from that folder, or `just device <command>` from the repository root. Run `./dev` to see its commands.

To set up a new Mac:

```bash
brew install ninja dfu-util ccache cmake
```

```bash
git clone --branch v6.1.1 --depth 1 --recursive --shallow-submodules https://github.com/espressif/esp-idf.git ~/esp/esp-idf
```

```bash
~/esp/esp-idf/install.sh esp32s3
```

Then create `~/esp/activate.sh`, which `./dev` loads (set `MOSAIC_IDF_ACTIVATE` to use another path):

```sh
. "$HOME/esp/esp-idf/export.sh"
export IDF_CCACHE_ENABLE=1
```

The system is signed. Copy the key from your backup to `~/.config/mosaic/signing-key.pem`; a new one would not fit the devices there are ([updates](system.md#updates-of-the-system)).

If `install.sh` fails with an `_ssl` or `libssl.3.dylib` error, the first `python3` on the `PATH` is broken. Put a working Python 3.10-3.13 first on the `PATH`, both when installing and at the top of `activate.sh`. This Mac uses uv's Python 3.13 for that reason.

## Choosing a framework

| | Arduino | ESP-IDF |
| --- | --- | --- |
| Best for | Quick starts and simple projects | Complex or performance-sensitive projects |
| Version in Waveshare's docs | Arduino-ESP32 3.3.5 | 5.5 or newer |
| Version in the repository README | Arduino-ESP32 3.3.11 | 6.1.1 |
| LVGL version | 8.4.0 (**not** v9) | 9.x |
| Board support | Pin header plus separate libraries | `waveshare/esp32_s3_touch_amoled_2_16` component |

The two version rows disagree because the repository is newer than the docs. Prefer the repository's versions when using its current code.

## Connecting and download mode

The board is programmed over USB-C with a data cable. On macOS the port normally appears as `/dev/cu.usbmodem*`:

```bash
ls /dev/cu.usbmodem*
```

If no port appears, or flashing fails because the firmware is crashing, force download mode:

1. Disconnect the board completely, including the battery supply.
2. Hold **BOOT**.
3. Connect USB.
4. Release **BOOT**, then flash.
5. Power-cycle the board afterwards. It does not leave download mode by itself.

Also close any serial monitor before flashing, as an occupied port makes flashing fail.

## ESP-IDF

From an example or project directory (`PORT` is the serial port):

```bash
idf.py set-target esp32s3
```

```bash
idf.py -p PORT flash monitor
```

Exit the monitor with `Ctrl` + `]`. Run `idf.py fullclean` after changing the ESP-IDF version or configuration.

### Board support component

In `main/idf_component.yml`, as used by the examples:

```yaml
dependencies:
  waveshare/esp32_s3_touch_amoled_2_16:
    version: "^2.0.1"
  lvgl/lvgl:
    version: "9.*"
    public: true
  # waveshare/qmi8658: "*"      # IMU
```

Main calls:

| Function | Purpose |
| --- | --- |
| `bsp_display_start()` | Initialise the display, LVGL and related resources |
| `bsp_display_lock()` / `bsp_display_unlock()` | Wrap all LVGL calls made from your own tasks |
| `bsp_display_backlight_on()` | Turn the display on |

### Recommended `sdkconfig.defaults`

The hardware-related settings from Waveshare's LVGL example:

```ini
CONFIG_IDF_TARGET="esp32s3"
CONFIG_ESPTOOLPY_FLASHMODE_QIO=y
CONFIG_ESPTOOLPY_FLASHSIZE_16MB=y
CONFIG_PARTITION_TABLE_CUSTOM=y
CONFIG_SPIRAM=y
CONFIG_SPIRAM_MODE_OCT=y
CONFIG_SPIRAM_SPEED_80M=y
CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ_240=y
CONFIG_ESP32S3_INSTRUCTION_CACHE_32KB=y
CONFIG_ESP32S3_DATA_CACHE_64KB=y
CONFIG_ESP32S3_DATA_CACHE_LINE_64B=y
CONFIG_FREERTOS_HZ=1000
CONFIG_COMPILER_OPTIMIZATION_PERF=y
```

The factory firmware also sets `CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y`, which sends logs over USB-C.

### Partition table

`partitions.csv` from the LVGL example, for 16 MB flash:

```csv
# Name,   Type, SubType, Offset,  Size, Flags
nvs,      data, nvs,     0x9000,  0x6000,
phy_init, data, phy,     0xf000,  0x1000,
factory,  app,  factory, ,        8M,
storage,  data, spiffs,  ,        7M,
```

### Examples

In [`examples/esp-idf`](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/tree/main/examples/esp-idf), in Waveshare's recommended order. Its docs still call this folder `ESP-IDF-v5.5`.

| Example | Checks |
| --- | --- |
| `01_AXP2101` | Power management and I2C |
| `02_lvgl_demo_v9` | Display and LVGL; runs the benchmark by default |
| `04_Immersive_block` | IMU and display refresh; keep level at start-up, press BOOT to recalibrate |
| `05_Spec_Analyzer` | Microphones, FFT and display |
| `03_esp-brookesia` | Phone-style interface with touch |

## Arduino

Bundled library versions; mixing in others is the usual cause of build errors:

| Library | Version | Purpose |
| --- | --- | --- |
| GFX Library for Arduino | 1.6.4 | Display |
| SensorLib | 0.3.3 | Touch, IMU, RTC |
| XPowersLib | 0.2.6 | AXP2101 |
| lvgl | 8.4.0 | User interface |
| `pin_config.h`, `lv_conf.h` | from the repository | Pins and LVGL configuration |

Copy the contents of [`examples/arduino/libraries`](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/tree/main/examples/arduino/libraries) into the `libraries` folder of your sketchbook (its location is shown in the Arduino IDE preferences), then restart the IDE. Do not keep several versions of the same library.

Board options: enable PSRAM (octal, matching the ESP-IDF settings), enable **USB CDC On Boot**, and choose a larger partition scheme if the program does not fit. The serial monitor runs at 115200.

### Minimal display sketch

Adapted from `01_HelloWorld`:

```cpp
#include <Arduino.h>
#include "Arduino_GFX_Library.h"

// CS, SCLK, SDIO0..3
Arduino_DataBus *bus = new Arduino_ESP32QSPI(12, 38, 4, 5, 6, 7);
// bus, reset, rotation, width, height, offsets
Arduino_CO5300 *gfx = new Arduino_CO5300(bus, 39, 0, 480, 480, 0, 0, 0, 0);

void setup() {
  Serial.begin(115200);
  if (!gfx->begin()) Serial.println("Display init failed");
  bus->writeC8D8(0x36, 0xA0);  // orientation
  gfx->fillScreen(RGB565_BLACK);
  gfx->setBrightness(128);     // 0-255
  gfx->setCursor(100, 220);
  gfx->setTextSize(3);
  gfx->setTextColor(RGB565_WHITE);
  gfx->println("Hello, mosaic!");
}

void loop() {}
```

### Examples

In [`examples/arduino/examples`](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/tree/main/examples/arduino/examples), to be run in order. Waveshare's docs still call the parent folder `Arduino-v3.3.5`.

| Example | Checks |
| --- | --- |
| `01_HelloWorld` | Display |
| `02_GFX_AsciiTable` | Coordinates and orientation |
| `03_LVGL_AXP2101_ADC_Data` | Battery and power readings |
| `04_LVGL_QMI8658_ui` | IMU, shown as a chart |
| `05_LVGL_Widgets` | Touch, LVGL and automatic rotation |
| `06_ES7210` | Microphones; prints `Speech detected`, nothing on screen |
| `07_ES8311` | Speaker; plays a clip, then loops audio back, nothing on screen |

## Factory firmware

The board ships with a demo desktop (settings, drawing, music, video, spectrum analyser, AI chat and others). Swipe up from the bottom to leave an app, or swipe up and pause to see recent apps. The video player reads AVI files from the `avi` folder on the TF card.

### Restoring it

**This erases the whole flash, so back up first.** Either use [WaveHub](https://hub.waveshare.com/projects/WS-QJXX276D?device=ESP32-S3-Touch-AMOLED-2.16) in Chrome or Edge, or download the [firmware image](https://raw.githubusercontent.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/main/firmware/ESP32-S3-Touch-AMOLED-2.16_FactoryOnly_20261218.bin) and use `esptool`:

```bash
python -m pip install esptool
```

```bash
python -m esptool --chip esp32s3 --port PORT erase-flash
```

```bash
python -m esptool --chip esp32s3 --port PORT write-flash 0x0 ESP32-S3-Touch-AMOLED-2.16_FactoryOnly_20261218.bin
```

Image SHA-256, as published by Waveshare: `d9712d5ec28390bd4c555fa16e1e4b3372adb4a15aac2d2ff9426c4a46841f00`

To back up the current contents first:

```bash
python -m esptool --chip esp32s3 --port PORT read-flash 0 0x1000000 backup.bin
```

## Troubleshooting

| Symptom | Try |
| --- | --- |
| Port missing or flashing fails | Close serial monitors, then use [download mode](#connecting-and-download-mode) |
| New program does not start after flashing | Power-cycle the board |
| Black screen or reboot loop | Enable PSRAM and use a large app partition; check power with the AXP2101 example |
| Many LVGL compile errors in Arduino | LVGL 9 is installed; use 8.4.0 |
| Wrong colours | Check the RGB565 byte order (`LV_COLOR_16_SWAP` in LVGL 8) |
| Touch does not respond | Check GPIO11 (INT) and GPIO40 (RESET) |
| `PMU is not online...` | Check I2C on GPIO14/15 and address `0x34` |
| IMU not found | Use address `0x6B` |
| No sound | Set GPIO46 high, then check the volume and I2S pins |
| No serial output in Arduino | Enable USB CDC On Boot and reselect the port |
| Program too large | Select a larger partition scheme |
| Component download fails in ESP-IDF | Check network or proxy access to the component registry |

More: [Waveshare FAQ](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16/FAQ), [support](https://service.waveshare.com/).
