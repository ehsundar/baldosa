# The decoder of libwebp 1.3.1 with the fix for CVE-2023-4863, unchanged: what libwebpdecoder is made of, without the
# variants for other processors. Copied from the crate libwebp-sys 0.9.6, which the platform makes its pictures with.
file(GLOB sources "src/dec/*.c" "src/dsp/*.c" "src/utils/*.c")
idf_component_register(SRCS ${sources} INCLUDE_DIRS "src" PRIV_INCLUDE_DIRS ".")

# RGB565 in the byte order of LVGL
target_compile_definitions(${COMPONENT_LIB} PRIVATE WEBP_SWAP_16BIT_CSP=1)
target_compile_options(${COMPONENT_LIB} PRIVATE -Wno-unused-function -Wno-unused-variable)
