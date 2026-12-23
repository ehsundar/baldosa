// The PCF85063 RTC holds local time. The system clock is loaded from it at start, and since no time
// zone is configured, time() and localtime() then give local time as well.
#include "box_private.h"

#include <sys/time.h>
#include "esp_log.h"

#define REG_CONTROL 0x00
#define REG_SECONDS 0x04
#define STOPPED     0x80 // in the seconds register: power was lost, the time is invalid

static const char *TAG = "clock";
static i2c_master_dev_handle_t rtc;
static bool is_set;

static int from_bcd(uint8_t value) { return (value >> 4) * 10 + (value & 0x0F); }
static uint8_t to_bcd(int value) { return (value / 10) << 4 | value % 10; }

static void set_system_time(struct tm *local)
{
    local->tm_isdst = 0;
    struct timeval now = {.tv_sec = mktime(local)};
    settimeofday(&now, NULL);
    is_set = true;
}

void box_clock_init(void)
{
    uint8_t data[7];
    rtc = box_i2c_open(0x51);
    if (!box_i2c_read(rtc, REG_SECONDS, data, sizeof(data))) {
        ESP_LOGE(TAG, "no answer from the RTC");
        return;
    }
    struct tm local = {
        .tm_sec = from_bcd(data[0] & 0x7F),
        .tm_min = from_bcd(data[1] & 0x7F),
        .tm_hour = from_bcd(data[2] & 0x3F),
        .tm_mday = from_bcd(data[3] & 0x3F),
        .tm_mon = from_bcd(data[5] & 0x1F) - 1,
        .tm_year = from_bcd(data[6]) + 100,
    };
    if ((data[0] & STOPPED) || local.tm_year < 126 || local.tm_mon < 0 || local.tm_mday < 1) {
        ESP_LOGW(TAG, "time is not set");
        return;
    }
    set_system_time(&local);
    ESP_LOGI(TAG, "%04d-%02d-%02d %02d:%02d", local.tm_year + 1900, local.tm_mon + 1, local.tm_mday,
             local.tm_hour, local.tm_min);
}

bool box_clock_is_set(void)
{
    return is_set;
}

struct tm box_clock_now(void)
{
    struct tm local;
    time_t now = time(NULL);
    localtime_r(&now, &local);
    return local;
}

int box_clock_day(void)
{
    return time(NULL) / (24 * 60 * 60);
}

void box_clock_set(struct tm local)
{
    set_system_time(&local); // also corrects dates like 31 February
    uint8_t data[7] = {
        to_bcd(local.tm_sec), to_bcd(local.tm_min), to_bcd(local.tm_hour), to_bcd(local.tm_mday),
        local.tm_wday, to_bcd(local.tm_mon + 1), to_bcd(local.tm_year % 100),
    };
    uint8_t stop = 0x20, run = 0x00; // 24-hour mode
    if (!box_i2c_write(rtc, REG_CONTROL, &stop, 1) || !box_i2c_write(rtc, REG_SECONDS, data, sizeof(data))
        || !box_i2c_write(rtc, REG_CONTROL, &run, 1)) {
        ESP_LOGE(TAG, "time not saved to the RTC");
    }
}
