# exports.S lists everything apps may use. It is generated from the headers and libraries.
set(exports "${CMAKE_CURRENT_BINARY_DIR}/exports.S")
idf_component_register(SRCS "main.c" "manifest.c" "apps.c" "loader.c" "store.c" "home.c" "app_page.c"
                            "settings_page.c" "account.c" "tile.c" "${exports}"
                       INCLUDE_DIRS "."
                       PRIV_REQUIRES box bui ui esp_timer esp_http_client esp_app_format mbedtls)

if(NOT CMAKE_BUILD_EARLY_EXPANSION)
    set(root "${CMAKE_CURRENT_LIST_DIR}/../..")
    idf_component_get_property(lvgl lvgl__lvgl COMPONENT_LIB)
    idf_component_get_property(lvgl_dir lvgl__lvgl COMPONENT_DIR)
    add_custom_command(OUTPUT "${exports}"
        COMMAND python "${root}/board/exports.py" "${CMAKE_NM}" "$<TARGET_FILE:${lvgl}>" "${lvgl_dir}"
                "${root}/components/ui/include/ui.h" "${root}/components/box/include/box.h"
                "${CMAKE_CURRENT_LIST_DIR}/exports.txt" "${exports}"
        DEPENDS ${lvgl} "${root}/board/exports.py" "${root}/components/ui/include/ui.h"
                "${root}/components/box/include/box.h" "${CMAKE_CURRENT_LIST_DIR}/exports.txt"
        VERBATIM)

    foreach(name store settings)
        set(icon "${CMAKE_CURRENT_BINARY_DIR}/${name}.rgb565")
        add_custom_command(OUTPUT "${icon}"
            COMMAND python "${root}/board/icon.py" "${CMAKE_CURRENT_LIST_DIR}/icons/${name}.png" "${icon}"
            DEPENDS "${root}/board/icon.py" "${CMAKE_CURRENT_LIST_DIR}/icons/${name}.png"
            VERBATIM)
        target_add_binary_data(${COMPONENT_LIB} "${icon}" BINARY)
    endforeach()
endif()
