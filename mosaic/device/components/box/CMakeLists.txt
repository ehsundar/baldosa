idf_component_register(SRCS "src/box.c" "src/box_store.c" "src/box_sound.c" "src/box_clock.c" "src/box_screen.c"
                            "src/box_key.c" "src/box_battery.c" "src/box_settings.c" "src/box_console.c"
                       INCLUDE_DIRS "include"
                       REQUIRES ui
                       PRIV_REQUIRES waveshare__esp32_s3_touch_amoled_2_16 nvs_flash esp_app_format esp_timer
                                     esp_driver_gpio esp_driver_i2c esp_driver_usb_serial_jtag)
