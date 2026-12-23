// The board package sends 50 lines at a time to the display, and the SPI driver copies each of up to
// three such pieces into internal memory first. That is 144 KB, which is not there while Wi-Fi is on,
// and then parts of the picture stay missing. With this limit the driver splits them itself.
#include "driver/spi_master.h"
#include "esp_err.h"
#include "esp_lv_adapter_display.h"

#define PIECE (8 * 480 * 2) // bytes for 8 lines

esp_err_t __real_spi_bus_initialize(spi_host_device_t host, const spi_bus_config_t *config, spi_dma_chan_t dma);

// The linker sends all calls here, see CMakeLists.txt
esp_err_t __wrap_spi_bus_initialize(spi_host_device_t host, const spi_bus_config_t *config, spi_dma_chan_t dma)
{
    spi_bus_config_t limited = *config;
    if (limited.max_transfer_sz > PIECE) {
        limited.max_transfer_sz = PIECE;
    }
    return __real_spi_bus_initialize(host, &limited, dma);
}

// LVGL draws the screen in strips and blurs each one separately. The header of ui_page_push() is 92
// lines high and must fit into the first strip, or a line would show across it. The board package
// uses 50 lines and offers no setting.
#define STRIP 96

lv_display_t *__real_esp_lv_adapter_register_display(const esp_lv_adapter_display_config_t *config);

lv_display_t *__wrap_esp_lv_adapter_register_display(const esp_lv_adapter_display_config_t *config)
{
    esp_lv_adapter_display_config_t changed = *config;
    changed.profile.buffer_height = STRIP;
    return __real_esp_lv_adapter_register_display(&changed);
}
