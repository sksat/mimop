cmake_minimum_required(VERSION 3.17)
include($ENV{PICO_SDK_PATH}/external/pico_sdk_import.cmake)
project(mimop_usb C CXX ASM)
pico_sdk_init()

set(examples "${CMAKE_CURRENT_LIST_DIR}/../../../../third_party/pico-examples")
add_executable(hello_usb "${examples}/hello_world/usb/hello_usb.c")
target_link_libraries(hello_usb pico_stdlib)
pico_enable_stdio_uart(hello_usb 0)
pico_enable_stdio_usb(hello_usb 1)

set(cdc "${PICO_SDK_PATH}/lib/tinyusb/examples/device/cdc_dual_ports/src")
add_executable(cdc_dual_ports "${cdc}/main.c" "${cdc}/usb_descriptors.c")
target_include_directories(cdc_dual_ports PRIVATE "${cdc}")
target_link_libraries(cdc_dual_ports pico_stdlib tinyusb_device tinyusb_board)

# Direct ELF has no mask ROM for the SDK's flash ID and math/memory calls.
set_source_files_properties("${PICO_SDK_PATH}/src/rp2_common/pico_unique_id/unique_id.c"
  PROPERTIES COMPILE_OPTIONS "-UPICO_NO_FLASH;-DPICO_NO_FLASH=1")
foreach(target hello_usb cdc_dual_ports)
  pico_set_float_implementation(${target} compiler)
  pico_set_double_implementation(${target} compiler)
  pico_set_mem_ops_implementation(${target} compiler)
  pico_set_bit_ops_implementation(${target} compiler)
endforeach()
