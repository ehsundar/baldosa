# exports.S lists everything apps may use. It is generated from the headers and libraries.
set(exports "${CMAKE_CURRENT_BINARY_DIR}/exports.S")
idf_component_register(SRCS "main.c" "boot.c" "runtime.c" "template.c" "system.c" "notify.c" "packages.c" "sync.c" "update.c" "net.c" "listen.c" "pieces.c" "idle.c" "power.c" "wifi.c" "zone.c" "timekeeper.c" "server.c" "public.c"
                            "account.c" "manifest.c" "apps.c" "loader.c" "tile.c" "splash.c" "wordmark.c" "${exports}"
                       INCLUDE_DIRS "."
                       PRIV_REQUIRES box bui ui webp esp_timer esp_http_client esp_app_format app_update mbedtls)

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

    # Native modules have to be signed with the other half of this
    target_add_binary_data(${COMPONENT_LIB} "${root}/signing-key.pub.der" BINARY)

    # The system's own apps, so that the device works before it has seen the bucket (packages.c)
    foreach(name home store settings)
        set(app "${root}/../apps/${name}")
        set(package "${CMAKE_CURRENT_BINARY_DIR}/${name}.json")
        add_custom_command(OUTPUT "${package}"
            COMMAND python "${root}/board/pack.py" "${app}" "${package}"
            DEPENDS "${root}/board/pack.py" "${app}/app.json" "${app}/icon.png"
            VERBATIM)
        target_add_binary_data(${COMPONENT_LIB} "${package}" BINARY)
    endforeach()
endif()
