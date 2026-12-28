# essiun

[![CI](https://github.com/sksat/essiun/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/essiun/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/essiun.svg)](https://crates.io/crates/essiun)
[![docs.rs](https://img.shields.io/docsrs/essiun-core)](https://docs.rs/essiun-core)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/sksat/essiun/blob/main/LICENSE)

A multi-architecture microcontroller emulator written in Rust. It runs as a
native CLI and in the browser via WebAssembly.

essiun emulates real microcontroller boards at the instruction level. All
timing is virtual, so a run is deterministic: the same firmware and the same
inputs produce the same trace every time. That makes it usable as a CI test
harness for firmware as well as an interactive tool.

**Try it in the browser: <https://sksat.github.io/essiun/>** (load an ELF or
try a bundled sample, watch UART / RTT output and the board's LEDs/GPIO, and
use Reset to restart firmware). The [Quick start](#quick-start) below also
builds firmware you can load there.

> **Status: early development (0.x).** The emulated hardware is incomplete
> (see the support matrix below) and the Rust APIs of the library crates will
> change between minor versions. The design document,
> [DESIGN.md](https://github.com/sksat/essiun/blob/main/DESIGN.md), is written
> in Japanese and is the primary source of truth for architecture and
> specifications.

## Supported targets

| SoC | CPU emulated | Boards (`--board`) |
|---|---|---|
| RP2040 | 2× Cortex-M0+ (ARMv6-M) | Raspberry Pi Pico (`pico`), Seeeduino XIAO RP2040 (`xiao-rp2040`) |
| RP2350 | 2× Cortex-M33 (ARMv8-M Mainline), ARM mode only. **RISC-V (Hazard3) is not supported yet.** | Raspberry Pi Pico 2 (`pico2`), Seeeduino XIAO RP2350 (`xiao-rp2350`) |
| ATmega328P | AVR (8-bit) | Arduino UNO (`arduino-uno`) |
| STM32F411RE | Cortex-M4F | Nucleo-F411RE (`nucleo-f411re`) |
| STM32F446RE | Cortex-M4F | Nucleo-F446RE (`nucleo-f446re`) |
| STM32F103C8 | Cortex-M3 | Blue Pill (`blue-pill`) |
| STM32H743ZI | Cortex-M7 | Nucleo-H743ZI2 (`nucleo-h743zi2`) |
| STM32H753ZI | Cortex-M7 | Nucleo-H753ZI (`nucleo-h753zi`) |
| STM32G071RB | Cortex-M0+ (ARMv6-M) | Nucleo-G071RB (`nucleo-g071rb`) |
| STM32L476RG | Cortex-M4F (ARMv7E-M) | Nucleo-L476RG (`nucleo-l476rg`) |

### Support matrix

The summary below is condensed from DESIGN.md (§6, §10.7–10.9, §10.13–10.19, §14). "Not
HIL-verified" means the behaviour follows the datasheet / architecture
reference and is pinned by tests, but has not been compared against real
silicon yet (hardware-in-the-loop testing is planned).

**RP2040** (most complete target)

- Embassy support: `embassy-rp` 0.10.0 on Raspberry Pi Pico runs the thread
  executor, `embassy-time` 0.5.1 alarms, GPIO output, blocking UART and
  interrupt-driven `BufferedUart` in end-to-end fixtures, at the baud rate
  the firmware programs from the modelled clock tree. Start-up honours the
  128 ms XOSC delay embassy-rp configures. Flash/ROM-function APIs, USB,
  multicore and async DMA UART are untested or unsupported (boot2 and the
  boot ROM are not executed); RP2350 Embassy firmware is not yet supported.
  `essiun run --verbose` lists where the model was more lenient than
  silicon (for example, ungated RESETS).

- CPU: ARMv6-M Thumb instructions, unprivileged Thread mode and an 8-region
  PMSAv6 MPU per core. BKPT acts as a NOP unless the semihosting runner
  intercepts it. Both cores support the SIO
  inter-core FIFO, hardware spinlocks and the core1 boot-ROM launch
  handshake (pico-sdk `multicore_launch_core1` works unmodified).
- Exceptions: NVIC plus the ARMv6-M system exceptions: SVCall, PendSV,
  per-core SysTick, NMI pending and HardFault delivery for architectural
  faults (MPU and privilege violations, undefined instructions, unaligned
  accesses, invalid Thumb state or EXC_RETURN, SVC that cannot preempt).
  Lockup halts the emulator.
  `WFI` sleeps until an exception is pending. `--fault-policy halt` stops
  before delivery instead.
- FreeRTOS: FreeRTOS-Kernel V11.3.3 with the generic `GCC/ARM_CM0` port runs
  single-core on RP2040 (tasks, queues, mutexes, software timers, task
  notifications from ISRs, idle `WFI`) as an end-to-end test subject. The
  upstream RP2040 SMP port (`configNUMBER_OF_CORES = 2`) also runs on both
  cores: pinned and floating tasks, runtime affinity changes, cross-core
  yields over the SIO FIFO IRQs, SMP spinlock critical sections and per-core
  idle `WFI`, with `step_one` and `run_until` replays compared bit for bit.
- Peripherals: NVIC, SIO/GPIO, UART (PL011), SPI (PL022), I2C (DW_apb_i2c),
  TIMER, PWM, ADC, RTC, DMA (DREQ pacing, CHAIN_TO, CHAN_ABORT and
  zero-length transfers), PIO (both blocks, all state machines).
- WATCHDOG: timeout and forced reset, persistent scratch registers, and the
  RP2040-E1 double decrement. Host `reset` input on Pico and XIAO RP2040
  drives the RUN pin and restarts firmware.
- Debugging: GDB remote protocol server, SEGGER RTT and defmt log decoding,
  a Black Magic Probe–compatible remote server so `probe-rs run` / `attach`
  work against the emulator.
- Limitations: bus errors on unmapped or unmodelled addresses, and during
  exception stacking, halt the emulator instead of raising HardFault;
  fetches from the default map's Execute Never (XN) regions raise HardFault
  (`0x4000_0000`–`0x5FFF_FFFF` and `0xA000_0000` and above).
  `AIRCR.SYSRESETREQ` halts (not modelled); SysTick's external reference
  clock is a fixed 1 µs grid; `SCR.SEVONPEND` / `SLEEPONEXIT` have no
  effect; no tail-chaining (an exception return and the next entry happen
  on the same tick instead); no USB device emulation; direct boot starts at the
  ELF vector table with XIP already configured; optional `--boot rom-flash`
  executes a user supplied RP2040 mask ROM (the official B0/B1/B2 release
  images are pinned by SHA-256) and boot2; clocks are stubs.

**RP2350** (ARM configuration, in progress)

- CPU: Cortex-M33 Thumb-2 including the DSP extension and the single-precision
  FPU (FPv5-SP, with lazy FP context stacking), ARMv8-M exception model
  (HardFault/UsageFault/BusFault/MemManage, NMI, SysTick, PendSV, BASEPRI /
  FAULTMASK, WFI/WFE), dual core, global exclusive monitor.
- Peripherals: SIO (48 GPIOs, FIFO, spinlocks), IO_BANK0, UART0/1, SPI0/1,
  I2C0/1, PWM, ADC, TIMER0/1, DMA (16 channels, CHAIN_TO, CHAN_ABORT and
  zero-length transfers), PIO
  (three blocks; partial, see below), HSTX raw path, and the GPIO /
  redundancy (RCP) / double precision (DCP, a subset of operations)
  coprocessors.
- PIO: the state machines run the RP2040 instruction set with FIFOs,
  side-set, pin output through the GPIO function select, and DMA DREQ
  pacing. The RP2350 additions (the new instructions and their encodings,
  `GPIOBASE` for GPIO 16–47, RX FIFO random access) are not implemented, and
  pin input (`IN PINS`, `MOV PINS`, `WAIT PIN`) has no RP2350 end-to-end
  tests yet.
- pico-sdk: unmodified pico-sdk 2.3.1 firmware (Arm Secure build) boots
  from its IMAGE_DEF the way the boot ROM does. The pico-examples
  `hello_serial`, `blink`, `hello_timer`, `hello_adc`,
  `onboard_temperature` and `pwm_led_fade` run to completion on Pico 2 and
  XIAO RP2350. A separate `spi_dma_loopback` firmware tests DMA-paced SPI.
  The system-control blocks that `runtime_init` touches are
  modelled: RESETS, CLOCKS (including the FC0 frequency counter), XOSC,
  PLL_SYS/USB, TICKS, WATCHDOG (it halts on expiry, with no reset), PSM,
  PADS, IO_QSPI, SYSINFO (reports A4 silicon), SYSCFG, BOOTRAM, and the
  USBCTRL registers. CPU, TIMER and SysTick run at a fixed 150 MHz / 1 µs.
  `--verbose` prints every place where the model is more permissive than
  silicon as `model leniency:`.
- FreeRTOS: FreeRTOS-Kernel V11.3.3 with the generic `GCC/ARM_CM33_NTZ`
  port runs single-core on RP2350 (Secure state only, FPU with lazy
  stacking, BASEPRI critical sections, PSPLIM task stack limits with
  stack-overflow delivery as UsageFault) as an end-to-end test subject,
  without pico-sdk. SMP, the Raspberry Pi fork's `RP2350_ARM_NTZ` port and
  the pico-sdk FreeRTOS integration are not tested yet.
- DirectElf boot ROM: high-level emulation. The function table and lookup
  helpers are present, and `bootrom_state_reset` is implemented. Calling any
  other ROM function (flash erase/program, reboot, `get_sys_info`, ...)
  halts with the function's name. RomFlash runs the user-supplied real
  A2/A3/A4 ROM through QMI and SPI NOR flash, including ROM flash functions
  and core 1 launch. USB boot remains unsupported.
- Not yet implemented: Hazard3 RISC-V cores and mixed-architecture
  configurations; Non-secure execution, OTP programming and SAU /
  ACCESSCTRL access enforcement (RomFlash runs Secure Arm images);
  HSTX TMDS encoding; the CLI's `--gdb` and `--bmp` debug options (`--rtt`
  works).
- Not HIL-verified: several fault-status corner cases, DCP inferred status /
  register layouts, RCP delay cycles, HSTX timing details. DESIGN.md §14.3
  (row R-4) lists each one.

**ATmega328P**

- CPU: the AVR instruction set of the ATmega328P (all decoded instruction
  forms covered by executable specs).
- Peripherals: GPIO (PORTB/C/D), USART0 (TX/RX), Timer0/1/2, ADC, SPI, TWI
  (I2C), EEPROM, INT0/1 and PCINT external interrupts, analog comparator,
  watchdog. Real Arduino sketches built with PlatformIO (Arduino core,
  `Wire`, `EEPROM`, `<avr/wdt.h>`) run in CI.
- Limitations: no bootloader (optiboot) emulation, firmware is loaded
  directly into flash; the ATmega16U2 USB-serial bridge is not emulated
  (USART0 is observed directly); the ADC auto-trigger supports Free Running
  mode only (the timer, comparator and INT0 trigger sources are not
  modelled); the CLI's `--gdb`, `--bmp` and `--rtt` options are not available
  on this board.

**STM32F411RE / Nucleo-F411RE**

- CPU: Cortex-M4F with HSI 16 MHz and modelled PLL clocking; the board has
  no HSE. Firmware input is ELF only. Exception delivery covers faults, SVC,
  PendSV, SysTick interrupts and lazy FP stacking; NVIC supports 56 SVD IRQ
  positions plus FPU position 81 (its interrupt source is not wired).
- Peripherals: GPIO A–E/H, RCC, FLASH, DBGMCU, USART1/2/6 with IRQs,
  EXTI/SYSCFG, PWR, TIM1–5/9–11 with PWM/output compare and input capture
  on AF pins (including TIM1 MOE/OSSI/OSSR off-state control for outputs),
  ADC1 regular conversions (single,
  continuous, scan and discontinuous; EOC/OVR/AWD and IRQ18), and DMA1/DMA2
  (USART and ADC1 DMA2 stream 0/4 requests, and DMA2 memory-to-memory;
  transfers take zero time, so FIFO thresholds and FEIF/DMEIF are not
  modelled). SPI1–5 and I2C1–3 run as seven-bit masters with DMA and
  interrupts; test and host code attach SPI/I2C device models
  (`attach_spi_device`, `attach_i2c_device`) directly to an instance, with
  an optional GPIO chip select (on every STM32 board, a floating or
  analog-mode chip-select pin counts as deselected, as a board pull-up would
  make it). Timer update and capture/compare events can request DMA, and
  timer TRGO, capture/compare and EXTI11 can trigger regular ADC
  conversions. LD2 is PA5, B1 is PC13 on EXTI15_10, and
  virtual COM is USART2 on PA2/PA3. WFI/WFE sleep fast-forwards to events;
  FreeRTOS ARM_CM4F runs in an E2E test. `run_until` fast-forwards
  status-register polling loops (TIM, ADC SR, SysTick, USART, RCC, PWR,
  DMA) that it can prove repeat unchanged.
- Limitations: SLEEPDEEP (Stop/Standby), CCR.BFHFNMIGN and STKALIGN=0 halt.
  MPU and debug registers halt as unmodelled, except DEMCR.TRCENA and the
  DWT CYCCNT cycle counter used by RTIC monotonics. DMA FIFO packing, bursts,
  peripheral flow control, timer TRIG/COM DMA requests and DMAR bursts halt
  as unsupported. ADC
  injected group (including automatic/discontinuous injected conversion and
  injected external triggers) and simultaneous discontinuous and continuous modes
  halt. TIM down-counting/center-aligned, slave/master
  modes, complementary outputs, break enable, commutation preload, output
  compare clear, TI1S XOR, TRC capture, input remap/filter, reserved input
  polarity and indirect input without a neighbouring TI halt as unsupported.
  SPI slave, I2S, CRC, half-duplex, receive-only and TI modes, and I2C
  10-bit addressing, SMBus, PEC and general call halt as unsupported.
- HAL E2E: stm32f4xx-hal 0.23.0 `delay-syst-blinky` and `blinky-timer-irq`
  run directly from upstream; `blinky`, `delay-timer-blinky`, and `serial`
  use Nucleo PA5/USART2 and HSI ports. Upstream `pwm` runs on PA8;
  upstream RTIC 2 `rtic2-timer-input-capture` runs unchanged, and RTIC 1
  `rtic-adc-dma` uses an HSI PLL port. Upstream `spi-dma` (SPI2 TX DMA
  re-armed from the DMA1 stream 4 interrupt) and `i2c_scanner` run against
  attached SPI/I2C device models. Tests compare clock rates, LED edge
  times, USART2 frames, PWM edges, capture values, ADC DMA samples and
  deterministic replay.
- Embassy E2E: embassy-stm32 0.6.0 `blinky`, `button_exti`, `usart`,
  `usart_buffered`, `usart_dma`, `adc`, `pwm` and `input_capture` run with
  TIM4 as the 32,768 Hz time driver. The board advertises its 128 KiB SRAM
  for RTT, so `--rtt` decodes their defmt logs.

**STM32F446RE / Nucleo-F446RE**

- The CLI runs Cortex-M4F ELF firmware with a 16 MHz HSI and PLL clocks
  up to 180 MHz with overdrive. The web UI does not yet support this board.
- LD2 uses PA5, B1 uses PC13, and the virtual COM port uses USART2 on
  PA2/PA3. Tests cover HAL and Embassy firmware, FreeRTOS, TIM4 wakeups,
  DMA and ADC1.
- The peripherals are the F411 set (GPIO A–E/H, USART1/2/6, TIM1–5/9–11,
  DMA1/2, ADC1, EXTI, SYSCFG), plus SPI1–4 and I2C1–3 with the same device
  attach API as the F411. Blocks that only F446 has, such as USART3,
  UART4/5, TIM6/7/8/12–14, ADC2/3, GPIOF/G, FMPI2C1, CAN, SAI, QSPI and FMC, are not
  modelled: an access halts in the default strict mode, and `--mmio lenient`
  turns them into plain registers with their SVD reset values.

**STM32H743ZI / Nucleo-H743ZI2 and STM32H753ZI / Nucleo-H753ZI**

- H753 adds HASH (SHA-1, SHA-224, SHA-256, MD5 and HMAC) and CRYP
  (DES, TDES and AES including GCM and CCM). The [board tests](board/nucleo-h743zi2/README.md)
  exercise blocking and DMA transfers. HASH finalization time is an estimate
  and the saved HASH context layout is emulator-specific. The secure access
  mode, RSS and secure-only flash areas of the H753 are not modelled.

- The CLI and web UI run Cortex-M7 ELF firmware on rev V silicon.
  The web UI uses a Nucleo-144 profile with Zio and morpho headers.
  The board starts on the 64 MHz HSI and supplies an 8 MHz HSE from the
  ST-LINK MCO in bypass mode. PLL1–3 support fractional N.
  Tests cover PLL1 at 400 MHz (VOS1) and 480 MHz (VOS0).
- LD1, LD2 and LD3 use PB0, PE1 and PB14. B1 drives PC13 high when pressed.
  UART 0 is the ST-LINK virtual COM port on USART3 (PD8/PD9 AF7).
  `--rtt` scans 128 KiB of DTCM at `0x20000000`, then 512 KiB of AXI SRAM
  at `0x24000000`, 288 KiB of SRAM1–3 at `0x30000000` and 64 KiB of SRAM4
  at `0x38000000`.
- GPIO A–K, USART1/2/3/6, UART4/5/7/8, LPUART1, SysTick and the NVIC
  are modelled.
  GPIO EXTI lines can trigger interrupts and wake WFE. TIM1–8 and TIM12–17
  support update interrupts, with compare and PWM on channel-equipped timers.
  Tests cover ST's GCC startup and SystemInit, CMSIS 6 cache operations,
  newlib double math, stm32h7xx-hal 0.16.0 and FreeRTOS (ARM_CM7/r0p1).
- Embassy STM32 0.6.0 examples blink LD1 using TIM2 at both CPU speeds
  (64 and 480 MHz), await B1 rising edges and echo VCP bytes with blocking
  or DMA I/O. Tests decode defmt over RTT and check WFE fast-forwarding.
  The HAL `cache480` example enables both caches before switching to 480 MHz.
- DMA1 and DMA2 support memory copies and USART RX/TX through DMAMUX1.
  Use AXI SRAM or SRAM1–4 for buffers. ITCM and DTCM cause transfer errors.
  FMC registers support startup configuration. External memory accesses halt.
  QUADSPI runs indirect reads and writes with interrupts against W25Q flashes
  that Rust code attaches (`attach_qspi_flash`). Memory-mapped and
  auto-polling modes halt.
  The polling RNG returns deterministic test data.
- BDMA supports MEM2MEM and LPUART1, SPI6 and I2C4 RX/TX through DMAMUX2.
  Use SRAM4 or backup SRAM for buffers. Other D3 requests halt.
  Software-requested MDMA can reach ITCM and DTCM. Hardware requests and
  mask-data writes halt.
- The Ethernet MAC (ETH) works with the board's LAN8742A PHY over RMII.
  Tests move frames with Hubris and embassy-net 0.8, and follow the link with
  the stm32h7xx-hal example. Buffers go in AXI SRAM, SRAM1–3 or backup SRAM.
  ITCM, DTCM and SRAM4 cause a bus error, as on silicon. The cable starts
  unplugged. The CLI plugs it, captures the traffic and sends frames
  ([Ethernet](#ethernet)), as does Rust code through `NucleoH743zi2System` or
  `NucleoH753ziSystem`. The web UI plugs the cable, lists the frames and saves
  them as pcap; it sends frames only from scenarios.
- USART1/2/3/6, UART4/5/7/8 and LPUART1 support RTS/CTS flow control.
- SPI1–6 (H7 SPI with TSIZE, FIFO packets and frames of up to 32 bits) and
  I2C1–4 run as seven-bit masters with kernel clock selection, DMA and
  interrupts. Test and host code attach SPI/I2C device models
  (`attach_spi_device`, `attach_i2c_device`) to an instance, with an
  optional GPIO chip select; with SSOE set, the SPI drives that pad as
  hardware NSS. Unmodified stm32h7xx-hal `spi`, `spi-dma`,
  `spi_hardware_cs`, `spi_send_frames` and `i2c` examples run in board
  tests. With I2C4_EV masked, `i2c4_bdma` finishes its I2C4 BDMA read while
  the CPU is stopped with `RUN_D3` set. SPI slave, I2S, CRC, half-duplex, receive-only and TI modes,
  and I2C 10-bit addressing, SMBus, PEC and general call halt as
  unsupported.
- FPv5-D16 executes single-precision instructions and bit-exact
  double-precision arithmetic. The 16-region PMSAv7 MPU raises MemManage
  faults on access violations. Memory is always coherent, so missing DMA
  buffer cache maintenance can go undetected.
- SLEEPDEEP enters system Stop or Standby according to PWR_CPUCR. GPIO EXTI,
  and USART/LPUART receivers with UESM and an HSI, CSI or LSE kernel clock,
  wake Stop. With `RUN_D3` set, I2C4, SPI6, LPUART1 and BDMA keep running
  while the CPU is stopped. WKUP pins wake Standby through a reset. Mixed
  domain standby and Stop with I2C wakeup (WUPEN) halt as unsupported.
- Timer TRIG/COM DMA requests, DMAMUX synchronization and request generators, DMA1/2 bursts
  and FIFO packing outside the supported crypto transfers, LPTIM, HRTIM, ADC and RTC remain unsupported.
  So do RNG interrupts and error detection, flash writes and erases,
  option byte changes and rev Y silicon.

**STM32G071RB / Nucleo-G071RB**

- CPU: Cortex-M0+ (the shared ARMv6-M core) with HSI16 at reset and
  modelled HSIDIV/PLL clocking; the board has no HSE. Firmware input is ELF
  only. One instruction is one HCLK tick. Exception delivery covers faults,
  SVC, PendSV, SysTick and 32 NVIC lines; IRQ lines are level-sensitive.
- Peripherals: GPIO A–D/F (LQFP64 pads, BRR), RCC, FLASH latency/lock,
  PWR voltage range, SYSCFG memory mode, EXTI for GPIO lines (rising and
  falling pending registers, EXTICR), USART1/2 and LPUART1 (FIFO,
  prescaler, pad-routed TX/RX), TIM1/2/3/6/7/14/15/16/17 through the
  shared timer engine (PWM/output compare and input capture on AF pins,
  TIMPCLK ×2 rule), ADC1 with host analog inputs and circular DMA, DMA1
  channels 1–7 with DMAMUX request selection, and DBGMCU IDCODE. LD4 is PA5,
  B1 is PC13 and virtual COM is USART2 on PA2/PA3. The LQFP64 pad and Nucleo
  wiring facts are checked against STM32_open_pin_data tag
  `STM32CubeMX-DB.6.0.190`; its board `.ioc` confirms
  USART2 for the VCP. `BoardInput::set_adc_voltage` drives external ADC
  channels 0–11 and 15–18; undriven channels read 0 mV. WFI/WFE sleep
  fast-forwards to events.
- Versioned state save/restore, `--mmio lenient` for unimplemented SVD blocks,
  and fault injection for CPU registers, flash, SRAM and VCP RX line errors
  are available through the board and CLI APIs. G071 HAL (including the
  upstream I2C example up to its first semihosting call) and Embassy firmware
  examples, and the FreeRTOS ARM_CM0 queue/timer demo, run in board E2E tests.
  RTT defmt logs are decoded from the 36 KiB SRAM window.
- Unprivileged Thread mode and the 8-region PMSAv6 MPU, with the same fault
  behaviour as RP2040.
- SPI1/2 (FIFO generation) and I2C1/2 (NBYTES/RELOAD/AUTOEND generation)
  run as seven-bit masters with DMAMUX requests, interrupts and attachable
  SPI/I2C device models.
- Limitations: no poll fast-forward yet. RTC, watchdogs, CRC, LPTIM, UCPD,
  COMP, DAC, USART3/4 and the other blocks halt as unimplemented;
  SLEEPDEEP/SLEEPONEXIT, DMAMUX synchronization and request
  generators, timer TRIG/COM DMA requests, non-PCLK USART/timer kernel clocks and the
  USART synchronous/smartcard/IrDA/LIN/RS485/auto-baud modes halt as
  unsupported.

**STM32L476RG / Nucleo-L476RG**

- The Cortex-M4F boots from 4 MHz MSI and supports PLL operation up to
  80 MHz with voltage and flash latency checks. The board has 1 MiB flash,
  96 KiB SRAM1 and 32 KiB SRAM2.
- LD2 uses PA5, B1 uses PC13, and the ST-LINK VCP uses USART2 on PA2/PA3.
  The 32.768 kHz LSE can clock LPUART1 during Stop2. GPIO EXTI can wake
  Stop0, Stop1 and Stop2.
- The [SoC model](soc/stm32l476/) includes USART1–3, LPUART1, TIM1–8,
  TIM15–17, DMA1/2 with CSELR, PLLSAI1/2, ADC1–3, SPI1–3 and I2C1–3 (with
  attachable SPI/I2C device models). Host voltages drive
  ADC channels 1–16. Watchdogs, Standby and Shutdown are unsupported.
  Board tests run the stm32l4xx-hal 0.7.1 `spi_write` and RTIC `spi_dma_rxtx`
  examples against attached SPI device models.

**STM32F103C8 / Blue Pill**

- The Cortex-M3 r1p1 has no DSP extension, FPU or MPU. It supports SysTick,
  a 43-IRQ NVIC with four priority bits, fault delivery, SVC, PendSV and
  WFI/WFE. DSP instructions raise UNDEFINSTR and FP accesses raise NOCP.
- Only main flash boot (BOOT0 = 0) is modelled. The 64 KiB flash is aliased
  at zero, and SRAM is 20 KiB. System-memory and SRAM boot are unavailable.
  Select the board with `--board blue-pill` or `--board bluepill`.
- RCC starts on the 8 MHz HSI. The board has an 8 MHz HSE and a PLL for
  operation up to 72 MHz. The 32.768 kHz LSE reports ready immediately
  when enabled. RCC gates and resets PWR_CR and PWR_CSR. VDD stays above
  all PVD thresholds, so PVDO reads zero. Stop and Standby are unsupported,
  and WUF and SBF stay clear. DBP is stored without enforcing backup-domain
  write protection. RTC and BKP are unmodelled.
- Peripherals include FLASH, DBGMCU, GPIO A–E with CRL/CRH and configuration
  locking, AFIO remapping, 19 EXTI lines and USART1–3 with interrupts.
  The active-low LED is on PC13. Console port 0 uses USART1 on PA9/PA10.
  There is no user button or onboard virtual COM port.
- TIM1–4 support 16-bit up-counting, update and compare interrupts, PWM
  and input capture on AFIO-remapped pins. TIM1 also supports repetition
  and main output control. Down-counting, center alignment, slave mode,
  timer TRIG/COM DMA requests, complementary outputs, break input,
  commutation preload, OCxCE, TI1S, TRC and input filters halt as unsupported.
- DMA1 supports seven channels, memory copies, normal and circular USART1–3
  TX/RX transfers, and half-transfer, completion and error interrupts.
  ADC1 uses channel 1 for normal or circular transfers. Circular memory
  copies, reserved widths, mismatched request addresses or directions and
  PINC on peripheral transfers halt with an `unsupported:` reason and PC.
- ADC1 and ADC2 support independent 12-bit regular and injected conversions,
  calibration, continuous scans, injected preemption, analog watchdogs and
  shared IRQ 18. Use `set_adc_voltage` for PA0–7 and PB0–1 (channels 0–9)
  with the pad in analog mode. ADC1 also has fixed temperature and VREFINT
  inputs. Software, timer capture/compare and EXTI11/15 can trigger conversions.
  DISCEN works for single regular conversions with SCAN and CONT clear.
  TIM3 TRGO can also trigger regular conversions, and timer update and
  capture/compare events can request DMA.
  Dual mode, other discontinuous modes, JAUTO with JEXTTRIG, channels
  above 17 and conversions above 14 MHz ADCCLK halt as unsupported. Changing
  an active sequence or ADC divider mid-conversion, changing the divider
  during calibration and overlapping or interrupting calibration also halt.
- Blue Pill tests run stm32f1xx-hal 0.11.0 examples for SysTick and TIM2
  blinking, PWM, USART loopback and DMA, circular ADC DMA, EXTI, SPI setup,
  SPI TX DMA and an I2C bus scan.
  Embassy 0.6.0 tests check blinky, hello, ADC and input capture through
  defmt over RTT with strict MMIO from reset.
- The Blue Pill tests verify the FreeRTOS GCC ARM_CM3 port at 8 MHz HSI
  with a 1 kHz SysTick. They check task switching, queues, mutexes, timers,
  USART1 at 115200 baud, PC13 blinking and replay across UART interrupts.
- SPI1/2 and I2C1/2 run as seven-bit masters with DMA1 requests, interrupts
  and attachable SPI/I2C device models.
- Strict MMIO returns `Unmapped` for
  USB and its packet buffer, CAN1, BKP, RTC, IWDG, WWDG and CRC.
  Lenient MMIO treats these as registers without side effects. System memory
  and option bytes remain unmapped in both modes.
- Operating-limit violations (PLL output above 72 MHz, PCLK1 above 36 MHz,
  insufficient flash latency) print one warning per kind and keep running
  at the configured clock; `--op-limits strict` halts on them instead.
- Unsupported configurations halt with a reason and PC. These include
  flash programming or erase requests, reserved GPIO input modes, reserved
  USART3 remap or SWJ settings, conflicting AF drivers, AIRCR debug reset,
  CCR.BFHFNMIGN=1 and SLEEPDEEP on sleep entry. Direct flash array writes
  set PGERR.

## Install

### Prebuilt binaries

Download an archive for your platform from
[GitHub Releases](https://github.com/sksat/essiun/releases) (Linux
x86_64/aarch64, macOS aarch64, Windows x86_64). Each release lists SHA-256
checksums in `SHA256SUMS`.

### From crates.io

```sh
cargo install essiun --locked
```

This installs the `essiun` binary. The minimum supported Rust version is 1.90.

For RP2040 flash boot through the real mask ROM, fetch an official release
image (read the licence note the script prints first; the image is not
distributed with essiun) and pass it with `--bootrom`:

```bash
scripts/fetch-rp2040-bootrom.sh --accept-mufplib-licence --stepping b2
essiun run firmware.elf --board pico --boot rom-flash \
    --bootrom ~/.cache/essiun/rp2040-bootrom-b2.bin
```

For Pico 2 or XIAO RP2350, fetch an official A2/A3/A4 ROM (the script checks
its SHA-256; essiun does not distribute the image):

```bash
scripts/fetch-rp2350-bootrom.sh --stepping a4
essiun run firmware.elf --board pico2 --boot rom-flash \
    --bootrom ~/.cache/essiun/rp2350-bootrom-a4.bin
```

Use `--board xiao-rp2350` for the XIAO. You can set
`ESSIUN_RP2350_BOOTROM` instead of passing `--bootrom`. The ROM must match
`--stepping` (default A4 for RP2350, B2 for RP2040).

### From source

```sh
git clone https://github.com/sksat/essiun
cd essiun
cargo install --path cli --locked
```

## Quick start

Build the RTT "hello" example and run it in the emulator. It needs a Rust
toolchain with the `thumbv6m-none-eabi` target and the `essiun` binary
(see [Install](#install)):

```sh
git clone https://github.com/sksat/essiun
cd essiun/examples/rp2040-rtt-hello
rustup target add thumbv6m-none-eabi
cargo build --release
essiun run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 20000000
```

Expected output:

```
Hello from essiun!
```

The same ELF also runs in the [web version](https://sksat.github.io/essiun/):
choose "Raspberry Pi Pico", load the file, press Run, and the text appears in
the "RTT Output" pane.

More firmware, used by the test suites, lives under `soc/*/tests/firmware/`.
For example, `make -C soc/rp2040/tests/firmware` (needs `arm-none-eabi-gcc`)
builds GPIO blink, UART, PIO and DMA programs for the Pico.

RP2040-E1 and RP2350-E2/E5/E6/E8 have modelled behaviour (some RP2350
entries are partial; see DESIGN.md). The default silicon is RP2040 B2 on Pico
and XIAO RP2040, and RP2350A A4 on Pico 2 and XIAO RP2350.

## CLI usage

```sh
# Run firmware and see UART output (--timeout is in virtual ticks)
essiun run firmware.elf --verbose --timeout 200000000

# Step-by-step trace
essiun run firmware.elf --trace --steps 100

# Opt in to plain-register fallbacks for unmodelled peripherals (default: strict)
essiun run firmware.elf --mmio lenient

# Select a target board (default: pico)
essiun run firmware.elf --board arduino-uno
essiun run firmware.elf --board nucleo-f411re
essiun run firmware.elf --board nucleo-f446re
essiun run firmware.elf --board nucleo-l476rg
essiun run firmware.elf --board nucleo-h743zi2
essiun run firmware.elf --board nucleo-h753zi
essiun run firmware.elf --board blue-pill

# Wire external SPI/I2C devices to STM32 pins (repeatable). A device only
# talks while the firmware muxes those pins to the matching controller.
# Unrouted signals produce a warning on stderr at the end of the run.
# In check fixtures, device = ["24c02@0x50,scl=PB8,sda=PB9"] appends
# devices after the command-line options, in fixture order.
essiun run firmware.elf --board nucleo-f411re \
    --device w25q16,sck=PA5,miso=PA6,mosi=PA7,cs=PB6 \
    --device 24c02@0x50,scl=PB8,sda=PB9

# Save at a tick boundary, then resume from the board recorded in the state file
essiun run firmware.elf --save-state boot.state --save-state-at 200000
essiun run --load-state boot.state --timeout 400000

# Select silicon and override an erratum (--chip-rev is an alias for --stepping)
essiun run firmware.elf --board pico2 --stepping a2 --package qfn60 --erratum RP2350-E8=off

# Inspect the board's errata registry
essiun errata --board pico2

# Debug with GDB / LLDB (RP2040 and STM32 boards). Hardware watchpoints
# are not offered: use `set can-use-hw-watchpoints 0` in GDB before `watch`.
essiun run firmware.elf --gdb 1234

# probe-rs (Black Magic Probe remote protocol; RP2040, Nucleo-H743ZI2 and Nucleo-H753ZI)
essiun run firmware.elf --bmp 2345

# Read RTT / defmt logs (every board except Arduino UNO; up channels only,
# RTT down-channel input is not supported)
essiun run firmware.elf --rtt

# CI assertion check
essiun check firmware.elf --timeout 200000000 \
    --assert 'r0 == 42' --expect-no-halt

# Or drive assertions from a TOML fixture
essiun check firmware.elf --fixture path/to/fixture.toml
```

Lenient registers are plain storage only: they have no side effects, interrupt
or DMA requests, or timing behaviour, and status/ready bits never change on
their own. They start at the documented reset value (0 if unknown). Addresses
with no peripheral (holes) still halt/fault. Only CPU accesses use this store;
DMA stays strict, and the debugger and `check --assert mem32[...]` do not see
lenient values. Warnings are printed once per register at the end of the run.

ELF, raw binary (`--load-addr`), UF2 and Intel HEX input formats are
supported. Run `essiun run --help` for every option.

`--save-state FILE` also saves when an ordinary run stops. With `--load-state`,
`--timeout` is an absolute tick; if omitted, the run gets 100000 ticks after the
restored tick. `--load-addr`, `--entry-point`, `--initial-sp`, and session inputs
such as `--input`, `--stimulus`, VCD, and debugger options cannot be combined
with `--load-state`; the [Ethernet](#ethernet) options can. An explicit `--board` must match the saved board.

### Waveforms and timed input

```sh
essiun run fw.elf --vcd out.vcd --vcd-signals 'gpio25,uart0.*' --timeout 12500000
essiun run fw.elf --input events.toml
essiun run fw.elf --stimulus capture.vcd --stimulus-map D0=GP2 --stimulus-map D1=uart0@115200
essiun run fw.elf --input events.toml --record-input rec.toml
essiun check fw.elf --input events.toml --vcd out.vcd --vcd-signals 'gpio25,uart0.*'
```

```toml
# events.toml
version = 1
[[event]]
t = "1ms"
gpio = "GP2"
level = "high"
```

Faults are one-shot entries in the same `--input` file (there is no separate
`--fault` option). Each applies at the first step boundary at or after `t`;
`essiun faults --board <board>` lists what a board accepts, and
`run --verbose` prints `fault applied at tick N: ...` for each one.

```toml
[[event]]
t = "2ms"
fault = "sram-xor"      # also "flash-xor": addr, xor (one byte)
addr = 0x20000100
xor = 0x04

[[event]]
t = "3ms"
fault = "reg-xor"       # core (default 0), canonical register name, mask
reg = "sp"
xor = 0x10

[[event]]
t = "4ms"
fault = "uart-rx-error" # framing | parity | break (no payload) | noise (STM32)
uart = 0
error = "framing"
bytes = [0x41]          # or text = "..."

[[event]]
t = "5ms"
fault = "dma-bus-error" # RP only; the channel must be busy when applied
channel = 0
access = "read"

[[event]]
t = "6ms"
fault = "watchdog-reset"
```

See [DESIGN.md §11 フォールト注入](DESIGN.md#フォールト注入) for semantics
and what is not modelled.

UART lines in VCD are synthesized from bytes and line settings. GPIO is sampled
at step boundaries, so transitions within one step are not visible. Recording
runs through `step_one`; reset input is not supported yet. See [DESIGN.md §11.6](DESIGN.md#116-vcd-出力と-stimulus)
and [§13.5](DESIGN.md#135-決定性リプレイ).

VCD timescales are 1 ns for Pico (125 MHz), 100 ps for Uno (16 MHz), and
1 ps for Pico 2 (150 MHz). Pico 2 timestamps are floored to 1 ps and replay
to the exact tick. PulseView / sigrok may infer very high sample rates; import
with `sigrok-cli -I vcd:downsample=N` or `-I vcd:compress=N`, or use the
corresponding PulseView import options.

### Connecting a UART to another program

`--uart PORT=ENDPOINT` connects a UART of the board to a serial program, as raw
bytes in both directions. Repeat it for more ports.

```sh
essiun run fw.elf --uart 0=pty:/tmp/board --record-input rec.toml
# in another terminal
python -m serial.tools.miniterm /tmp/board 115200
```

| Endpoint | The other side |
|---|---|
| `pty`, `pty:LINK` | opens the pseudo-terminal like a serial device. Its name is printed, and `LINK` becomes a symlink to it (Unix only) |
| `tcp:PORT` | connects to `127.0.0.1:PORT`; `tcp:0` picks a free port and prints it |
| `file:PATH` | gets the output only; also possible next to a `pty` or `tcp` on the same port |

- The firmware starts once every peer is connected, so its first output is not
  lost. `pty,nowait` and `tcp:PORT,nowait` start at once. A peer may leave and
  come back; output in between is dropped. A TCP peer that closes only its
  sending side counts as gone, so keep the connection open until the reply is in.
- When the run ends, a connected peer has up to 1 s to read the rest. What it
  leaves is reported as dropped.
- `LINK` is removed at the end. If essiun is killed the link stays behind, and
  the next run with the same `LINK` replaces it. Stop a peer that keeps retrying
  before you kill essiun: the old link can come to name another terminal.
- Such a run keeps virtual time at wall-clock time. `--speed 2` or `--speed max`
  changes that, also without `--uart`. If the emulation is slower than that, it
  runs late, with a warning.
- Without `--timeout` the run lasts until Ctrl-C.
- Bytes arrive at the baud rate the firmware has set; the peer's baud rate does
  not matter. Pico, Pico 2, both XIAOs and Blue Pill take input on all their
  UARTs, the other boards on port 0.
- `--record-input` stores the bytes with the virtual time at which the firmware
  got them. `essiun run fw.elf --input rec.toml --timeout TICK` then repeats the
  session exactly, without the peer. The run prints its `TICK` when it ends;
  without `--timeout` the replay would stop after the default 100000 ticks. Add
  `--uart 0=file:out.bin` to keep the output.
- `check` accepts only `file:`. `--uart` cannot be combined with `--scenario`,
  `--load-state`, `--save-state`, `--semihosting`, `--gdb` or `--bmp`.

### Ethernet

`run` and `check` connect a host to the Ethernet port of the Nucleo-H743ZI2 and
Nucleo-H753ZI. `--ethernet` plugs in the cable, `--pcap` captures both
directions, and `--pcap-in` sends the frames of a pcap file.

This example, run from a checkout of this repository, sends an ARP request and a
UDP packet to a small embassy-net firmware that echoes UDP port 7 at
192.168.1.2. It needs the `thumbv7em-none-eabihf` Rust target, and `text2pcap`
and `tshark` from Wireshark 4.

```sh
(cd board/nucleo-h743zi2/tests/firmware-embassy-eth && cargo build --release)
cp board/nucleo-h743zi2/tests/firmware-embassy-eth/target/thumbv7em-none-eabihf/release/udp_echo echo.elf

# Two frames from 192.168.1.1: "who has 192.168.1.2?" and UDP "hello" to port 7
text2pcap -q -F pcap - in.pcap <<'EOF'
0000  ff ff ff ff ff ff 02 00 00 00 00 02 08 06 00 01
0010  08 00 06 04 00 01 02 00 00 00 00 02 c0 a8 01 01
0020  00 00 00 00 00 00 c0 a8 01 02
0000  02 00 00 00 00 01 02 00 00 00 00 02 08 00 45 00
0010  00 22 00 00 00 00 40 11 f7 77 c0 a8 01 01 c0 a8
0020  01 02 12 34 00 07 00 0e 00 00 68 65 6c 6c 6f 0a
EOF

# Send the first frame 2 virtual seconds into the run
essiun run echo.elf --board nucleo-h743zi2 --ethernet \
    --pcap-in in.pcap --pcap-in-at 2s --pcap out.pcap --timeout 900000000
tshark -r out.pcap
```

```text
1 0.000000000 02:00:00:00:00:02 → Broadcast    ARP 42 Who has 192.168.1.2? Tell 192.168.1.1
2 0.000001000  192.168.1.1 → 192.168.1.2  ECHO 48 Request
3 0.000016547 02:00:00:00:00:01 → 02:00:00:00:00:02 ARP 60 192.168.1.2 is at 02:00:00:00:00:01
4 0.000096005  192.168.1.2 → 192.168.1.1  ECHO 60 Response
```

- The cable is unplugged unless `--ethernet` is given. The PHY needs 100 ms to
  bring the link up, and firmware takes longer to see it. Frames sent before that
  are lost, so `--pcap-in` needs an explicit start time. The run ends with a
  warning that counts the lost frames; they are still in the capture, because the
  host did send them.
- Times are virtual and count from the start of the run, or from the restored
  state with `--load-state`. They stay correct when the firmware changes its
  clock. A firmware frame is stamped when it has fully arrived, a sent frame
  when it is handed over.
- `--pcap-in` keeps the distances between frames. It does not react to the
  firmware, so frames must already carry the right addresses. It reads classic
  pcap with whole Ethernet frames; convert pcapng with
  `editcap -F pcap in.pcapng in.pcap`. To send the host's half of a capture
  again, remove the board's frames first:
  `tshark -r out.pcap -Y 'eth.src != 02:00:00:00:00:01' -F pcap -w in.pcap`.
- `--pcap` and `--pcap-in` cannot be combined with `--gdb` or `--bmp`, and
  `--pcap-in` not with `--save-state` or `--scenario`.
- Ctrl-C stops a run that writes `--pcap`, `--vcd` or `--record-input` cleanly:
  the files are finished and the exit status is 130.

Boot once and restore to save time. `--timeout` is an absolute tick, so it has
to lie after the saved one:

```sh
essiun run echo.elf --board nucleo-h743zi2 --ethernet --timeout 800000000 --save-state up.state
essiun run --load-state up.state --pcap-in in.pcap --pcap-in-at 1ms \
    --pcap out.pcap --timeout 802000000
```

An `--input` script can move the cable during a run and send single frames:

```toml
version = 1
[[event]]
t = "3s"
ethernet = "unplug"     # or "plug", or "frame" with bytes = [...]
```

`--record-input` writes the same events, so a run with `--pcap-in` that starts
from firmware can be replayed exactly with `--input`. Neither option works with
`--load-state`.

A [TypeScript scenario](#scenarios-typescript) can answer the firmware. It moves
the cable, waits for frames and sends its own:

```ts
import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"nucleo-h743zi2">) {
  const host = { mac: "02:00:00:00:00:02", ip: "192.168.1.1", port: 4001 };
  s.ethernet.plug();
  const request = await s.wait(s.ethernet.frame({ type: 0x0806 }), { within: "120ms" });
  const arp = s.net.parse(request.data).arp;
  if (!arp) throw Error("expected ARP");
  s.ethernet.send(s.net.arp({ op: "reply", sender: host, target: arp.sender }));
  const ping = await s.wait(s.ethernet.frame({ udp: { dstPort: host.port } }), { within: "10ms" });
  s.log(s.net.text(s.net.parse(ping.data).udp!.payload));
}
```

Use [nucleo_eth_udp.ts](examples/scenarios/nucleo_eth_udp.ts) for a quick ping and
echo with [eth_ping.c](board/nucleo-h743zi2/tests/firmware/eth_ping.c) or
[nucleo_embassy_udp.ts](examples/scenarios/nucleo_embassy_udp.ts) to test UDP
echo with embassy-net.

- `s.ethernet.frame(match)` matches frames from the firmware on addresses,
  EtherType, UDP ports or bytes at an offset. It works with `s.wait`, `s.count`
  and monitors. An answer reaches the wire before the firmware runs its next
  instruction.
- `s.net` builds and parses Ethernet, ARP, IPv4 and UDP. `parse` throws on a
  truncated frame or a wrong checksum; with `{ verify: false }` it does not
  compare the checksums.
- Sending while the cable is unplugged fails the run. A frame sent before the
  link is up is lost, and the run reports a warning. Keep the scenario running
  after the last send. A frame still on the wire at the end never reaches the
  firmware and gives no warning.
- **Durations in a scenario use the clock at reset, also after the firmware has
  changed its clock.** An embassy-net firmware goes from 64 MHz to 400 MHz, so
  `within: "1s"` then lasts 0.16 s. The times in a pcap file do not have this
  error.
- A scenario steps one instruction at a time. A release build runs about 5 million
  ticks per second. The embassy-net example needs about 51 million ticks because
  the PHY needs 100 ms at 400 MHz. The run takes 10 to 20 seconds.

On these two boards the times in input scripts (`t`) and `--stimulus` files hold
across clock changes. The other boards convert them once with the clock at
reset; use `tick` there when the firmware changes its clock.

### Scenarios (TypeScript)

Write a default-exported async function. For example, a Pico firmware that
prints `ready`, reads GPIO2, then raises GPIO25 and prints `pressed`:

```ts
import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
```

```sh
essiun run fw.elf --scenario s.ts
essiun run fw.elf --scenario s.ts --seed 42 --scenario-report result.json --vcd out.vcd
essiun scenario-types > essiun-scenario.d.ts
essiun faults --board pico
essiun run fw.elf --scenario noise.ts --record-input replay.toml
```

For editor type checking, map the `essiun-scenario` module to the generated
declaration in `tsconfig.json` `compilerOptions.paths`; see
[the example tsconfig](examples/scenarios/tsconfig.json). `essiun check` also
accepts `--scenario` and evaluates its usual assertions after the scenario.
Exit codes are 0 for pass, 1 for a scenario or assertion failure, and 2 for
invalid input such as a TypeScript compile error or incompatible flags.

- Time is virtual board time; durations round up to ticks. Without `--timeout`,
  scenarios have a ten virtual second run limit (`--timeout` itself takes ticks;
  an explicit `--timeout 0` stops at the initial boundary).
- GPIO edges and UART lines are observed after each board step. A level wait
  can resolve immediately; edge and line waits see only later boundaries.
- Deadlines include their target tick. Waits resume in registration order, one
  at a time; each resumption drains the JavaScript job queue.
- Script inputs apply after scheduled inputs at the boundary, before the next
  instruction. Their effects are observed at a later boundary. UART send
  requests can still fail on delivery; drops fail the scenario.
- Main and spawned tasks must settle, and monitor obligations must clear.
  A pending obligation when tasks finish is `Inconclusive`; abandoned waits
  are warnings. Named RNG streams use the reported seed.

Phase 1 always single-steps: on the measured Pico case it runs at roughly
half the speed of a plain `step_one` loop and much slower than `run_until`.
`--scenario` cannot be combined with `--input`, `--stimulus`, `--pcap-in`,
`--steps`, `--trace`, `--gdb`, `--bmp`, or `--rtt`; `--gpio-in`, `--press-button`,
`--circuit`, `--vcd`, and `--record-input` work. BOOTSEL currently has no
SoC-visible effect. RegExp line patterns use Rust regex syntax, without
lookaround or backreferences.

In the Web UI, open **Scenarios** below the UART output to edit and run a
TypeScript scenario. It uses the same executor as the CLI and gives the same
results, except for the recursion depth at which a too-deep script fails and the
`**` operator, which can differ in the last bit (use `Math.pow`). Share links can
include the current scenario source; opening a link fills the editor but never
starts the scenario or firmware automatically.
See [DESIGN.md §11.7](DESIGN.md#117-シナリオ-typescript) and
[the scenarios](examples/scenarios/).

## Zephyr

Stock [Zephyr](https://zephyrproject.org/) v4.5.1 runs unmodified on every
Arm board. Zephyr and the modules the boards need are git submodules
(`third_party/zephyr`, `third_party/zephyr-modules`) pinned to the release
and to the revisions its `west.yml` names, and its samples and ztest suites
are essiun test cases (`cli/tests/zephyr/cases.toml`, DESIGN.md "Zephyr test
layer"). Operating-limit warnings that stock Zephyr triggers on
Nucleo-F411RE, Nucleo-H743ZI2, Nucleo-H753ZI and Blue Pill are expected; they do not stop
the run.

```sh
eval "$(scripts/zephyr-sdk.sh)"                  # Zephyr SDK 1.0.1, SHA-256 checked
python3 -m venv /tmp/zv && /tmp/zv/bin/pip install -r scripts/zephyr-requirements.txt
git submodule update --init third_party/zephyr third_party/zephyr-modules
ESSIUN_ZEPHYR_PYTHON=/tmp/zv/bin/python cargo test --release -p essiun --test zephyr
ESSIUN_ZEPHYR_CASES=hello_world,blinky cargo test --release -p essiun --test zephyr   # a subset
```

Push and pull-request CI runs `hello_world` and `kernel.semaphore` on every
board; `.github/workflows/zephyr-full.yml` runs the whole matrix nightly
and on demand.

Results of the full matrix (6 samples: hello_world, blinky with the LED pin
checked, synchronization, philosophers, echo_bot, minimal; 22 ztest
suites from `tests/kernel`, `tests/arch/arm` and `tests/drivers`). "Known
failure" entries must fail with the documented signature; a fix that makes
one pass fails the test until the entry is removed. `pico` and
`nucleo-g071rb` also run `arm_thread_swap` and `mem_protect/protection`
with `CONFIG_ARM_MPU=y`, which Zephyr leaves off on both by default.

| Board (`--board`) | Zephyr board | Samples | ztest suites passing | Known failure | Not applicable |
|---|---|---|---|---|---|
| `pico` | `rpi_pico` | 6/6 | 20, and 2 with the MPU on | `gpio_api_1pin` (interrupt callback counts) | `fpu_sharing` (no FPU) |
| `xiao-rp2040` | `xiao_rp2040` | 6/6 | 20 | `gpio_api_1pin` (interrupt callback counts) | `fpu_sharing` (no FPU) |
| `pico2` | `rpi_pico2/rp2350a/m33` | 6/6 | 21 | `gpio_api_1pin` (interrupt callback counts) | |
| `xiao-rp2350` | `xiao_rp2350/rp2350a/m33` | 6/6 | 21 | `gpio_api_1pin` (interrupt callback counts) | |
| `nucleo-f411re` | `nucleo_f411re` | 6/6 | 22 | | |
| `nucleo-f446re` | `nucleo_f446re` | 6/6 | 22 | | |
| `nucleo-g071rb` | `nucleo_g071rb` | 6/6 | 21, and 2 with the MPU on | | `fpu_sharing` (no FPU) |
| `nucleo-l476rg` | `nucleo_l476rg` | 6/6 | 22 | | |
| `nucleo-h743zi2` | `nucleo_h743zi` | 6/6 | 22 | | |
| `nucleo-h753zi` | `nucleo_h753zi` | 7/7 | 25 | | |
| `blue-pill` | `stm32_min_dev@blue` | 6/6 | 16 | `arm_interrupt` (IRQ 40 has the EXTI ISR, also on silicon), `gpio_api_1pin` (PC13 open-drain readback) | `common`, `mutex`, `workq` (do not fit 20 KiB SRAM), `fpu_sharing` (no FPU) |

H753 also runs the STM32 crypto sample and the AES and HASH ztests.
Zephyr declares AES GCM and CCM for the H755 but not for the H753, so one
case adds the devicetree property and runs them too. SHA-384, SHA-512 and
SHA-3 are skipped: the hardware does not have them.
For the empty SHA-224 and SHA-256 vectors, ST's interrupt API returns
`HAL_ERROR` and the Zephyr driver falls back to polling.

Footprint of the images the test layer builds (bytes, FLASH = text + data,
RAM = data + bss, from `arm-zephyr-eabi-size`; Zephyr SDK 1.0.1 GCC):

| Zephyr board | minimal | hello_world | philosophers | kernel.semaphore |
|---|---|---|---|---|
| `rpi_pico` | 16816 / 4010 | 16956 / 4010 | 20012 / 17674 | 42920 / 13587 |
| `xiao_rp2040` | 16020 / 3990 | 16164 / 3990 | 19220 / 17654 | 42056 / 13567 |
| `rpi_pico2/rp2350a/m33` | 17676 / 4074 | 17828 / 4074 | 20800 / 17738 | 43428 / 13875 |
| `xiao_rp2350/rp2350a/m33` | 21396 / 4230 | 21548 / 4230 | 23076 / 17894 | 48572 / 14031 |
| `nucleo_f411re` | 16160 / 4423 | 16316 / 4423 | 19276 / 18495 | 85158 / 33480 |
| `nucleo_f446re` | 16856 / 4427 | 17012 / 4427 | 19972 / 18499 | 86098 / 33484 |
| `nucleo_g071rb` | 13692 / 4114 | 13844 / 4114 | 17272 / 17778 | 40716 / 13691 |
| `nucleo_l476rg` | 16324 / 4431 | 16480 / 4431 | 20200 / 18503 | 86210 / 33488 |
| `nucleo_h743zi` | 19080 / 20835 | 19236 / 20835 | 22236 / 34907 | 89662 / 49892 |
| `nucleo_h753zi` | 18884 / 20827 | 19040 / 20827 | 22040 / 34899 | 89222 / 49884 |
| `stm32_min_dev@blue` | 14572 / 4194 | 14732 / 4194 | 18448 / 17858 | 42116 / 13771 |

The `minimal` case builds `samples/basic/minimal` with the board's default
console and `CONFIG_BOOT_BANNER=n`, so it stays close to `hello_world`.
The suite sets `CONFIG_TEST_USERSPACE=y`, which turns on userspace where
the board's Zephyr port supports it. This makes the F4, L4 and H7
`kernel.semaphore` images larger. RP2040 and STM32G071 also support
userspace when a case sets `CONFIG_ARM_MPU=y`.

## OS × board

| OS | pico | xiao-rp2040 | pico2 | xiao-rp2350 | nucleo-f411re | nucleo-f446re | nucleo-g071rb | nucleo-l476rg | nucleo-h743zi2 | nucleo-h753zi | blue-pill | arduino-uno |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FreeRTOS | pass | — | pass | — | pass | pass | pass | pass | pass | — | pass | — |
| Zephyr | pass | pass | pass | pass | pass | pass | pass | pass | pass | pass | pass | — |
| Tock 2.3 | pass | — | pass | — | — | pass | — | — | — | — | — | — |
| Hubris | — | — | — | — | — | — | — | — | pass | pass | — | — |

**pass** means the OS runs under the tested conditions (see Zephyr suite exceptions above and Hubris MMIO below) and **—** means untested.

## F Prime

[F Prime](https://fprime.jpl.nasa.gov/), NASA's flight software framework,
runs on Zephyr on Pico, Pico 2 and Nucleo-H743ZI2. The deployment in
`cli/tests/fprime/deployment` sends events and telemetry as F Prime frames on
UART 0 and takes commands there; the Zephyr console goes to a RAM buffer. The
test cases (`cli/tests/fprime/cases.toml`) send commands at fixed virtual
times and compare every event that comes back.

This has run only in the emulator, not yet on real boards. The upstream
example, fprime-zephyr-reference, does not run on essiun, because it talks over
USB CDC and essiun has no USB device. This deployment uses a hardware UART and
F Prime's own framing instead;
[DESIGN.md](DESIGN.md) lists all differences.

`scripts/fprime.sh` clones nasa/fprime and fprime-zephyr at pinned commits
into `~/.cache/essiun`. The rest of the setup is Zephyr's, with a larger
Python environment:

```sh
eval "$(scripts/zephyr-sdk.sh)"
eval "$(scripts/fprime.sh)"
python3 -m venv /tmp/fp && /tmp/fp/bin/pip install -r scripts/fprime-requirements.txt
git submodule update --init third_party/zephyr third_party/zephyr-modules
ESSIUN_ZEPHYR_PYTHON=/tmp/fp/bin/python cargo test --release -p essiun --test fprime
ESSIUN_FPRIME_CASES=boot,commands ESSIUN_ZEPHYR_PYTHON=/tmp/fp/bin/python \
  cargo test --release -p essiun --test fprime   # a subset
```

| Board (`--board`) | FLASH | RAM |
|---|---|---|
| `pico` | 180316 (8.6%) | 167856 (62.1%) |
| `pico2` | 176332 (4.2%) | 167856 (31.5%) |
| `nucleo-h743zi2` | 179948 (8.6%) | 169280 (32.3%) |

Sizes are in bytes, from the linker's memory table. The deployment does not
build for Nucleo-H753ZI: ST's HAL and F Prime both define a macro named
`HASH_DIGEST_LENGTH`.

[The workflow](.github/workflows/fprime.yml) runs nightly and on demand.

### Ground system (GDS)

F Prime's own ground system runs unmodified against the emulated board. After
the setup above, add it to the virtual environment and start both:

```sh
/tmp/fp/bin/pip install -r scripts/fprime-gds-requirements.txt
ESSIUN_ZEPHYR_PYTHON=/tmp/fp/bin/python scripts/fprime-gds.sh pico2
```

The GDS opens its page, http://127.0.0.1:5000/, in the browser: send commands
under Commanding and watch Events and Channels. Ctrl-C stops both and prints
where the GDS logs and the recorded input are. Options after the board go to
`fprime-gds`, for example `--gui-port 5077 --skip-browser-open`.

- The version events of the first second do not show up. The GDS drops what
  arrives before all its processes are connected to each other. Send
  `CdhCore.version.VERSION` with `ALL` to get them.
- Commands, events and channels work. Files, sequences and parameters do not,
  because the deployment has no components for them (`FileUplink`,
  `FileDownlink`, a command sequencer, `PrmDb`). The GDS does not notice: it
  shows an uploaded file or sequence as `FINISHED`, 100%, although the board
  drops it. A large upload also overruns the UART receive buffer
  (`RxOverrun` events).
- The GDS can be restarted while essiun runs, and essiun can be restarted on the
  same `pty:LINK` while the GDS stays open. The script stops both together, so
  start the two commands yourself for that. While the link is missing, the GDS
  retries without a pause and keeps one CPU core busy.
- For another F Prime deployment, use the two commands in the script: `essiun
  run --uart 0=pty:LINK` and `fprime-gds -n --dictionary DICTIONARY.json
  --communication-selection uart --uart-device LINK --uart-skip-port-check`.
  `--framing-selection` has to match the deployment. To run two GDS at a time,
  give each its own `--zmq-transport` and `--gui-port`.

The `gds` case of the test runs the GDS without its page, sends commands through
its test API and replays the recorded input. It is ignored if the GDS is not
installed.

## Tock and Hubris

Tock 2.3 runs four cases on Pico, Nucleo-F446RE and Pico 2. `console` checks
startup output, `process_console` lists processes, and `leds` checks three
consecutive LED intervals within 1% of 250 ms. The essiun-owned `mpu_probe`
reads kernel RAM and expects an MPU fault report. The libtock-rs apps build
with the committed `cli/tests/tock/libtock-rs.Cargo.lock` and `--locked`.

On Pico the kernel is built with a patch that moves its console to UART0,
because USB CDC is not available. The Cortex-M0+ has no fault status or
address registers, so `mpu_probe` checks the process fault and the kernel
address in the saved R0 there.

The Hubris demos on H743 and H753 each run for 1,000,000,000 ticks with strict MMIO and
without halting. The only operating-limit warning allowed is the misaligned
MPU region base. Instruction coverage checks that no kernel fault handler or
`force_fault` ran, the task start count matches the pinned value, and every
task ran. An in-process run connects an Ethernet peer: it reads the multicast
of `task-udpbroadcast`, resolves neighbours in both directions and gets UDP
echoes from `task-udpecho`, also after the cable was pulled and replugged. A second run uses a scenario to check two
LD1 (PB0) edge intervals of 200,000,000 ticks each (±200,000 ticks).

The H743 and H753 kernel suites each run 54 cases without humility.
The host submits each case through Hiffy's mailbox, prints its name and
checks the runner's result. On H753 a small task, added to the staged clone,
hashes two messages with Hubris's unmodified `drv-stm32h7-hash`.

The unmodified image of Oxide's Gimlet server board (`app/gimlet/rev-f.toml`)
also boots, on an STM32H753 in its TFBGA240 package with two empty host
flashes. All 29 tasks start and none faults. The FPGA that sequences the
power is not modelled: the test ends after the sequencer task has sent the
complete bitstream and starts over, because CDONE stays low. There is no
`--board` for Gimlet.

Initialize `third_party/tock`, `third_party/libtock-rs` and `third_party/hubris`
without recursion and install each tree’s Rust toolchain and targets as in
[the workflow](.github/workflows/tock-hubris.yml). Tock also needs make
and elf2tab 0.13.0 on PATH or at `ESSIUN_ELF2TAB`. Allow about 7 GB of
scratch space per concurrent Hubris build.

```sh
ESSIUN_REQUIRE_TOCK=1 cargo test --release --locked -p essiun --test tock
ESSIUN_REQUIRE_HUBRIS=1 cargo test --release --locked -p essiun --test hubris
```

Without the require flags, missing tools or sources cause ignored trials.
Hubris trials are also ignored in debug builds, where they take about two hours.
Set `ESSIUN_HUMILITY` to a humility binary (with the patch below) to also
run `humility tasks`, `registers` and `probe` against both Hubris demos. CI
does not run this check.
Use `ESSIUN_TOCK_SET=smoke` for the PR console subset or
`ESSIUN_TOCK_CASES=process_console,leds` to select cases by name.
Nightly and manual runs cover both layers.

### humility

[humility](https://github.com/oxidecomputer/humility), Hubris's debugger,
attaches through probe-rs, so it can use essiun's Black Magic Probe server on
Nucleo-H743ZI2 and Nucleo-H753ZI. Both share device ID 0x450. The server models the SW-DP, AP0/AP1
AHB-APs and the AP2 debug APB, the ST and Cortex-M7 ROM tables, DBGMCU, the
core debug registers and the FPB. humility opens a new connection for every
command, so add `--bmp-keep-alive`: the server then accepts one client after
another and keeps running the firmware between them (until `--timeout`, if
given). It runs until killed and prints no final summary.

```sh
essiun run final.elf --board nucleo-h743zi2 --bmp 2345 --bmp-keep-alive &
humility -a build-demo-stm32h743-nucleo-image-default.zip -p 1d50:6018:127.0.0.1:2345 tasks
```

`final.elf` and the archive come from `target/<name>/dist/default/` of a
Hubris `cargo xtask dist` build. With humility at `5c0dc256` (2026-12),
`tasks`, `registers`, `ringbuf`, `readvar`, `stackmargin` and `probe` work.
probe-rs's Black Magic Probe driver has no default wire protocol and humility
does not choose one, so humility needs this change to attach to any BMP,
including essiun's:

```diff
--- a/humility-probes-core/src/lib.rs
+++ b/humility-probes-core/src/lib.rs
@@ fn open_probe_from_selector(
     probe.set_speed(speed_khz)?;
+    if probe.protocol().is_none() {
+        probe.select_protocol(::probe_rs::probe::WireProtocol::Swd)?;
+    }

     Ok(probe)
```

## Running on-target tests with `cargo test` (semihosting)

Install the `essiun` binary in `PATH`, then put this in the firmware project's `.cargo/config.toml`:

```toml
[build]
target = "thumbv6m-none-eabi"
[target.thumbv6m-none-eabi]
runner = "essiun test-runner --board pico"
rustflags = ["-C", "link-arg=-Tlink.x"]
```

For RP2350 Arm firmware, use the M33 target and runner:

```toml
[build]
target = "thumbv8m.main-none-eabihf"
[target.thumbv8m.main-none-eabihf]
runner = "essiun test-runner --board pico2"
rustflags = ["-C", "link-arg=-Tlink.x"]
```

Run `cargo test`. CLI users can also use `essiun run --semihosting` and `essiun check --semihosting`. Use `--board pico2`, `xiao-rp2040`, or `xiao-rp2350` for those Arm boards. `cortex-m-semihosting` output and exit, SYS_EXIT_EXTENDED status subcodes (including the raw [exit42 example](examples/semihosting-hello/tests/exit42.rs)), and `defmt-test` over `defmt-rtt` work. Add `-C link-arg=-Tdefmt.x` and `DEFMT_LOG=info` for defmt. The command line returned by `SYS_GET_CMDLINE` is the ELF file name followed by runner arguments separated by spaces; arguments with whitespace or quotes are double quoted, with backslashes and quotes escaped.

| Exit status | Meaning |
| --- | --- |
| 0 | Firmware success |
| 1–255 | Firmware exit status |
| 101 | Halt or lockup without semihosting exit |
| 124 | Virtual time limit |
| 2 | CLI, usage, or load error |

Firmware statuses 2, 101, and 124 collide with CLI error, halt, and timeout codes. The `error:`, `HALTED:`, or `TIMEOUT:` line on stderr identifies the emulator condition.

Working projects: [`examples/semihosting-hello`](examples/semihosting-hello/)
and [`examples/defmt-test-hello`](examples/defmt-test-hello/). `panic-probe`
emits a UDF that halts immediately with status 101 on all four Arm boards
(the runner defaults to `--fault-policy halt`, like probe-rs's HardFault
vector catch; pass `--fault-policy deliver` to run the firmware's fault
handlers instead).
Use a semihosting exit in the panic handler when tests need a specific status
or panic message. The default timeout is 10 s of virtual time; `--timeout <TICKS>`
overrides it.

Host file access is unavailable and stdin returns EOF. UART0 bytes are printed at the end, so their order relative to semihosting and RTT output is lost. `embedded-test`'s probe-rs list/run protocol is not supported yet. Semihosting supports RP2040/RP2350 Arm cores, not AVR or RISC-V.

## Web version

The browser UI lives in [`web/`](https://github.com/sksat/essiun/tree/main/web)
(React + Vite) and drives the emulator through the `essiun-wasm` bindings in
`web/bindings/`. It is deployed to <https://sksat.github.io/essiun/> from
`main`. See [web/README.md](https://github.com/sksat/essiun/blob/main/web/README.md)
for local development.

## Firmware coverage and profiling

`run` and `check` accept an ELF and can export source coverage, instruction hits,
and virtual-time profiles:

```bash
essiun run firmware.elf --coverage coverage.info --coverage-json hits.json \
  --profile-folded stacks.folded --profile-json profile.json --profile-top 10
genhtml coverage.info --output-directory coverage-html
flamegraph.pl stacks.folded > flamegraph.svg
inferno-flamegraph stacks.folded > flamegraph-inferno.svg
```

`--profile-top` prints to stderr. The profile uses observed single stepping;
`--coverage` also needs DWARF line information. `--profile-folded` has its own
name because `--profile` prints the separate emulator counters.

## Workspace layout

| Crate | Description |
|---|---|
| [`essiun-core`](https://crates.io/crates/essiun-core) | Architecture-agnostic emulation core (scheduler, bus fabric, board API) |
| [`essiun-coverage`](https://crates.io/crates/essiun-coverage) | Firmware coverage and virtual-time profiling |
| [`essiun-wave`](https://crates.io/crates/essiun-wave) | Waveform capture and export |
| [`essiun-peripheral-ip`](https://crates.io/crates/essiun-peripheral-ip) | Reusable peripheral IP models (PL011 UART, PL022 SSP, DW_apb_i2c) and SPI/I2C device models (loopback, echo, register file, W25Q NOR, 24Cxx EEPROM) |
| [`essiun-st-ip`](https://crates.io/crates/essiun-st-ip) | Reusable STMicroelectronics peripheral IP models (USART v1/v2, GPIO, TIM, stream and channel DMA, DMAMUX, SPI v1/v2/v3, I2C v1/v2) |
| [`essiun-circuit`](https://crates.io/crates/essiun-circuit) | External circuit / GPIO connection graph |
| [`essiun-rp-common`](https://crates.io/crates/essiun-rp-common) | Shared RP2040/RP2350 support |
| [`essiun-rp2040`](https://crates.io/crates/essiun-rp2040) / [`essiun-rp2350`](https://crates.io/crates/essiun-rp2350) / [`essiun-atmega328p`](https://crates.io/crates/essiun-atmega328p) | SoC emulators |
| [`essiun-stm32-mainline`](https://crates.io/crates/essiun-stm32-mainline) | Shared STM32 Mainline (Cortex-M3/M4/M7) SoC glue: NVIC, SCS, exception delivery, CPU bus view |
| [`essiun-stm32f411`](https://crates.io/crates/essiun-stm32f411) | STM32F411 Cortex-M4F SoC emulator |
| [`essiun-stm32f446`](https://crates.io/crates/essiun-stm32f446) | STM32F446 Cortex-M4F SoC emulator |
| [`essiun-stm32h743`](https://crates.io/crates/essiun-stm32h743) | STM32H743 and STM32H753 Cortex-M7 SoC emulator |
| [`essiun-stm32f103`](https://crates.io/crates/essiun-stm32f103) | STM32F103 Cortex-M3 SoC emulator |
| [`essiun-stm32g071`](https://crates.io/crates/essiun-stm32g071) | STM32G071 Cortex-M0+ SoC emulator |
| [`essiun-stm32l476`](https://crates.io/crates/essiun-stm32l476) | STM32L476 Cortex-M4F SoC emulator |
| [`essiun-rp-pico`](https://crates.io/crates/essiun-rp-pico) / [`essiun-rp-pico2`](https://crates.io/crates/essiun-rp-pico2) / [`essiun-xiao-rp2040`](https://crates.io/crates/essiun-xiao-rp2040) / [`essiun-xiao-rp2350`](https://crates.io/crates/essiun-xiao-rp2350) / [`essiun-arduino-uno`](https://crates.io/crates/essiun-arduino-uno) | Board profiles |
| [`essiun-nucleo-f411re`](https://crates.io/crates/essiun-nucleo-f411re) | Nucleo-F411RE board profile |
| [`essiun-nucleo-f446re`](https://crates.io/crates/essiun-nucleo-f446re) | Nucleo-F446RE board profile |
| [`essiun-nucleo-h743zi2`](https://crates.io/crates/essiun-nucleo-h743zi2) | Nucleo-H743ZI2 and Nucleo-H753ZI board profiles |
| [`essiun-blue-pill`](https://crates.io/crates/essiun-blue-pill) | Blue Pill board profile |
| [`essiun-nucleo-g071rb`](https://crates.io/crates/essiun-nucleo-g071rb) | Nucleo-G071RB board profile |
| [`essiun-nucleo-l476rg`](https://crates.io/crates/essiun-nucleo-l476rg) | Nucleo-L476RG board profile |
| [`essiun`](https://crates.io/crates/essiun) | Library facade over all crates, plus the `essiun` command-line runner, debugger, and test harness |
| `essiun-testkit` | Shared test helpers and fixtures (not published) |
| [`essiun-scenario`](scenario/) | Deterministic scenario runner and optional TypeScript front end (not published) |
| `essiun-wasm` | WebAssembly / browser bindings (not published to crates.io) |

## Design principles

- **TDD-first, specification-driven**: tests and specifications are written
  before the implementation; tests define correctness.
- **Correctness over performance**: determinism and instruction-level
  correctness come first; cycle-perfect optimization and JIT are deferred.
- **Virtual time**: all timing uses virtual time, not wall-clock, enabling
  deterministic execution and replay.

## Contributing

See [CONTRIBUTING.md](https://github.com/sksat/essiun/blob/main/CONTRIBUTING.md).
Security issues: see [SECURITY.md](https://github.com/sksat/essiun/blob/main/SECURITY.md).
Release history: [CHANGELOG.md](https://github.com/sksat/essiun/blob/main/CHANGELOG.md).

## License

Licensed under the
[Mozilla Public License 2.0](https://github.com/sksat/essiun/blob/main/LICENSE)
(MPL-2.0).

Test firmware uses the pinned Raspberry Pi pico-sdk submodule (BSD-3-Clause)
and keeps only short instrumented SDK instruction sequences, listed in
[THIRD_PARTY_NOTICES.md](https://github.com/sksat/essiun/blob/main/THIRD_PARTY_NOTICES.md).
The web UI uses CC0 board artwork.
None of that material is part of the published crates. The prebuilt binaries
and the web version bundle third-party Rust crates (and npm packages, for the
web version); their license texts ship as `THIRD-PARTY-LICENSES.txt` in each
release archive and at
<https://sksat.github.io/essiun/THIRD-PARTY-LICENSES.txt>.

The pico-sdk submodule is needed by RP2040/RP2350 multicore SDK, DCP/RCP/GPIOC test firmware, and the RP2040 firmware Makefile. The pico-examples submodule is needed by RP2350 SDK tests. Initialise them with `git submodule update --init third_party/pico-sdk third_party/pico-examples` (no recursive update needed).
