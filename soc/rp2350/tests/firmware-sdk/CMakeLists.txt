# Unmodified pico-sdk example firmware for the RP2350 E2E tests.
#
# Built by essiun_testkit::firmware::build_pico_sdk_rp2350 using the
# pinned pico-sdk and pico-examples submodules. Configure flags:
#   -DPICO_PLATFORM=rp2350-arm-s -DPICO_BOARD=pico2 -DPICO_NO_PICOTOOL=1
# PICO_NO_PICOTOOL keeps the build offline: picotool only produces UF2 files
# and signatures, which the emulator does not need (it boots the ELF through
# the IMAGE_DEF block the SDK embeds in every image).
cmake_minimum_required(VERSION 3.13)

include($ENV{PICO_SDK_PATH}/external/pico_sdk_import.cmake)

project(essiun_sdk_firmware C CXX ASM)
set(CMAKE_C_STANDARD 11)
set(CMAKE_CXX_STANDARD 17)

pico_sdk_init()

set(PICO_EXAMPLES_PATH "${CMAKE_CURRENT_LIST_DIR}/../../../../third_party/pico-examples")
set(ESSIUN_EXAMPLE_hello_serial "${PICO_EXAMPLES_PATH}/hello_world/serial/hello_serial.c")
set(ESSIUN_EXAMPLE_blink "${PICO_EXAMPLES_PATH}/blink/blink.c")
set(ESSIUN_EXAMPLE_hello_timer "${PICO_EXAMPLES_PATH}/timer/hello_timer/hello_timer.c")
set(ESSIUN_EXAMPLE_hello_watchdog "${PICO_EXAMPLES_PATH}/watchdog/hello_watchdog/hello_watchdog.c")
foreach(name hello_serial blink hello_timer hello_watchdog)
  add_executable(${name} "${ESSIUN_EXAMPLE_${name}}")
  target_link_libraries(${name} pico_stdlib)
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endforeach()

add_executable(flash_program "${PICO_EXAMPLES_PATH}/flash/program/flash_program.c")
target_link_libraries(flash_program pico_stdlib hardware_flash)
pico_enable_stdio_uart(flash_program 1)
pico_enable_stdio_usb(flash_program 0)

add_executable(uart_advanced "${PICO_EXAMPLES_PATH}/uart/uart_advanced/uart_advanced.c")
target_link_libraries(uart_advanced pico_stdlib hardware_uart hardware_irq)
pico_enable_stdio_uart(uart_advanced 0)
pico_enable_stdio_usb(uart_advanced 0)

foreach(name hello_adc onboard_temperature)
  add_executable(${name} "${PICO_EXAMPLES_PATH}/adc/${name}/${name}.c")
  target_link_libraries(${name} pico_stdlib hardware_adc)
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endforeach()

add_executable(pwm_led_fade "${PICO_EXAMPLES_PATH}/pwm/led_fade/pwm_led_fade.c")
target_link_libraries(pwm_led_fade pico_stdlib hardware_pwm hardware_irq)
pico_enable_stdio_uart(pwm_led_fade 1)
pico_enable_stdio_usb(pwm_led_fade 0)
