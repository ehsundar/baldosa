#include "box_private.h"

#include "esp_log.h"

#define REG_STATUS1     0x00 // bit 5: power from USB, bit 3: battery present
#define REG_STATUS2     0x01 // bits 7-5: 1 = charging
#define REG_CONFIG      0x10 // bit 0: switch everything off
#define REG_ADC_ENABLE  0x30 // bit 1: battery temperature (TS pin)
#define REG_EVENTS_ON   0x41 // bit 3: short press of the power button
#define REG_EVENTS      0x49 // the same bits, until they are written back
#define REG_PERCENT     0xA4

#define SHORT_PRESS (1 << 3)

static const char *TAG = "battery";
static i2c_master_dev_handle_t pmu;

void box_battery_init(void)
{
    pmu = box_i2c_open(0x34);
    uint8_t adc;
    if (!box_i2c_read(pmu, REG_ADC_ENABLE, &adc, 1)) {
        ESP_LOGE(TAG, "no answer from the PMU");
        return;
    }
    // The board has no battery temperature sensor, and measuring it anyway disturbs charging.
    adc &= ~(1 << 1);
    box_i2c_write(pmu, REG_ADC_ENABLE, &adc, 1);

    uint8_t events, press = SHORT_PRESS;
    if (box_i2c_read(pmu, REG_EVENTS_ON, &events, 1)) {
        events |= SHORT_PRESS;
        box_i2c_write(pmu, REG_EVENTS_ON, &events, 1);
        box_i2c_write(pmu, REG_EVENTS, &press, 1); // the press that switched the device on
    }
}

bool box_power_key_pressed(void)
{
    uint8_t events, press = SHORT_PRESS;
    return box_i2c_read(pmu, REG_EVENTS, &events, 1) && (events & SHORT_PRESS)
           && box_i2c_write(pmu, REG_EVENTS, &press, 1);
}

bool box_power_is_external(void)
{
    uint8_t status;
    return box_i2c_read(pmu, REG_STATUS1, &status, 1) && (status & (1 << 5));
}

void box_power_off(void)
{
    uint8_t config;
    if (box_i2c_read(pmu, REG_CONFIG, &config, 1)) {
        config |= 1 << 0;
        box_i2c_write(pmu, REG_CONFIG, &config, 1);
    }
}

box_battery_t box_battery_read(void)
{
    uint8_t status[2], percent;
    if (!box_i2c_read(pmu, REG_STATUS1, status, sizeof(status)) || !(status[0] & (1 << 3))
        || !box_i2c_read(pmu, REG_PERCENT, &percent, 1)) {
        return (box_battery_t){0};
    }
    return (box_battery_t){.present = true, .charging = status[1] >> 5 == 1, .percent = LV_MIN(percent, 100)};
}
