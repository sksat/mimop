# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is 0.x, a minor version bump (0.1 → 0.2) may contain
breaking changes to the library crates' APIs and to the CLI.

All crates in the workspace share one version and are released together.

## [Unreleased]

### Added

- [Run C2A](docs/running-applications.md#c2a) on the NUCLEO-H753ZI and send
  commands to it from C2A DevTools with `scripts/c2a-devtools.sh`.

- Connect a virtual USB cable on the board and use the USB terminal in
  the browser. Pico and Pico 2 include a **USB serial** echo sample.

- [USB serial](docs/connecting.md#usb-serial-port) for `run` and `check` via
  `--usb`, including input recording, replay and text assertions. The native
  web protocol and WASM bindings expose the cable, DTR and serial bytes.
- STM32H743 and H753 now support RAMECC diagnostics and two software-driven
  DAC channels with ADC loopback, plus RTC backup registers.
  Saved states for these chips and their Nucleo boards now use schema 21.

- [Open a native workbench](docs/browser.md#mimop-serve) with
  `mimop serve` to load firmware and projects, switch boards, wire components
  and save or restore snapshots from the browser.

- [Watch and control a native run](docs/browser.md#watch-a-run-in-the-browser)
  with `mimop run --web`. Browser inputs are included in `--record-input`.

- With ELF firmware, `--gdb` and `--bmp` print a connection command with the
  bound port and firmware path when the listener starts (#62).

- Run or check a [project](docs/projects.md) with board settings, firmware,
  connected components and a scenario in one directory.
- Choose a sample from **Project** or open it with `?project=press` in the browser.
  Changing firmware keeps the wiring, layout and scenario. Save the project
  as a ZIP or share a link with the board and component positions.

- Select the RJ45 connector on the Nucleo-H743ZI2 or H753ZI in the browser
  to connect a cable and inspect or save frames. Its LEDs show link speed
  and activity.

- Connected components in the browser show their pins and the wires to the board, and
  zoom and move together with it.
- Pins, analog inputs and buttons in the browser respond before firmware is
  loaded. Loading firmware keeps the levels and voltages set before it.
- Open sample projects with their wiring, view an ST7789 and operate GPIO
  buttons and joysticks with touch or keyboard. The CLI accepts the same
  controls with `--component`. The optional DMA Pico sample shows the game
  menu. WS2811 and I2S audio remain unavailable.

- The browser supports the nRF52840 DK and Seeed XIAO nRF52840 with
  interactive boards, RTT and defmt output, Embassy samples and saved states.
- RP2040 and RP2350 GPIO edge and level interrupts on both cores, including
  wake from WFI and WFE. Recreate saved states for Pico, Pico 2, XIAO RP2040
  and XIAO RP2350.
- Full-speed USB CDC ACM device emulation on the Blue Pill and Nucleo-H743ZI2
  and H753ZI user connectors. Nucleo-F411RE, F446RE and L476RG support an
  external connector on PA11/PA12. Recreate saved states for these STM32
  SoCs and boards.
- `mimop run` and `check` support ELF firmware on the nRF52840 DK and
  Seeed XIAO nRF52840. Both boards provide GPIO, GPIOTE, PPI, RTC, TIMER,
  RTT and defmt, LED events, VCD recording and saved states.
  `LedStates::Quad` exposes all four DK LEDs.
- Seeed Studio XIAO CH32X035 in the CLI and web UI, with a green LED,
  R and B inputs, USART1 console, GPIO waveforms and an ELF blink and echo sample.
  CH32X035 snapshots now include package wiring and UART timing (schema 6).
- RP2040 and RP2350 SPI master transfers now run at the programmed serial
  rate, including DMA and loopback. Connect SPI components with `--component`
  and save an ST7789 screen with `--screenshot`. Recreate RP saved states.
- STM32F103C8, F411RE, F446RE, G071RB and L476RG main flash programming,
  erase and BMP support for probe-rs downloads. Recreate saved states for
  these boards. BMP stores now respect the flash controller on H7 too.

- The web UI shows a memory map: what the loaded ELF file puts in flash and in each RAM, with the program counter and the stack pointer.
- STM32 independent and window watchdogs on every board, including early
  warning interrupts, debug freeze, reset flags and the `watchdog-reset` fault.
  STM32 SoC and board save formats have changed. Recreate saved states with
  this version.
- RP2040 and RP2350 now support timed 7-bit I2C masters and targets,
  including clock stretching, ABORT, TX_CMD_BLOCK, interrupts and DMA.
  Connect I2C0 and I2C1 through GPIO pins or drive an external master
  from a script, replay or scenario. The board API returns ACKs and read data.
- QingKe V4C and CH32X035F7P6 emulator crates with direct ELF loading,
  PFIC, hardware register stacking, SysTick, GPIO, TIM2, EXTI, USART1–4
  (8N1) and USART byte transfers through DMA1. Integration tests exercise
  the unmodified ch32-hal `blinky`, `uart_tx`, `uart_echo` and `exti`
  examples through timed pad changes. Versioned snapshots preserve nested
  interrupts and in-flight serial transfers. The emulator skips idle cycles
  and reuses the Hazard3 instruction decode cache.

- RP2040 and RP2350 DMA control blocks, simultaneous triggers, rings,
  byte swapping, checksum sniffing, pacing timers and priority scheduling.
  DMA shares peripheral decoding with the CPU and distinguishes bus errors
  from unsupported registers. RP2350 checks ACCESSCTRL and chains after
  the final write. Board and SoC save states now require schema 8 for
  RP2040 and schema 9 for RP2350.
- RP2040 and RP2350 IO_BANK0 overrides and live GPIO status, direct ELF
  flash operations, and optional dma-cpu UART end-to-end tests on Pico and Pico 2.
- RP2040 direct ELF SDK ROM tables, core reset via AIRCR.SYSRESETREQ,
  and XIP stream reads with DMA pacing.
- RP2350 QMI direct-mode DMA access and FIFO requests in direct ELF boot.

- STM32H743 and H753: ADC1, ADC2 and ADC3 with regular and injected sequences, hardware triggers, DMA and BDMA, oversampling, analog watchdogs, differential inputs, calibration and the internal temperature, reference and battery channels. Host voltages reach the 28 analog pins of the Nucleo boards through input files, scenarios and the web UI. Unmodified stm32h7xx-hal, STM32Cube HAL, Embassy and Zephyr firmware reads the expected values. Dual mode, the injected queue and DFSDM halt with a reason. The SoC and board state schemas move to version 14.
- RP2040 and RP2350 boards now emulate a full-speed USB device with a virtual host for the first CDC ACM serial port. Firmware that uses pico-sdk stdio over USB, TinyUSB or Embassy can exchange bytes through `BoardInput::usb()`. Hazard3 supports polling only.
- ATmega328P boot firmware can erase and program flash pages with SPM, read fuses and signatures, set lock bits and move interrupt vectors. Arduino UNO accepts `--lfuse`, `--hfuse`, `--efuse` and `--lock-bits`. Unwritten flash defaults to `0xFF`. ATmega328P and UNO saved states use schema 2 and retain pending operations.
- RP2350: the three PIO blocks are version 1, so pico-sdk programs that use the new features run. This adds `mov` to and from the RX FIFO storage, `mov pindirs`, `wait jmppin`, interrupts to the previous and next block, the synchronized enable and clock restart, `IN_COUNT`, `GPIOBASE` for GPIO 16–47 on the QFN80 package, all eight flags in the interrupt registers, and delivery of the PIO interrupts to both cores, which was missing. The state schema of RP2350, Pico 2 and XIAO RP2350 is now 6, so earlier states are rejected. In the library, `mimop_rp_common::pio` gains `PioBlockV1`, and `PioBlock` no longer has `with_regmap`.
- RP2350 Cortex-M33 executes Secure VLSTM and VLLDM, tracks CONTROL.SFPA across exceptions, and saves S16–S31 when FPCCR.TS is set.
- STM32H743 and H753 firmware can program and erase the embedded flash: key sequences, the 256-bit write buffer, sector, bank and mass erase with datasheet timing, error flags, the FLASH interrupt and sector write protection. Code and data in a busy bank wait until it is done, and the other bank stays readable. The unmodified stm32h7xx-hal `flash` example and Zephyr's flash driver tests pass. Bank swap, the CRC unit, other option bytes and DMA writes to flash halt with a reason. The SoC and board state schemas move to version 13.
- CCR.BFHFNMIGN on the Cortex-M7: at negative priority, precise bus faults of loads and stores are recorded but not taken.
- `mimop run --uart PORT=ENDPOINT` connects a UART to another program through a pseudo-terminal, a TCP port on 127.0.0.1 or an output file, as raw bytes. `--speed` keeps a run at a multiple of wall-clock time. `--record-input` records what the peer sent, and the run prints the `--input` and `--timeout` that replay the session without it. `run` and `check` warn if a run ends before the scheduled input. In `mimop-record`, `Session::push_host_input` applies input at the current boundary and records it.
- `scripts/fprime-gds.sh` runs the F Prime ground system (GDS) against the emulated board (docs/running-applications.md).
- F Prime, NASA's flight software framework, runs on Zephyr in the emulator on Pico, Pico 2 and Nucleo-H743ZI2. `mimop/tests/fprime.rs` sends commands at fixed virtual times and checks the events and telemetry in the UART frames. `scripts/fprime.sh` clones the pinned upstream commits, and `.github/workflows/fprime.yml` runs the tests nightly.
- `mimop run` and `check` connect the Ethernet port of the Nucleo-H743ZI2 and H753ZI: `--ethernet` plugs in the cable, `--pcap FILE` captures both directions, and `--pcap-in FILE --pcap-in-at TIME` sends the frames of a pcap file at virtual times that hold across clock changes. Input scripts gain `ethernet = "plug"`, `"unplug"` and `"frame"`. In the library crates, `InputCapabilities` gains `ethernet`, `Action` gains `Ethernet`, `BoardInput::ethernet` returns the port and `BoardSystem::run_until_clock_change` stops at clock changes on boards whose `stops_at_clock_changes` is true. On these boards `t` in input scripts now holds across clock changes. The run warns about sent frames that never reached the firmware, for example because the link was not up.
- The web UI plugs in the Ethernet cable of the Nucleo-H743ZI2 and H753ZI, lists the frames of both directions and saves them as pcap. The sample "Ethernet: ARP, ping and echo" and the example scenario `nucleo_eth_udp.ts` show both sides of a connection. The WASM bridge gains `set_ethernet_cable`, `ethernet_cable` and `drain_ethernet_frames`.
- TypeScript scenarios play the Ethernet peer of the Nucleo-H743ZI2 and H753ZI: `s.ethernet` plugs and unplugs the cable, sends frames and matches firmware frames for `s.wait`, `s.count` and monitors, and `s.net` builds and parses Ethernet, ARP, IPv4 and UDP on every board. A failed run lists the last firmware frames. `mimop run --scenario` prints the warnings of the outcome. In the Rust scenario API, `Ctx::ethernet` does the same with raw bytes, and `Session::observe_frames` in `mimop-record` returns the frames of both directions.
- Ctrl-C during `mimop run` or `check` with `--pcap`, `--vcd` or `--record-input` finishes the files and exits with status 130.
- The Cortex-M0+ MPU (PMSAv6, 8 regions per core) and unprivileged execution on RP2040, including faults on exception entry and return. Tock 2.3 runs its apps on Pico. Firmware that leaves the MPU off runs no protection checks; DESIGN.md §6 has the measured native and WASM speeds, which vary by a few percent either way. The saved-state schema of RP2040, Pico and XIAO RP2040 is now 3, so states saved by earlier builds are rejected.
- Nucleo-H753ZI (`--board nucleo-h753zi`) shares the MB1364 board profile with H743ZI2 and adds STM32H753 HASH and CRYP with interrupts and DMA. Tests cover Zephyr crypto, Embassy firmware and the Hubris demos and kernel suites on both H7 boards. State schema 11 distinguishes the two parts.
- STM32H743 / H753 QUADSPI in indirect mode, with W25Q flashes that Rust code attaches (`attach_qspi_flash`), and the TFBGA240 package (`Config`, `Package`) next to LQFP144. `SpiNor::w25q256jv` adds a 32 MiB part with 4-byte-address commands. The unmodified Hubris image of Oxide's Gimlet board starts all its tasks and sends its FPGA bitstream; the FPGA is not modelled. The SoC and board state schemas move to version 12, so earlier states are rejected.
- The Cortex-M0+ MPU and unprivileged execution on STM32G071, on the model RP2040 uses. Setting MPU_CTRL.ENABLE no longer halts, an exception return that restores T=0 now faults, and so does an exception whose vector has bit 0 clear before its handler runs. A state saved before the first step now continues exactly like the original after a restore. The saved-state schemas of STM32G071 and Nucleo-G071RB are now 6, so earlier states are rejected.
- `--gdb` on Nucleo-F411RE, F446RE, L476RG, G071RB, H743ZI2, H753ZI and Blue Pill. GDB sees the board's register set (d0-d15 and fpscr on the FPU boards, basepri and faultmask on Armv7-M), RAM and flash, and the core and peripheral registers, including CPUID, the MPU, DWT and FPB. Breakpoints on an exception handler's first instruction fire, and a step that takes a pending exception stops at the handler entry. Hardware watchpoints are not offered; GDB's software watchpoints (`set can-use-hw-watchpoints 0`) work.
- `--bmp` on Nucleo-H743ZI2 and Nucleo-H753ZI: probe-rs and Hubris's humility attach through the Black Magic Probe remote protocol (SW-DP, AHB-APs, the debug APB, ST and Cortex-M7 ROM tables, FPB rev 2). `--bmp-keep-alive` accepts one client after another, as humility reconnects for each command. humility needs a one-line patch to select SWD (mimop/tests/README.md).
- `--rtt` on Pico 2, XIAO RP2350, Nucleo-G071RB, Nucleo-H743ZI2 and Nucleo-H753ZI, and the H7 scan covers SRAM1–4. Boards are chosen by `rtt_capability()`. Only up channels are read; down-channel input is not supported on any board.
- New crates `mimop-gdb` (the Cortex-M gdbstub target shared by RP2040 and the STM32 boards) and `mimop-bmp` (the BMP remote server, generic over a `DapTarget`).

- Pin-routed SPI and I2C components on Blue Pill and Nucleo-F411RE, F446RE, G071RB, L476RG, H743ZI2 and H753ZI. `run` and `check` accept repeated `--component` options and report each component at the end of a run, warning only if its signals were never routed together. In `check`, fixture `component` arrays append in fixture order after command-line components. Both commands attach TypeScript scenario components declared with `export const components: ComponentSpec[]` last. The web “Components” panel explains each unrouted signal, marks the component pins on the board drawing and shares wiring through the v3 share-link `component` parameter.
- Cortex-M7 profile in `mimop-cortex-m` with Armv7E-M, FPv5-D16 single-precision instructions and bit-exact double-precision arithmetic.
- The Cortex-M7 profile uses the shared Armv7-M Mainline PMSAv7 MPU with 16 regions, MemManage faults and escalation to HardFault.
- STM32H743ZI rev V SoC (`mimop-stm32h743`) and Nucleo-H743ZI2 board (`mimop-nucleo-h743zi2`) with fractional PLL1–3, CPU clocks up to 480 MHz, GPIO A–K, EXTI interrupts and events, TIM1–8 and TIM12–17, eight USART/UART instances and USART3 virtual COM.
- STM32H743 LPUART1 with selectable kernel clock and fractional baud rates. DMAMUX2 routes LPUART1 RX/TX to BDMA, which also supports D3 memory copies.
- Software-requested STM32H743 MDMA transfers include TCM access, data packing, repeated blocks and linked lists.
- STM32H743 Ethernet: the MAC, its DMA and MDIO, and the Nucleo-H743ZI2's LAN8742A PHY. Unmodified Hubris and embassy-net drivers exchange frames, and the stm32h7xx-hal example initialises the MAC and PHY and follows the link. `NucleoH743zi2System` gains `plug_ethernet`, `unplug_ethernet`, `push_ethernet_frame` and `take_ethernet_frames`; the cable starts unplugged. The SoC and board state schemas move to version 10.
- STM32H743 USART RTS/CTS flow control, and the readable unique ID, flash size and line ID. Hubris's H743 demo now runs with strict MMIO.
- STM32H743 DMA1/2 memory copies, DMAMUX1 USART transfers, FMC startup registers and deterministic polling RNG. Nucleo tests cover ST SystemInit, CMSIS 6 cache operations, newlib double math and six more HAL examples.
- Nucleo-H743ZI2 Embassy examples cover TIM2 at 64 and 480 MHz CPU clocks, EXTI, blocking and DMA virtual COM echo, and defmt over RTT. RCC_PLLCKSELR preserves the source and dividers of enabled PLLs.
- A Nucleo-H743ZI2 HAL example enables both caches before switching to 480 MHz.
- STM32H743 icount workloads cover FPv5-D16 arithmetic and conversions (`fp64_loop`), DTCM accesses with the MPU off and on (`mem_loop` and `mpu_loop`) and 1 KiB AXI SRAM to DTCM transfers (`mdma_loop`).
- CLI support for `--board nucleo-h743zi2`, including RTT in DTCM and AXI SRAM, fault injection and lenient MMIO.
- Nucleo-H743ZI2 in the web UI with a Nucleo-144 board profile, Zio and morpho headers, three independent LEDs and three firmware samples.
- STM32F446RE SoC (`mimop-stm32f4`) and Nucleo-F446RE board (`mimop-nucleo-f446re`) with 180 MHz overdrive, USART2 virtual COM, RTT, lenient MMIO and versioned state save/restore. Available in the CLI (`--board nucleo-f446re`); the web UI does not offer it yet. The shared SoC and Nucleo-64 implementations in `mimop-stm32f4` are generic over the F4 chip (`F4Chip`, `Stm32f4System<C>`, `Nucleo64F4<B: NucleoProfile>`); the F411 type names remain as aliases.
- STM32G071RB SoC (`mimop-stm32g071`, Cortex-M0+) and the Nucleo-G071RB board (`mimop-nucleo-g071rb`, `--board nucleo-g071rb`): RCC/PLL, GPIO, EXTI, USART1/2, LPUART1, TIM1/2/3/6/7/14/15/16/17, DMA1 + DMAMUX, ADC1 and SysTick. The board supports versioned state save/restore, lenient MMIO and register, memory, and VCP RX fault injection. `mimop-stm32-common` gains the G0 USART v2 / LPUART engine (`usart_v2`), the channel DMA engine (`dma_channel`), DMAMUX (`dmamux`) and the GPIO BRR capability.
- STM32L476RG SoC (`mimop-stm32l476`, Cortex-M4F) and the Nucleo-L476RG board (`mimop-nucleo-l476rg`, `--board nucleo-l476rg`): MSI/HSI16/PLL/PLLSAI1/PLLSAI2 clocking with VOS and flash-latency checks, GPIO, EXTI, USART1–3, LPUART1, TIM1–8 and TIM15–17, DMA1/2 with CSELR request selection, ADC1–3 and Stop 0/1/2 with GPIO and serial wakeup. The board supports RTT, versioned state save/restore, lenient MMIO and fault injection, and the web UI offers it with UART hello and B1 interrupt samples. `mimop-stm32-common` gains the L4 DMA request selector (`dma_cselr`), and `mimop-stm32-common` / `mimop-stm32-common` gain hooks for Stop-mode clock gating, USART v2 kernel clock ratios and chip SRAM aliases.
- SPI and I2C on STM32F411, STM32F446, STM32F103, STM32G071 and STM32L476 (F411 SPI1–5, F446 SPI1–4, F103/G071 SPI1–2, L476 SPI1–3; I2C1–3, or I2C1–2 on F103/G071), with DMA requests, EV/ER (G071: combined) interrupts and virtual-time frame and bit timing. Previously these blocks halted in strict MMIO. `mimop-stm32-common` gains four register generations: `spi` (F1/F4 SPI v1), `spi_v2` (G0/L4 FIFO SPI), `i2c` (F1/F4 I2C v1) and `i2c_v2` (G0/L4 NBYTES/RELOAD/AUTOEND), plus `spi_cs` for GPIO chip selects. All are seven-bit, single-master only; slave mode, I2S, SPI CRC, half-duplex, receive-only and TI mode, and I2C 10-bit addressing, SMBus, PEC and general call halt as unsupported. F446 FMPI2C1 remains unmodelled.
- `mimop-components` gains `spi_target` (`SpiPort`; loopback, echo, register file and W25Q NOR models) and `i2c_target` (`I2cPort`; 24Cxx EEPROM and register file models). The models are serializable, so attached components are saved with the emulator state.
- STM32F411/F446/F103/G071/L476 SoCs and their boards gain `attach_spi_component(id, model, cs)`, `attach_i2c_component(id, model)`, `spi_port(id)` and `i2c_port(id)`. These low-level APIs attach to a controller independently of pin routing. An optional GPIO pin acts as an active-low SPI chip select. Attach components after `load_elf`; MCU resets keep them.
- The instruction-count gate gains `spi_loop` and `i2c_loop` workloads on STM32F411 (SPI/I2C v1) and STM32G071 (SPI/I2C v2).
- SPI1–6 and I2C1–4 on STM32H743 and Nucleo-H743ZI2, with kernel clock selection (SPI123SEL, SPI45SEL, SPI6SEL, I2C123SEL, I2C4SEL), DMA1/2 requests through DMAMUX1, SPI6/I2C4 requests through DMAMUX2 and BDMA, and EV/ER interrupts. Previously these blocks halted in strict MMIO. `mimop-stm32-common` gains `spi_v3`, the H7 SPI generation: TSIZE and endless transfers with CSTART/CSUSP/EOT/TXTF/TXC, FTHLV packets, frames of 4–32 bits (4–16 on SPI4–6), 16- or 8-byte FIFOs and MASRX. SPI v1/v2 share its frame timing and byte packing. With CFG2.SSOE, the SPI drives its NSS pads and selects components attached with a chip select on that pad. Slave, receive-only, half-duplex, CRC, TI mode, TSER reload and I2S halt as unsupported. Components with a 17–32-bit frame see two exchanges. RCC_D3AMR is stored.
- The STM32H743 attach API matches the other STM32 SoCs (`attach_spi_component`, `attach_i2c_component`, `spi_port`, `i2c_port`), and the instruction-count gate gains STM32H743 `spi_loop` and `i2c_loop`. DMA1/2 LISR/HISR, SPI SR and I2C ISR polls are fast-forwarded.
- STM32F103C8 (Cortex-M3) and Blue Pill support in the CLI (`--board blue-pill`), web bindings and scenarios (`"blue-pill"`), with 72 MHz PLL operation, GPIO/AFIO, EXTI, USART1–3 and SysTick.
- Deterministic one-shot SRAM, watchdog, UART RX line-error, and RP DMA bus-error fault requests in input scripts and Rust/TypeScript scenarios, with applied-tick recording for replay (`mimop faults --board` lists what each board accepts).
- Deterministic firmware coverage and virtual-time profiling: `mimop run|check --coverage` (lcov from DWARF), `--coverage-json` (retired count per instruction), `--profile-folded` (folded stacks weighted in virtual ticks), `--profile-json` (self and inclusive ticks), and `--profile-top N` (per-core stderr table), on every board. `FNDA` counts function entries, excluding loops back to the entry. The folded flag is `--profile-folded` because `--profile` is the existing boolean `ProfileCounters` flag. `test-runner` does not offer these outputs because it runs many firmware cases; `--scenario` is rejected. New `mimop-coverage` crate and `BoardSystem::step_one_observed` / `ExecObserver` API.
- RP2350 RomFlash boot on Pico 2 and XIAO RP2350 with pinned A2/A3/A4 mask ROM images, Secure-only SAU/IDAU/TT, blank OTP, QMI and SPI NOR flash, real ROM core 1 launch and reset paths, and state save/restore. The ROM is supplied through `--bootrom` or `MIMOP_RP2350_BOOTROM` and checked by SHA-256 on restore.
- RP2040 RomFlash boot with `--boot rom-flash` and a user-supplied official boot ROM via `--bootrom` or `MIMOP_RP2040_BOOTROM`, including DW_apb_ssi, SPI NOR flash, and the XIP gate. RomFlash states store only the ROM SHA-256 and require the same ROM with `--load-state`.
- Versioned emulator state save/restore and `SaveState`/`fork` library APIs; CLI `--save-state`, `--save-state-at`, and `--load-state`.
- `fork()` now returns `Result<Self, StateError>` for every SoC and board.
- `--mmio strict|lenient` for RP2040, RP2350, STM32F411, STM32F446, STM32F103 and STM32L476. Strict remains the
  default; lenient mode treats real but unmodelled peripheral blocks as
  deterministic plain registers with their documented reset values (0 if
  unknown) and warns once per register with the first-access tick. The policy, values,
  and warning history survive state save/restore.
- RP2350 SPI0/1, I2C0/1, ADC and PWM models, with host ADC inputs on Pico 2 and XIAO RP2350.
- STM32F411 ADC1, timer PWM/output compare and input capture on AF pins, with host analog inputs on Nucleo-F411RE (web analog input panel).
- RP2040 WATCHDOG timeout and forced resets, scratch-vector boot, RP2040-E1 erratum, and RUN-pin reset input on Pico and XIAO RP2040.
- RP2350: unmodified pico-sdk 2.3.1 firmware (pico-examples `hello_serial`,
  `blink`, `hello_timer`) runs on Pico 2 and XIAO RP2350. This adds an HLE
  boot ROM function table, IMAGE_DEF flash-image boot, and register models for
  RESETS, CLOCKS (including the FC0 frequency counter), XOSC, PLL_SYS/USB,
  TICKS, WATCHDOG, PSM, PADS, IO_QSPI, SYSINFO, SYSCFG, BOOTRAM and USBCTRL.
  PL011 TX is paced on the wire.
- RP2350: FreeRTOS-Kernel V11.3.3 (generic `GCC/ARM_CM33_NTZ` port,
  single core, Secure state only) runs as an end-to-end test subject,
  covering lazy FP stacking across task switches and inside ISRs, BASEPRI
  critical sections and PSPLIM stack-overflow delivery. The
  instruction-count gate gains an `rp2350/freertos/run_until` workload, so
  it now needs the `third_party/freertos-kernel` submodule.
- `Rp2350System::leniencies()` reports where the RP2350 model is more
  permissive than silicon. The CLI prints this as `model leniency:` with
  `--verbose`, and `--trace` now works on RP2350 boards. New public modules:
  `mimop_rp2350::{bootrom, image_def, leniency, sysctrl}`.
- `scripts/fetch-pico-sdk.sh` fetches the pinned pico-sdk and checks its commit.
- Warm reset input for TypeScript and Rust scenarios.
- Arm semihosting Cargo runner, `run`/`check --semihosting`, and on-target test examples.
- TypeScript scenarios through CLI `--scenario`, backed by the unpublished
  `mimop-scenario` crate.
- `mimop-cortex-m`: shared Cortex-M CPU cores. It holds the ARMv6-M
  (Cortex-M0+) state, decoder, decode cache and executor, generic over a
  static `V6mProfile`; exception entry / return, NVIC and the fused loops stay
  in the SoC crates.
- `mimop-stm32-common`: STMicroelectronics peripheral IP engines shared by STM32
  SoC crates (USART v1, MODER-type GPIO, timers, stream DMA). The engines are
  generic over an instance trait (`TimInstance`, `GpioPortInstance`) whose
  static capability table the SoC crate supplies.
- STM32H743 low-power modes: SLEEPDEEP enters system Stop or Standby according to PWR_CPUCR instead of halting. GPIO EXTI wakes Stop, and so do USART/LPUART receivers with UESM and an HSI, CSI or LSE kernel clock. On exit, Stop sets STOPF and selects HSI or CSI per RCC_CFGR.STOPWUCK. Standby resets through the WKUP pins and keeps the SBF and WKUPF flags. With PWR_CPUCR.RUN_D3 set, I2C4, SPI6, LPUART1 and BDMA keep running while the CPU is stopped, so the stm32h7xx-hal `i2c4_bdma` example finishes its I2C4 BDMA read when I2C4_EV is masked. Mixed domain standby, Standby with WKUPF pending, UESM with other kernel clocks and Stop with I2C WUPEN halt as unsupported.
- Timer update and capture/compare DMA requests (DIER.UDE, CC1DE–CC4DE) on STM32F411, STM32F446, STM32F103, STM32G071 and STM32H743, as on the STM32L476. Requests use the RM request tables or DMAMUX ids. Timer TRIG/COM requests and DMAR bursts still halt.
- Timer master mode (CR2.MMS TRGO) and regular ADC external triggers (EXTEN/EXTSEL) from timer TRGO, capture/compare and EXTI11 on STM32F411, STM32F446, STM32G071 and STM32L476. STM32F103 gains its TIM3_TRGO selection. Injected external triggers and TRGO2 still halt.
- Board E2E firmware on all six STM32 boards drives PWM duty tables through timer update DMA and runs TRGO-triggered ADC scans with circular DMA; Nucleo-H743ZI2 adds a Stop/EXTI wake firmware, and Nucleo-F411RE runs the upstream embassy `ws2812_pwm` example. The instruction-count gate gains STM32F411 `tim_dma_pwm` and `adc_scan_trgo` and STM32H743 `stop_wake`.
- RP2350: SCR on the Cortex-M33. SEVONPEND signals an event for every new pending interrupt, enabled or not. SLEEPONEXIT sleeps when the outermost handler returns. SLEEPDEEP sleeps like a normal sleep, and `Rp2350System::leniencies()` reports it. The saved-state schemas of RP2350, Pico 2 and XIAO RP2350 change from 2 to 3, so earlier states are rejected.

### Changed

- RP2040 batches PIO clocks during sleeping-core DMA when a state machine
  repeats an unchanged TX stall or jumps to itself without driving pins.
  DMA replay checks only SRAM stores for overlap with fetched code.
- RP2040 and RP2350 use a shorter path for a cached PIO OUT when only
  one state machine is due in the block and no FIFO read is needed.
- STM32H743 and H753 can batch continuous ADC scans into circular DMA
  buffers in D2 SRAM and skip verified calibration and watchdog feed loops.
- RP2040 reuses recurring DMA transfers while the cores sleep and resolves
  PIO pin changes with fewer GPIO calculations. Saved states remain compatible.

- RP2040 can now run PIO alongside DMA while the cores sleep and copy consecutive SRAM transfers in batches.

- The CLI now owns debug listeners. SoC crates expose Cortex-M debug operations
  without pulling GDB or BMP into WASM. Use `mimop_gdb::GdbTarget` for GDB and
  `mimop_bmp::serve` for a BMP stream.

- RP2040 DMA now batches consecutive register writes and timer reads while the cores sleep.

- Released RP2040 and RP2350 Bank 0 inputs now follow the firmware's pull
  settings. A pulled-up button reads high when released and low when grounded.
  Recreate saved states for both SoCs and their boards.
- `--stepping` is now `--revision` and `--erratum` is now `--errata`, which also takes a
  comma-separated list. The boot ROM download scripts take `--revision` too.
- The web UI draws the Arduino UNO to scale, with its connectors, parts and all header pins.
- RP2040 pads follow SIO only after firmware selects it in FUNCSEL, as on the
  chip. Address 0 holds the ROM tables, so a board without firmware faults
  instead of running zeros. On the RP2350, GPIO_IN also reads driven pads.
- `--timeout` and `--save-state-at` now require units. Use `200ms` for virtual time from startup or restore, or `25000000tick` for an absolute clock position. Durations follow clock changes. `--gdb` rejects `--timeout`.
- PIO programs that spend their time in delays or wait for data take fewer host instructions: 4 to 18% on RP2040 and 6 to 9% on RP2350 in the WS2812 and UART workloads.
- Straight-line code between 8 KiB and 32 KiB no longer runs 2 to 4 times slower on RP2040 and the STM32 SoCs. Most firmware is unaffected; images whose hot regions collided in the decode cache, such as F Prime on Pico, take up to 8% fewer host instructions. Each RP2040 or STM32G071 core uses 192 KiB more memory, and each RP2350 or other STM32 system 288 KiB more. RP2040 code in SRAM that writes to a variable next to itself no longer empties both decode caches on every store, and programming flash through the RP2040 SSI no longer empties them on every byte. Two RP2040 systems in the same state now always save the same bytes; before, a fork could differ from its original in one internal flag.
- RP2350 code that does not fit the block cache runs about as fast as without block chains again. It was 1.5 to 9 times slower, and even 4 KiB of functions aligned to 64 bytes rebuilt every block on each visit. The overflow benchmarks run 2.7 to 5.3 times faster, natively and in WASM, and a Tock app that calls many small functions 1.4 times. A few short loops run slightly slower, for example a DMA copy loop by 4% in WASM. Results are unchanged.
- STM32H743 lenient MMIO (`--mmio lenient`) now uses the batched path and sleep fast-forward instead of running one instruction per step. Hubris on Nucleo-H743ZI2 goes from about 0.06x to about 13x real time; results and saved states are unchanged.
- RP2040 and STM32G071 stay in the batched path while the MPU is on or Thread mode is unprivileged. An unprivileged loop takes 61% fewer host instructions on RP2040 and 37% fewer on STM32G071. RP2040 windows also no longer end at every RTC second, which kept Tock on Pico out of the batched path; with both changes a compute app on Tock takes 82% fewer. Results and saved states are unchanged.
- STM32 SoCs with a PMSAv7 MPU cache grants per address window and use the multiword SRAM path with the MPU on. Hubris on Nucleo-H743ZI2 takes about 46% fewer host instructions in steady state; faults and saved states are unchanged.
- STM32 SoC and board saved-state schemas now include SPI/I2C transfers, attached components, pin routing and routing history. Earlier states are incompatible. With the timer DMA and H743 low-power change below, and the ST-LINK MCO HSE, Cortex-M4 MPU and operating-limit policy and warnings that the Zephyr support adds, the SoC/board versions become 9/9 for F103, 6/6 for F411, 5/5 for F446, 6/6 for G071, 4/4 for L476, and 8/8 for H743.
- STM32H743 register behaviour now follows RM0433 Rev 9 and PM0253 Rev 6. SYST_CALIB changes from 60000 to `0x3E8`, EXTI SWIER self-clears and DMAMUX1 DMAREQ_ID/SYNC_ID/SIG_ID use 7/3/3 bits. A running PLL retains its fraction when FRACEN clears and latches FRACR on the next rising edge. AHBSCR resets to `0x800` and BOOT_CURR/BOOT_PRGR to `0x1FF0_0800`.
- `mimop_rp2040::cpu::{state, decode, decode_cache, execute}` now re-export
  `mimop_cortex_m::v6m`; `CpuState`, `Registers` and `Apsr` are aliases of
  the generic types for the Cortex-M0+ profile. Existing paths keep working.
- `mimop_stm32f4::{usart, gpio, tim, dma}` now re-export `mimop_stm32_common::ip`;
  `Tim` and `GpioPort` are aliases of the generic engines for `TimId` /
  `PortId`. Existing paths and the `TimId` / `UsartId` / `PortId` methods keep
  working. Breaking: `TimCapabilities` no longer has `apb2` (use
  `TimId::apb2()`) and gains per-register implemented masks and the OR TI
  remap, so code that builds it with a struct literal must add the new fields.
- Saved states include pending timer DMA requests and the H743 low-power state, so earlier states are rejected. Schema versions change from 3 to 4 for STM32F411 and Nucleo-F411RE, from 2 to 3 for Nucleo-F446RE, from 6 to 7 for STM32F103 and Blue Pill, from 2 to 3 for STM32G071 and Nucleo-G071RB, and from 5 to 6 for STM32H743 and Nucleo-H743ZI2.

### Fixed

- On RP2040 and RP2350, writing an IO_BANK0 INTR alias clears only the
  requested GPIO edges.

- RP2040 and RP2350 now deliver PIO and PWM pin changes to SPI components
  during batched runs. Recreate saved states for these chips and their boards
  with schema 14 for RP2040 and 15 for RP2350.

- The browser holds a click on a button or a pin for at least 50 ms of virtual time,
  so firmware that polls its inputs sees it on runs slower than real time.
- The scenario editor in the web UI no longer drops characters when the page renders slower than the user types.
- Firmware `BKPT` now stops GDB with SIGTRAP on RP2040 and STM32 boards. With halting debug enabled over BMP, the core stops at the instruction and reports DFSR.BKPT. A debugger can set the PC and run the next function, including calls to the STM32H7 flash loader in RAM.
- RP2040 and STM32G071 deliver HardFault for `BKPT` when halting debug is disabled and lock up if HardFault cannot preempt. The semihosting runner still intercepts `BKPT #0xAB`.

- Arduino UNO: undefined opcodes halt with a reason. They used to run as `NOP`.
- RP2040 and STM32G071: the Cortex-M0+ raises HardFault on `IT` instead of ignoring it, so code built for a larger core no longer runs with its conditions dropped.
- STM32H743 and STM32H753: the write of ST's flash loader to the reserved `C2_AHB3ENR` is ignored instead of halting.
- Web UI: the pin names of the Nucleo boards sit next to their pins without covering them, and the two-column morpho headers are shown. The Pico boards follow the official pinout: pin numbers in boxes of their own, and orange, vertical names straight below the debug pads.
- A UART input longer than 512 bytes no longer stops a run on Pico with "UART retry tick does not advance".
- STM32G071 and RP2350 set the event register of the core on exception entry and return, as the other Cortex-M SoCs already did. A WFE that follows an interrupt now completes at once instead of sleeping.
- STM32F411 and STM32F446: a SysTick interrupt that becomes pending as `step_one` returns sets the event register (SCR.SEVONPEND) at once, as `run_until` already did. Saved states taken at that tick no longer depend on how the run was stepped.
- STM32G071: an EXTI event or SEVONPEND no longer ends a WFI sleep. STM32G071 and RP2040: an interrupt masked by PRIMASK no longer ends a WFE sleep unless SCR.SEVONPEND is set. The saved-state schemas of STM32G071 and Nucleo-G071RB change from 6 to 7, so earlier states are rejected.
- RP2350: an interrupt that is masked, or cannot preempt the active handler, no longer ends a WFE sleep unless SCR.SEVONPEND is set.
- RP2350: a core whose reservation at the global exclusive monitor ends now receives an event. A write by the other core or by DMA ends it, and so does the core's own store-exclusive. A lock waiter that sleeps in WFE after a load-exclusive wakes on the store that releases the lock, even without SEV, and the first WFE after taking a software spin lock completes at once, as pico-sdk expects. A debugger write also ends the reservations of both cores, which approximates silicon.
- STM32H743 and H753 keep the contents of every RAM over a system reset (SYSRESETREQ and NRST) instead of clearing them. Loading an ELF still clears them.
- A jump into peripheral or device space (0x4000_0000–0x5FFF_FFFF, 0xA000_0000 and above) on RP2040 and STM32G071 now raises HardFault. Only 0xE000_0000 and above did before.
- SPI chip selects on STM32F411, STM32F446, STM32G071, STM32L476 and STM32H743 treated a floating or analog-mode CS pin as low, so a component attached with a chip select stayed selected. All STM32 SoCs now resolve a chip select from output drive, then external input, then internal pull, and a floating pin counts as high (deselected), as a board pull-up would make it. STM32F103 already behaved this way.

## [0.1.0] - Unreleased

Initial public release.

### Added

- **RP2040 emulation** (`mimop-rp2040`): dual Cortex-M0+ (ARMv6-M), NVIC,
  SIO with inter-core FIFO and spinlocks, core1 boot-ROM launch handshake,
  UART, SPI, I2C, TIMER, PWM, ADC, RTC, DMA with DREQ pacing, and PIO.
  `SVC` is not executed yet and faults halt the emulator instead of entering
  HardFault.
- **RP2350 emulation** (`mimop-rp2350`), ARM configuration only: dual
  Cortex-M33 with Thumb-2, DSP extension and single-precision FPU, the
  ARMv8-M exception model (faults, NMI, SysTick, BASEPRI/FAULTMASK, WFI/WFE),
  global exclusive monitor, SIO, IO_BANK0, UART0/1, TIMER0/1, 16-channel DMA,
  PIO state machines (RP2040 instruction set with FIFOs, side-set and DMA
  pacing), HSTX raw path, and the GPIO / RCP / DCP (subset) coprocessors.
  Hazard3 RISC-V cores, the RP2350-only PIO features, TrustZone and MPU are
  not implemented yet.
- **ATmega328P emulation** (`mimop-atmega328p`): AVR CPU, GPIO, USART0,
  Timer0/1/2, ADC, SPI, TWI, EEPROM, external and pin-change interrupts,
  analog comparator, and watchdog.
- **Board profiles**: Raspberry Pi Pico, Raspberry Pi Pico 2, Seeeduino XIAO
  RP2040, Seeeduino XIAO RP2350, and Arduino UNO.
- **External components** (`mimop-components`): GPIO connection graph with
  LED and push-button components.
- **`mimop` crate**: library facade re-exporting the SoC, board and component crates, plus the CLI (binary `mimop`): `run` and `check` subcommands, ELF /
  raw binary / UF2 / Intel HEX input, instruction traces, a register / memory
  assertion DSL with TOML fixtures, and, for RP2040 boards, a GDB remote
  protocol server, SEGGER RTT and defmt log decoding, and a Black Magic
  Probe–compatible remote server for `probe-rs`.
- **Web version**: React + Vite UI on top of the `mimop-wasm` bindings,
  deployed to <https://mimop.dev>, with links to the source
  and to the third-party license notices.
- Prebuilt `mimop` binaries on GitHub Releases, each shipping
  `THIRD-PARTY-LICENSES.txt` for the Rust crates linked into it.
- Deterministic virtual-time scheduling throughout, so runs are reproducible.

[Unreleased]: https://github.com/sksat/mimop/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/sksat/mimop/releases/tag/v0.1.0
