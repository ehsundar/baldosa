// LVGL's memory. Pages are made of thousands of small pieces, which malloc() would take from internal RAM: a page with 60
// rows left so little that Wi-Fi stopped the device. In PSRAM there is room for them, and drawing is as quick.
#include "esp_heap_caps.h"
#include "lvgl.h"

#define KIND (MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT)

void lv_mem_init(void) {}
void lv_mem_deinit(void) {}
lv_mem_pool_t lv_mem_add_pool(void *memory, size_t size) { return NULL; }
void lv_mem_remove_pool(lv_mem_pool_t pool) {}

void *lv_malloc_core(size_t size) { return heap_caps_malloc(size, KIND); }
void *lv_realloc_core(void *memory, size_t size) { return heap_caps_realloc(memory, size, KIND); }
void lv_free_core(void *memory) { heap_caps_free(memory); }

void lv_mem_monitor_core(lv_mem_monitor_t *monitor) {}
lv_result_t lv_mem_test_core(void) { return LV_RESULT_OK; }
