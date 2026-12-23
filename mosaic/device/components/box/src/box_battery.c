#include "box_private.h"

#include "esp_log.h"

#define REG_STATUS1     0x00 // bit 3: battery present
#define REG_STATUS2     0x01 // bits 7-5: 1 = charging
#define REG_ADC_ENABLE  0x30 // bit 1: battery temperature (TS pin)
#define REG_PERCENT     0xA4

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
