# Nucleo-H743ZI2 and Nucleo-H753ZI

Both boards use MB1364. Select `nucleo-h743zi2` for STM32H743ZITx or
`nucleo-h753zi` for STM32H753ZITx (rev V). The H753 exposes IRQ 79
(CRYP) and shares IRQ 80 between HASH and RNG. H753 models both
peripherals with word-wide registers, interrupts and DMA1/2 via DMAMUX1
(requests 76 and 77 for CRYP, 78 for HASH). H743 has neither peripheral.
Both parts report device ID 0x450 and use the same GDB memory map.

UM2407 §§6–7 defaults to the ST-LINK V3
8 MHz MCO on PH0 in bypass mode (SB45 ON, SB3/SB4 OFF). The 32.768 kHz LSE
crystal is fitted. With PWR_CR1.DBP set, enabling LSE in RCC_BDCR makes
LSERDY visible immediately. RTC registers remain unmodelled.

UART 0 is USART3 on PD8/PD9 AF7. B1 drives PC13 high against the pull-down.
The 64-bit board GPIO interface covers PA–PD. The generic LED indicator shows
LD1. The board's leds() method returns LD1 green PB0, LD2 yellow PE1 and
LD3 red PB14 in order, all active high. RTT scans 128 KiB of DTCM first,
then 512 KiB of AXI SRAM.

### Analog inputs

Each of the 28 analog pins has one channel number, whichever ADC converts it.
Voltages range from 0 to 3.3 V, and unset inputs read zero.

| Channel | Pin |
|---|---|
| 2–19 | The input with that number on ADC1: PF11, PA6, PC4, PB1, PF12, PA7, PC5, PB0, PC0, PC1, PC2, PC3, PA2, PA3, PA0, PA1, PA4, PA5 |
| 22–29 | ADC3 inputs 2–9: PF9, PF7, PF5, PF3, PF10, PF8, PF6, PF4 |
| 30, 31 | ADC2 inputs 2 and 6: PF13, PF14 |

The Arduino pins A0–A5 are channels 15, 10, 13, 5, 12 and 26.
Channels 12 and 13 are the package pins PC2_C and PC3_C. ADC3 converts them
directly as its inputs 0 and 1, and ADC1 and ADC2 through the switches that
SYSCFG_PMCR closes after reset.

### Running firmware

Run an ELF with `mimop run firmware.elf --board nucleo-h743zi2` or
`mimop run firmware.elf --board nucleo-h753zi`.
Link the vector table at `0x08000000`. Address zero is ITCM RAM. The board
starts on the 64 MHz HSI and supports PLL1 up to 480 MHz at VOS0.

B1 supports polling and EXTI13 via EXTI15_10. GPIO edges can also wake WFE.
PLL1–3 support fractional N. TIM1–8 and TIM12–17 support update interrupts.
Timers with channels support capture, compare and PWM on GPIO alternate
functions. LPTIM, HRTIM and timer DMA remain unmodelled. MPU accesses
halt execution. FPv5-D16 runs bit-exact double-precision arithmetic.
Cache maintenance validates set/way operands and adds no timing cost.
The stm32h7xx-hal `serial` test uses USART3 on PC10/PC11, so its output is
visible at the peripheral but does not reach the virtual COM port.

Use `attach_spi_component` on SPI1–6 or `attach_i2c_component` on I2C1–4.
Both connect directly to a controller instance and survive MCU reset.
SPI CS follows an active-low GPIO pad, or stays selected with `None`.
SPI1–6 drive hardware NSS on any configured NSS pad in the LQFP144 package
(see `spi::NSS_PINS`). In master mode with SSOE set and SSM clear, NSS stays
active while CSTART is set. SSIOP selects the active level. The model omits
SSOM pulses between frames and MSSI/MIDI edge timing.

SPI1–3 start with PLL1 Q selected,
so transfers wait for an enabled kernel source. SPI4–6 support up to 16 bits
per frame and SPI1–3 support up to 32.

DMA1 and DMA2 each have eight streams for memory copies and DMAMUX1
pass-through USART, SPI1–5, I2C1–3 and ADC requests. USART3 uses request 45
for RX and 46 for TX. BDMA uses DMAMUX2 for LPUART1, SPI6, I2C4 and ADC3.
Use SRAM4 at `0x38000000` for BDMA buffers.

Place DMA1 and DMA2 buffers in AXI SRAM or SRAM1–4. DMA can read
flash but not write it. Either TCM causes a transfer error. Coherent memory can hide missing
cache maintenance.
FMC registers allow ST's SystemInit to disable bank 1. External memory
accesses and bank enables halt execution.

The CMSIS test builds ST's GCC startup and SystemInit with CMSIS 6,
arm-none-eabi-gcc and newlib nano/libm. The HAL DMA example uses deterministic
RNG test data. The EXTI test connects B1 to PC5 with a simulated jumper.
The upstream fractional PLL example requests out-of-range Q/R dividers on
rev V, so a companion fixture checks PLL2P with those outputs omitted.

The local HAL `cache480` fixture enables both caches through cortex-m,
selects VOS0 at 480 MHz, prints on the VCP and blinks LD1 with SysTick.
The `firmware-embassy` workspace uses embassy-stm32 0.6.0 and AXI SRAM.
`blinky` and `blinky480` use TIM2 for 10 ms delays at 64 and 480 MHz.
`button_exti` toggles LD1 on each B1 press. `usart` and `usart_dma` send
`hello` and echo incoming bytes at 115200 baud. The DMA example uses
DMA1 streams 0 (TX) and 1 (RX). Tests check defmt timestamps over RTT,
VCP frame times, LD1 transitions and WFE fast-forwarding.

The H753 [`crypto_firmware`](../nucleo-h753zi/tests/crypto_firmware.rs) test compares USART3 output from
`firmware-embassy-crypto` against fixed SHA-256, HMAC-SHA-256, AES-CBC
decryption, CTR and GCM vectors in blocking and DMA modes. GCM includes
15 bytes of AAD and a 23-byte payload. The blocking HASH test interleaves
two contexts. In embassy-stm32 0.6.0 the async HASH helper supplies a word
count as a byte slice length, so the fixture uses Embassy's DMA channel
directly for HASH. The CBC driver prepares a decryption key in both
directions. The CCM driver waits for an empty input FIFO before enabling
CRYP to consume B0, so the fixture omits CCM. It also keeps the
padding length of a partial GCM block for the next message, so the fixture
makes a new driver for each pass. Zephyr's AES ztest covers CCM
through ST's HAL.

Hubris demo tests cover both boards' task startup, Ethernet and LD1. An
H753 image runs Hubris's own HASH driver.
The kernel test images use Hiffy's mailbox. Each suite result is printed
with the name from the guest's `TESTS` table.

The icount workload `stm32h743/fp64_loop/run_until` runs 2,000,000 ticks
of exact double-precision arithmetic and signed integer conversions.
