# Shared setup for every app. Include it from an app's CMakeLists.txt just before project().
set(MOSAIC_ROOT "${CMAKE_CURRENT_LIST_DIR}/..")

# Board defaults first, then the app's own overrides if it has any.
set(SDKCONFIG_DEFAULTS "${CMAKE_CURRENT_LIST_DIR}/sdkconfig.defaults")
if(EXISTS "${CMAKE_SOURCE_DIR}/sdkconfig.defaults")
    list(APPEND SDKCONFIG_DEFAULTS "${CMAKE_SOURCE_DIR}/sdkconfig.defaults")
endif()

# Code shared between apps goes in /components.
if(EXISTS "${MOSAIC_ROOT}/components")
    list(APPEND EXTRA_COMPONENT_DIRS "${MOSAIC_ROOT}/components")
endif()

include($ENV{IDF_PATH}/tools/cmake/project.cmake)
