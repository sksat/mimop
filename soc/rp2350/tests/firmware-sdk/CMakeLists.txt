# Unmodified pico-sdk example firmware for the RP2350 E2E tests.
#
# Built by mimop_testkit::firmware::build_pico_sdk_rp2350 using the
# pinned pico-sdk and pico-examples submodules. Configure flags:
#   -DPICO_PLATFORM=rp2350-arm-s -DPICO_BOARD=pico2 -DPICO_NO_PICOTOOL=1
# PICO_NO_PICOTOOL keeps the build offline: picotool only produces UF2 files
# and signatures, which the emulator does not need (it boots the ELF through
# the IMAGE_DEF block the SDK embeds in every image).
cmake_minimum_required(VERSION 3.13)

include($ENV{PICO_SDK_PATH}/external/pico_sdk_import.cmake)

project(mimop_sdk_firmware C CXX ASM)
set(CMAKE_C_STANDARD 11)
set(CMAKE_CXX_STANDARD 17)

pico_sdk_init()

set(PICO_EXAMPLES_PATH "${CMAKE_CURRENT_LIST_DIR}/../../../../third_party/pico-examples")
set(MIMOP_EXAMPLE_hello_serial "${PICO_EXAMPLES_PATH}/hello_world/serial/hello_serial.c")
set(MIMOP_EXAMPLE_blink "${PICO_EXAMPLES_PATH}/blink/blink.c")
set(MIMOP_EXAMPLE_hello_timer "${PICO_EXAMPLES_PATH}/timer/hello_timer/hello_timer.c")
set(MIMOP_EXAMPLE_hello_watchdog "${PICO_EXAMPLES_PATH}/watchdog/hello_watchdog/hello_watchdog.c")
set(MIMOP_EXAMPLE_hello_gpio_irq "${PICO_EXAMPLES_PATH}/gpio/hello_gpio_irq/hello_gpio_irq.c")
foreach(name hello_gpio_irq hello_serial blink hello_timer hello_watchdog)
  add_executable(${name} "${MIMOP_EXAMPLE_${name}}")
  target_link_libraries(${name} pico_stdlib)
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endforeach()

add_executable(flash_program "${PICO_EXAMPLES_PATH}/flash/program/flash_program.c")
target_link_libraries(flash_program pico_stdlib hardware_flash)
pico_enable_stdio_uart(flash_program 1)
pico_enable_stdio_usb(flash_program 0)

