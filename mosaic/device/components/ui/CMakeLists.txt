file(GLOB fonts "fonts/*.c")
idf_component_register(SRCS "src/ui.c" "src/ui_nav.c" "src/ui_controls.c" "src/ui_blur.c" "src/ui_list.c" "src/ui_display.c" "src/ui_keyboard.c" ${fonts}
                       INCLUDE_DIRS "include"
                       REQUIRES lvgl__lvgl)
