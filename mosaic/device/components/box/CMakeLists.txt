idf_component_register(SRCS "src/box.c" "src/box_store.c" "src/box_sound.c" "src/box_clock.c" "src/box_screen.c"
                            "src/box_key.c" "src/box_battery.c" "src/box_settings.c" "src/box_console.c"
                            "src/box_home.c" "src/box_touch.c" "src/box_wifi.c" "src/box_display.c"
                            "src/box_event.c" "src/box_file.c" "src/box_memory.c" "src/box_motion.c" "src/motion.c" "src/box_microphone.c"
                       INCLUDE_DIRS "include"
                       REQUIRES ui
                       PRIV_REQUIRES waveshare__esp32_s3_touch_amoled_2_16 nvs_flash esp_timer esp_wifi esp_netif esp_event
                                     esp_driver_gpio esp_driver_i2c esp_driver_spi esp_driver_usb_serial_jtag
                                     esp_driver_sdmmc sdmmc fatfs)

# See box_memory.c
target_link_libraries(${COMPONENT_LIB} INTERFACE "-u lv_malloc_core")

# See box_display.c
target_link_libraries(${COMPONENT_LIB} INTERFACE "-Wl,--wrap=spi_bus_initialize" "-u __wrap_spi_bus_initialize"
                      "-Wl,--wrap=esp_lv_adapter_register_display" "-u __wrap_esp_lv_adapter_register_display")