add_executable(hello_interp EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/interp/hello_interp/hello_interp.c")
target_link_libraries(hello_interp pico_stdlib hardware_interp)
if(PICO_RP2040)
  pico_set_bit_ops_implementation(hello_interp compiler)
  pico_set_mem_ops_implementation(hello_interp compiler)
  pico_set_float_implementation(hello_interp compiler)
  pico_set_double_implementation(hello_interp compiler)
endif()
pico_enable_stdio_uart(hello_interp 1)
pico_enable_stdio_usb(hello_interp 0)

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

function(pio_fixture name source program)
  add_executable(${name} EXCLUDE_FROM_ALL "${source}")
  get_filename_component(program "${program}" ABSOLUTE)
  pico_generate_pio_header(${name} "${program}")
  target_link_libraries(${name} pico_stdlib hardware_pio)
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endfunction()

if(PICO_BOARD STREQUAL "pico2")
  set(rx "${PICO_EXAMPLES_PATH}/pio/uart_rx")
  pio_fixture(uart_rx_intr "${rx}/uart_rx_intr.c" "${rx}/uart_rx.pio")
  target_link_libraries(uart_rx_intr pico_multicore pico_async_context_threadsafe_background)

  pio_fixture(pio_v1 pio_v1.c pio_v1.pio)
  pio_fixture(sdk_encodings sdk_encodings.c "${PICO_SDK_PATH}/test/pio_encoding_test/encodings.pio")
  pico_generate_pio_header(sdk_encodings "${PICO_SDK_PATH}/tools/pioasm/test/amethyst.pio")
elseif(PICO_BOARD STREQUAL "weact_studio_rp2350b_core")
  pio_fixture(gpio_base gpio_base.c gpio_base.pio)
  pico_generate_pio_header(gpio_base "${PICO_SDK_PATH}/tools/pioasm/test/amethyst.pio")
endif()

foreach(name control_blocks sniff_crc channel_irq hello_dma)
  add_executable(${name} "${PICO_EXAMPLES_PATH}/dma/${name}/${name}.c")
  target_link_libraries(${name} pico_stdlib hardware_dma)
  # DirectElf has no RP2040 boot ROM function table.
  if(PICO_RP2040)
    pico_set_bit_ops_implementation(${name} compiler)
    pico_set_mem_ops_implementation(${name} compiler)
    pico_set_float_implementation(${name} compiler)
    pico_set_double_implementation(${name} compiler)
  endif()
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endforeach()
target_link_libraries(channel_irq hardware_irq hardware_pio)
pico_generate_pio_header(channel_irq "${PICO_EXAMPLES_PATH}/dma/channel_irq/pio_serialiser.pio")

add_executable(scan10 EXCLUDE_FROM_ALL scan10.c)
foreach(name slave_mem_i2c bus_scan scan10)
  if(NOT TARGET ${name})
    add_executable(${name} EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/i2c/${name}/${name}.c")
  endif()
  target_link_libraries(${name} pico_stdlib hardware_i2c pico_i2c_slave)
  if(PICO_RP2040)
    pico_set_bit_ops_implementation(${name} compiler)
    pico_set_mem_ops_implementation(${name} compiler)
    pico_set_float_implementation(${name} compiler)
    pico_set_double_implementation(${name} compiler)
  endif()
  pico_enable_stdio_uart(${name} 1)
  pico_enable_stdio_usb(${name} 0)
endforeach()

add_executable(bootsel_irq EXCLUDE_FROM_ALL bootsel_irq.c)
target_link_libraries(bootsel_irq pico_stdlib hardware_irq)

add_executable(dormant_pin EXCLUDE_FROM_ALL dormant_pin.c)
target_link_libraries(dormant_pin pico_stdlib hardware_clocks hardware_pll hardware_xosc)
if(PICO_RP2040)
    add_executable(rtc_alarm EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/rtc/rtc_alarm/rtc_alarm.c")
    target_link_libraries(rtc_alarm pico_stdlib hardware_rtc)
endif()

add_executable(pwm_dma_fade pwm_dma_fade.c)
target_link_libraries(pwm_dma_fade pico_stdlib hardware_pwm hardware_dma)

if(PICO_RP2350)
  add_executable(dvi_out_hstx_encoder EXCLUDE_FROM_ALL
    "${PICO_EXAMPLES_PATH}/hstx/dvi_out_hstx_encoder/dvi_out_hstx_encoder.c")
  target_include_directories(dvi_out_hstx_encoder PRIVATE
    "${PICO_EXAMPLES_PATH}/hstx/dvi_out_hstx_encoder/images")
  target_link_libraries(dvi_out_hstx_encoder pico_stdlib hardware_dma pico_multicore)
endif()

if(PICO_BOARD STREQUAL "pico2")
  foreach(mode sleep dormant pstate)
    foreach(source gpio timer)
      set(name low_power_${mode}_${source})
      add_executable(${name} EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/low_power/low_power_${mode}/${name}.c")
      target_link_libraries(${name} pico_stdlib pico_low_power pico_status_led)
      pico_enable_stdio_uart(${name} 1)
      pico_enable_stdio_usb(${name} 0)
      if(mode STREQUAL "pstate")
        pico_set_persistent_data_loc(${name} 0x20040000)
      endif()
    endforeach()
  endforeach()
endif()

add_executable(narrow_io_write EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/system/narrow_io_write/narrow_io_write.c")
target_link_libraries(narrow_io_write pico_stdlib)

if(PICO_RP2350)
  add_executable(hello_otp EXCLUDE_FROM_ALL "${PICO_EXAMPLES_PATH}/otp/hello_otp/hello_otp.c")
  target_link_libraries(hello_otp pico_stdlib)
  pico_enable_stdio_uart(hello_otp 1)
  pico_enable_stdio_usb(hello_otp 0)
endif()
