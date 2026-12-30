#!/bin/sh
set -eu
cd "$(dirname "$0")/../../../.."
drivers=${HAL_STM32:-third_party/zephyr-modules/hal_stm32}/stm32cube/stm32h7xx/drivers
arm-none-eabi-gcc -mcpu=cortex-m7 -mthumb -Os -nostartfiles -ffunction-sections \
    -DSTM32H743xx -DUSE_HAL_DRIVER -I"$drivers/include" \
    -Ithird_party/cmsis-6/CMSIS/Core/Include -Ithird_party/cmsis-device-h7/Include \
    -Wl,-e,boot,--gc-sections,-u,vectors,--section-start=.vectors=0x08000000,-Ttext=0x08000400,-Tdata=0x20000000 \
    soc/stm32h743/tests/rtc-hal/main.c "$drivers/src/stm32h7xx_hal_rtc.c" \
    "$drivers/src/stm32h7xx_hal_rtc_ex.c" -o "$1"
