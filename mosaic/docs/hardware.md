# Hardware reference: Waveshare ESP32-S3-Touch-AMOLED-2.16

Boxed ESP32-S3 board with a 2.16" square AMOLED touchscreen, battery charging, IMU, RTC, speaker and dual microphones. For toolchains, flashing and example code, see [development.md](development.md).

SKUs: `33969` (ESP32-S3-Touch-AMOLED-2.16) and `33970` (ESP32-S3-Touch-AMOLED-2.16-EN).

**Sources.** Unmarked facts come from Waveshare's product documentation. Facts marked **[code]** come from [Waveshare's example repository](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16), and those marked **[note]** are general ESP32-S3 knowledge or inference. What we have measured ourselves is [at the end](#measured-on-the-device). Retrieved 2026-12-23.

## At a glance

| Item | Value |
| --- | --- |
| SoC | ESP32-S3R8, up to 240 MHz |
| PSRAM | 8 MB, in-package; octal mode, 80 MHz **[code]** |
| Flash | 16 MB NOR; QIO mode **[code]** |
| Wireless | 2.4 GHz Wi-Fi 802.11 b/g/n, Bluetooth 5 (LE) |
| Antenna | Onboard chip antenna; IPEX 1 connector usable after changing resistors |
| Display | 2.16" AMOLED, 480 × 480, CO5300 driver, QSPI |
| Touch | CST9220, capacitive, I2C |
| Power management | AXP2101 |
| IMU | QMI8658, 3-axis accelerometer + 3-axis gyroscope |
| RTC | PCF85063ATL |
| Speaker codec | ES8311 plus amplifier |
| Microphone ADC | ES7210, two microphones, echo-cancellation circuitry |
| Storage | TF (microSD) slot |
| USB | Type-C, wired to the ESP32-S3 native USB; programming and logs |
| Battery | 3.7 V lithium, MX1.25 2-pin connector, charge and discharge |
| Buttons | `+`/KEY (GPIO18), PWR, BOOT/`-` |
| Enclosure | 46.00 × 46.00 × 22.50 mm |

## GPIO map

| GPIO | Signal | Connected to |
| --- | --- | --- |
| 0 | BOOT / download mode | BOOT button; boot configuration pin, use with caution |
| 1 | SD `MOSI` / `CMD` | TF card |
| 2 | SD `SCK` / `CLK` | TF card |
| 3 | SD `MISO` / `D0` | TF card |
| 4 | `QSPI_SIO0` | Display data 0 |
| 5 | `QSPI_SI1` | Display data 1 |
| 6 | `QSPI_SI2` | Display data 2 |
| 7 | `QSPI_SI3` | Display data 3 |
| 8 | `I2S_DSDIN` | Playback data, ESP32-S3 → ES8311 |
| 9 | `I2S_SCLK` / BCLK | Bit clock shared by ES8311 and ES7210 |
| 10 | `I2S_ASDOUT` | Recording data, ES7210 → ESP32-S3 |
| 11 | `TP_INT` | Touch interrupt |
| 12 | `LCD_CS` | Display chip select |
| 13 | `RTC_INT` | RTC interrupt |
| 14 | `TP_SCL` / `ESP32_SCL` / `RTC_SCL` | Shared I2C SCL |
| 15 | `TP_SDA` / `ESP32_SDA` / `RTC_SDA` | Shared I2C SDA |
| 16 | `SYS_OUT` | Power / system output signal |
| 17 | `QMI_INT1` | IMU interrupt 1 |
| 18 | `KEY3` | User button; 10 kΩ pull-up (R18) to `VCC3V3`, low when pressed |
| 19 | `USB_N` | Native USB D- |
| 20 | `USB_P` | Native USB D+ |
| 21 | `QMI_INT2` | IMU interrupt 2 |
| 38 | `QSPI_SCL` | Display clock |
| 39 | `LCD_RESET` | Display reset |
| 40 | `TP_RESET` | Touch reset |
| 41 | `SDCS` | TF card chip select |
| 42 | `I2S_MCLK` | Master clock shared by ES8311 and ES7210 |
| 43 | `U0TXD` | UART0 TX |
| 44 | `U0RXD` | UART0 RX |
| 45 | `I2S_LRCK` | Left/right clock (WS) shared by ES8311 and ES7210 |
| 46 | `PA_CTRL` | Speaker amplifier enable; high = on **[code]** |

### Pin precautions

- **GPIO14/15** carry the onboard I2C bus and already serve several devices. Check addresses and bus levels before adding external devices.
- **GPIO19/20** are native USB. Do not use them as general-purpose GPIO.
- **GPIO43/44** are UART0, typically used for downloading and debug logs.
- **GPIO0** affects boot mode. Do not permanently assign it to a normal peripheral.
- **GPIO18** has a pull-up and is shorted to GND when its button is pressed.
- **There are effectively no spare GPIOs.** Every pin in the table has an onboard function. GPIO26-37 are used by flash and octal PSRAM, and GPIO47/48 do not appear in Waveshare's table. **[note]**
- GPIO0, 3, 45 and 46 are ESP32-S3 strapping pins, so external loads on them can affect booting. **[note]**

### C / C++ defines

```c
// Display (QSPI, CO5300)
#define LCD_WIDTH   480
#define LCD_HEIGHT  480
#define LCD_SDIO0   4
#define LCD_SDIO1   5
#define LCD_SDIO2   6
#define LCD_SDIO3   7
#define LCD_SCLK    38
#define LCD_CS      12
#define LCD_RESET   39

// Shared I2C bus
#define IIC_SCL     14
#define IIC_SDA     15

// Touch (CST9220)
#define TP_INT      11
#define TP_RST      40

// Sensor interrupts
#define RTC_INT     13
#define QMI_INT1    17
#define QMI_INT2    21

// Audio (I2S, shared clocks)
#define I2S_MCLK    42
#define I2S_BCLK    9
#define I2S_LRCK    45
#define I2S_DOUT    8    // ESP32-S3 -> ES8311 (speaker)
#define I2S_DIN     10   // ES7210 (mics) -> ESP32-S3
#define PA_CTRL     46   // HIGH enables the amplifier

// TF card
#define SD_CMD      1    // MOSI
#define SD_CLK      2    // SCK
#define SD_D0       3    // MISO
#define SD_CS       41

// Buttons and system
#define BTN_BOOT    0
#define BTN_USER    18   // active low
#define SYS_OUT     16
```

## I2C devices

All on one bus: SCL = GPIO14, SDA = GPIO15.

| Device | Function | 7-bit address | Extra lines |
| --- | --- | --- | --- |
| ES8311 | Speaker codec | `0x18` **[code]** | I2S, `PA_CTRL` = GPIO46 |
| AXP2101 | Power management | `0x34` | Interrupts are handled through the PMU; no GPIO is listed |
| ES7210 | Microphone ADC | `0x40` **[code]** | I2S |
| PCF85063ATL | RTC | `0x51` **[code]** | INT = GPIO13 |
| CST9220 | Touch | `0x5A` **[code]** | INT = GPIO11, RESET = GPIO40 |
| QMI8658 | IMU | `0x6B` **[code]** | INT1 = GPIO17, INT2 = GPIO21 |

The PMU example runs the bus at 400 kHz. **[code]**

> Waveshare's Arduino SensorLib calls `0x6B` `QMI8658_L_SLAVE_ADDRESS`, while its ESP-IDF example calls the address it uses `QMI8658_ADDRESS_HIGH`. Use the number and ignore the low/high naming.

## Peripheral notes

### Display

- CO5300 over four-line QSPI, RGB565 in the examples. **[code]**
- Redraw areas must start on even coordinates and end on odd ones. The LVGL example rounds every area this way. **[code]**
- Brightness is set by a display command, not a backlight pin: `gfx->setBrightness(0..255)` in Arduino. **[code]**
- The Arduino examples set orientation by writing `0xA0` to register `0x36`. **[code]**

### Touch

- Interrupt on the falling edge of GPIO11, with the input pull-up enabled. **[code]**
- To match the `0xA0` display orientation, the Arduino example uses maximum coordinates 480 × 480, swaps X/Y and mirrors X only. **[code]**

### Audio

- ES8311 (playback) and ES7210 (recording) share MCLK, BCLK and LRCK, so they must run from the same clock configuration. **[note]**
- Set GPIO46 high before playback, otherwise the speaker stays silent.
- The examples use 16 kHz, 16-bit; the factory firmware records at 24 kHz with an MCLK multiple of 256. **[code]**
- ES7210 inputs: MIC1 and MIC2 are the microphones, MIC3 is the speaker echo reference and MIC4 is unconnected. **[code]**
- In four-slot TDM mode the slot order is MIC1, MIC3 (echo), MIC2, MIC4. **[code]**

### TF card

- Waveshare's driver uses 1-bit SDMMC with CMD, CLK and D0. The product page labels the interface "SD SPI", which is also possible using `SDCS` on GPIO41.

### Power and battery

- The AXP2101 handles the battery, USB detection, charging and the power button.
- Disable the battery temperature (TS) pin measurement. The board has no battery temperature sensor, and Waveshare's code warns that leaving it on causes abnormal charging. **[code]**
- Example charge settings: 50 mA precharge, 400 mA constant current, 25 mA termination, 4.2 V target. Check these against your battery's capacity. **[code]**
- Bit 0 of register `0x10` switches everything off (`box_power_off()`). PWR starts it again. **[code]**
- When fitting a battery, install the PC insulating sheet. It provides insulation and flame retardancy between the battery and the PCB.
- Check the `+`/`-` marks beside the BAT connector before plugging in a battery.

### Buttons

| Case label | PCB label | Schematic | Signal | Behaviour |
| --- | --- | --- | --- | --- |
| `+`/KEY | IO18 | Key3 | GPIO18 | User button, active low. `plus` in packages |
| PWR | PWR | Key1 | `PWRON` | Goes to the PMU, not a GPIO. Power on/off; custom actions come from AXP2101 key events: bit 3 of register `0x49` after a short press, once enabled in `0x41`. `power` in packages |
| BOOT/`-` | BOOT | Key2 | GPIO0 and `CHIP_PU` | Boot mode and debugging; related to startup/reset, use with caution. Read like GPIO18 once the system runs: `minus` in packages |

## Board layout

![Numbered photo of both sides of the PCB](images/board-layout.png)

| No. | Part |
| --- | --- |
| 1 | ESP32-S3R8 |
| 2 | 16 MB NOR flash |
| 3 | AXP2101 power management |
| 4 | Onboard chip antenna |
| 5 | USB Type-C port |
| 6 | MX1.25 battery connector |
| 7 | IPEX 1 external antenna connector |
| 8 | TF card slot |
| 9 | Microphones (MIC1, MIC2) |
| 10 | GPIO18 button |
| 11 | PWR button |
| 12 | BOOT button |
| 13 | QMI8658 IMU (axis directions printed beside it) |
| 14 | Screen connector |

The left edge of the PCB has a column of solder pads. `VBUS`, `GND` and `RX` are readable in the photo; the rest are not, so check the board or schematic before soldering.

## Dimensions

All in millimetres.

![Dimension drawing of the enclosure](images/dimensions.png)

| Feature | Value |
| --- | --- |
| Enclosure (W × H × D) | 46.00 × 46.00 × 22.50 |
| Front glass | 43.30 × 43.30 |
| Visible screen area | 38.99 × 38.99, inset 2.15 from the glass edge |
| Corner radius of the case | 5.80 |
| Corner radius of the visible screen | 70 pixels, about 5.7. Measured from a photo of a grid on the screen, ± 2 pixels |
| Buttons | Ø5.30, 10.00 apart, centres 9.60 from the front face |
| TF slot centre | 8.30 from the front face |
| USB-C centre | 8.60 from the front face |
| Rear screws | 37.00 horizontally × 34.00 vertically |
| Screw inset | 4.50 from the sides, 6.00 from the top |

With the screen facing you and the buttons on top, the TF slot is on the left and USB-C is at the bottom. "Front face" is inferred from how the views are arranged in the drawing. **[note]**

## Measured on the device

- QMI8658: seen from the front, x points right, y up and z at the viewer (z measured lying flat; x and y follow from Waveshare's example). The gyroscope of our board is off by 10 degrees per second around x, which `motion_correct()` removes.
- Microphones at 30 dB gain: about -68 dB of full scale in a quiet room, -14 dB during a melody of its own speaker. Playing and listening at once works at the same sample rate.
- SD card: without one, looking for it takes about 30 ms.

## Datasheets and schematic

- [Board schematic](https://files.waveshare.com/wiki/ESP32-S3-Touch-AMOLED-2.16/ESP32-S3-Touch-AMOLED-2.16-Schematic.pdf)
- [Mechanical drawings and 3D model](https://github.com/waveshareteam/ESP32-S3-Touch-AMOLED-2.16/tree/main/hardware/mechanical)
- [ESP32-S3 datasheet](https://documentation.espressif.com/esp32-s3_datasheet_en.pdf)
- [ESP32-S3 technical reference manual](https://documentation.espressif.com/esp32-s3_technical_reference_manual_en.pdf)
- [QMI8658](https://files.waveshare.com/wiki/common/QMI8658C.pdf)
- [AXP2101](https://files.waveshare.com/wiki/common/X-power-AXP2101_SWcharge_V1.0.pdf)
- [ES8311 datasheet](https://files.waveshare.com/wiki/common/ES8311.DS.pdf) and [user guide](https://files.waveshare.com/wiki/common/ES8311.user.Guide.pdf)
- [Waveshare product documentation](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16)
