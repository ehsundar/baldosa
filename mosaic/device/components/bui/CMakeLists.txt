idf_component_register(SRCS "src/bui.c" "src/bui_format.c" "fonts/bui_font_icons.c"
                       INCLUDE_DIRS "include"
                       PRIV_INCLUDE_DIRS "fonts"
                       REQUIRES ui espressif__cjson)
