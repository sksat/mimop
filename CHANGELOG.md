# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is 0.x, a minor version bump (0.1 → 0.2) may contain
breaking changes to the library crates' APIs and to the CLI.

All crates in the workspace share one version and are released together.

## [Unreleased]

- A project can hold several boards. `[[wires]]` in `mimop.toml` connects their pins, and `mimop run`
  runs them in one virtual time. The RP2040 and RP2350 also receive a UART over a wire. `[[cables]]`
  connects Ethernet connectors through a switch with a latency and jitter of your choice. In the library, `mimop::network::Network` does so, and
  `mimop::project::Project` lists its `boards`.
  RP2040 boards that talk over a UART run faster than real time.
  The browser shows such a project with all its boards, wires and a terminal for each board, and has two samples:
  two Picos on a UART and two Nucleo-H743ZI2 on Ethernet.
- Arduino Nano (`arduino-nano`): the ATmega328P in its 32-pin package, with the analog inputs A6 and A7.
- The SPI, USART and TWI of the ATmega328P use their pins, so a display or a flash chip works with the Arduino
  boards. The supply voltage, AREF, brown-out reset, `OSCCAL`, `PUD`, `DIDR` and the delays of the input
  synchronizers follow the datasheet. In the library, `GpioPort::ddr` is a method, and `set_ddr` changes it.
- nRF52840 Dongle (`nrf52840-dongle`): LEDs, buttons, native USB and the supply from VBUS through REGOUT0.
  Applications linked at 0x1000 start without the bootloader of the board.
- The RP2040 and RP2350 run at the `clk_sys` frequency that the firmware selects, and their ring
  oscillator follows its registers. `--fixed-sys-clock` and `fixed_sys_clock` in `mimop.toml` keep
  the former 125 and 150 MHz. `Board` and the scenarios count time in the same units as before. In the
  library, `Rp2040System::time` and `run_until_time` use these units, `current_tick` counts `clk_sys` cycles.
- The OTP of the RP2350 can be programmed, through the boot ROM API or the SBPI bridge. Page locks,
  access keys, critical flags and debug keys take effect as on the chip.
- The cores of the RP2350 switch between Arm and RISC-V at a reset, as `ARCHSEL`, the OTP flags and
  the image in flash select. `--boot rom-flash` starts RISC-V images, and without a ROM image both
  architectures have `otp_access`, `reboot` and the flash functions.
- The Arm cores of the RP2350 run Non-secure code: SAU, `SG` and `BLXNS` calls, the registers and exceptions
  of both states, and SecureFault. GDB and LLDB show the registers of both states.
- The RP2350 boots over USB with the real boot ROM. `mimop run fw.uf2 --boot rom-usb` copies a UF2 file to
  its drive.
- BOOTSEL mode of the RP2040 and RP2350 works without a boot ROM image, and in the browser: **BOOTSEL mode**
  below the board, or `reset_usb_boot()` in firmware, shows the drive `RPI-RP2` or `RP2350`. A UF2 file dropped
  on the page goes to flash and the board restarts. UF2 files are checked as the boot ROM does, for
  `mimop run` too: the family, the addresses and the block numbers.
- RUN and 3V3_EN of the Raspberry Pi Pico and Pico 2 can be held low, with the buttons `run` and `3v3_en`
  or a click on the pin in the browser. ADC channel 3 measures a third of VSYS, which
  `adc = "VSYS"` sets, and GPIO24 of the Pico 2 shows VBUS.
- Each RP2040 and RP2350 board carries its own type of flash chip: the W25Q16JV, W25Q32, GD25Q16C or P25Q16H
  answers with its identity, SFDP table, status registers, protection and busy times. The XIAO RP2350 has
  2 MB instead of 4 MB. `flash` in a board definition chooses the size up to 16 MB and the JEDEC ID.
- On the nRF52840, SVC, undefined instructions, division by zero and unaligned accesses now raise their
  exceptions. They stopped the emulation before.
- <https://mimop.dev/docs/> shows the README and the documents with search. AI agents can read
  them as Markdown from <https://mimop.dev/llms.txt>, and `docs/agents.md` describes how to run
  firmware from a coding agent.
- RP2040, RP2350 and CH32X035 boards can drive a WS2812 strip or matrix. Scenarios can read each pixel.
- The RGB LED of the XIAO RP2040, XIAO RP2350 and XIAO CH32X035 shows its colour in the browser client,
  and scenarios read it with `s.pixel(0)`.
- Firmware that reads `GPIO_IN` in a loop, such as one that waits for a button, and PIO programs that drive
  WS2812 LEDs run several times faster on the RP2040 and RP2350. So does firmware that polls `UARTFR` on the
  RP2040.
- ST7789 displays accept `x_offset` and `y_offset` for panels smaller than display memory. The browser client
  draws them at their own resolution before the first frame.
- A click on a component in the browser client shows its properties: its state, settings and pins. They
  can be edited there, and the component keeps its place.
- The status of SPI and I2C components names the controllers of the nRF52840 as its manual does, and that of the
  RP2040 and RP2350 no longer mixes up SPI0 and SPI1 when it explains a missing connection.
- The pin panel of the browser client lists the functions of each pin and marks the one that
  firmware selected (`BoardSignals::pin_functions`).
- The browser client draws both wires of a button, a joystick and an LED: one to the pin and one to
  GND, or to the supply for the other active level. Components lie level with their pins, on the side
  of the board where the pins are. After an update of mimop.dev, a page that is still open offers to reload.
- The **Press a button** sample reports each press and release, and the EEPROM sample counts presses of
  the USER button across resets.
- CH32X035 uses the XIAO board definition for its digital pin names. It adds one-pulse, encoder, external clock and complementary PWM modes,
  dead time, synchronized and circular triggers, divided ETR gating, CSS break,
  commutation, timer DMA bursts and memory copies. ADC scans support hardware
  triggers and four analog watchdog windows. Measured touch responses, PGA, OPA
  polling, break and reset, and comparator routing, PVD, Stop, Standby and
  software flash sleep with wake interrupts are available. SPI supports pin
  clocks, master MOSI, single-wire slave transfers and CRC. Other additions
  include I2C slave mode, clock synchronization, ARP address recognition and SMBus
  alert input. PIOC supports indirect addressing, arithmetic, code reads,
  Timer0 output and WAITB timeouts, sleep, latched edges and buffered PWM
  and Manchester codecs.
  Flash supports sector, first 32 KiB and mass erase, option bytes, read and
  write protection and PC3 reset. USB PD gains CC filtering, wake-up
  and per-bit RX flags and BMC frames with DMA. USBFS adds isochronous
  device transfers, EP1–3 double buffering and resume on host traffic.
  USBFS host mode supports DMA, SOF, a low-speed HID keyboard and a
  full-speed CDC device. Attach writable mass storage, a hub or a second
  CH32X035 with `--usb-peer`, a project, Rust or the browser. It also supports isochronous IN and OUT, hub PRE
  and forced SE0, J and K. GDB data watchpoints include XW and atomic accesses.
  USART1–4 support synchronous, half-duplex, smart-card and RTS/CTS modes.
  They use the SIR transceiver pin polarities, time low-power pulses from PSC
  and generate LIN sync breaks.
  Half-duplex receivers sample the shared pad and report noise when the three
  samples disagree. It runs about three times faster while firmware polls
  registers or memory, which lets the browser client keep up with real time.
- Debugging now covers the ATmega328P with avr-gdb, RP2350 Hazard3 and CH32X035
  with GDB, and nRF52840 with GDB, LLDB and probe-rs. RISC-V probe access is experimental.
- nRF52840 boards now define LEDs, flash and header pads in TOML. Other changes include SPIS and TWIS for wired and host transactions, EasyDMA array lists,
  TWIM clock stretching, SPIM3 hardware CSN and DCX, and UART frame timing.
  I2S exposes timestamped samples through the Rust audio port and PSEL-routed board components.
  Checked against the Product Specification: clock startup, RTC0 channels, PPI
  routing, GPIO sensing and flash erase now take the documented time. Added System
  OFF with RAM retention and wake sources, EGU, QDEC, COMP, LPCOMP, AES-128 ECB,
  CCM with scratch RAM and byte transfers and AAR, BLE including coded PHY, Nordic
  1M/2M and IEEE 802.15.4 packet exchange with mid-scan CCA updates, QSPI with
  XIP, PDM, NFC-A tag, CryptoCell host registers, CPU FIFO transfers, RNG SRAM DMA
  and multiword PKA shifts, configurable TEMP, I2S, input bias and timed
  oversampling of the SAADC, and USB isochronous transfers and remote wakeup.
  Added per-device identity, supply monitoring, RAM power control, ACL and MWU,
  CTRL-AP recovery, trace pin selection, SAADC scan averaging, CCA peak input,
  NFC-A prefix selection, QSPI erase polling, partial radio headers, RX byte
  timing, configurable cache profiling and CryptoCell entropy input and AES-128
  DMA. Added RAM power checks for EasyDMA, timed CTRL-AP erase, DWT watchpoints,
  NRZ SWO, timed TX DMA, QSPI pins and XIP waits, NFC frame timing, PDM filtering
  and CryptoCell AES modes, chained AES and SHA, ChaCha20 and PKA arithmetic.
  Saved states now use schema 8.
- ATmega328P boards can now load wiring from a TOML file. Other changes include PWM and compare output pins, external T0 and T1 clocks, all ADC trigger
  sources and avr-gdb data watchpoints. DWEN and RSTDISBL gate external reset.
  BREAK halts the CPU when debugWIRE is enabled and lock bits are unprogrammed.
  Application SPM has no effect. Timer2 runs asynchronously
  with `--timer2-clock`. TWI masters arbitrate
  simultaneous transfers. Clock fuses and CLKPR control timing, including
  reset and sleep recovery. UNO supports revisions A, B and D and the oscillator, TWI and ACME errata. Saved states use schema 8.
- RP2040 and RP2350 can load board wiring from TOML and support GDB data watches on common Thumb transfers.
  RP2040 debugger writes reach the peripheral bus. RP2350 adds Arm probe
  watches, reset catch on both cores, local CTI events, ITM software
  packets and trace FIFO DMA for supplied samples. RP2350 saved states
  use schema 31. Hazard3 gains atomic watches, group halt, SBA
  peripheral reads, execute triggers and a program buffer subset.
  RP2040 adds sleep on exit, pending events, NMI routing, bus HardFaults,
  ROM float and double calls, GPIN clock options and state schema 26.
  RP2350 adds firmware access to CYCCNT, DCP division and square root,
  RCP delays, the Non-secure SIO mirror, external LPCK and glitch injection.
  Both chips model RUN and brownout events, PSM processor holds, memory
  retention, GPIO input bypass, clock resuscitation, bus counters and
  TBMAN.PLATFORM. RP2040 also measures clocks with FC0 and permits USBCTRL
  reset in RomFlash.
  Both chips support USB host transfers, periodic polling, virtual USB devices
  and a second RP board on the same clock. RP2040 models E3 and E4.
  Both chips support SIO interpolators. Byte and halfword writes to IO registers
  repeat across the register, as on the chips. The `+0x4000` alias of the RP2350.
- RP2040 and RP2350: every clock gate and PSM stage takes effect. Access to a block that is stopped or
  in reset is a bus error. On the RP2350, ADC and `HSTX_CTRL` need `clk_adc` and `clk_hstx`: without
  them the access times out after 65,535 cycles.
- RP2040 and RP2350: the chip stops when `clk_sys` loses its source, and RESUS moves `clk_sys` to
  `clk_ref` after the timeout.
- RP2040 and RP2350 TIMER: a time write takes effect with `TIMEHW`, and an alarm behind the counter
  waits until the low word wraps. `PAUSE`, `DBGPAUSE`, `LOCKED` and `SOURCE` work, and the RP2040
  reads `INTR`. Saved states use schema 30 (RP2040) and 36 (RP2350).
- RP2040 and RP2350: UART divisors take effect with the next write of `UARTLCR_H`, the I2C clock
  includes the spike filter and the fixed cycles of the controller, and an ADC FIFO threshold of 0
  requests DMA from the first sample.
- RP2350 TRNG: a result takes the programmed sampling time, raises its interrupt and passes through
  the entropy checks. The numbers are still deterministic.
- RP2040: USB boot with a boot ROM image. BOOTSEL at reset or `reset_usb_boot` starts the UF2 drive
  and PICOBOOT, and `--boot rom-usb` copies a UF2 file to that drive.
- RP2350: an access that `ACCESSCTRL` refuses is a BusFault. It was a MemManage fault.
- RP2040 B0 and B1 reproduce the USB endpoint abort latch and busy-bus reset recovery delay.
- RP2350: TMDS encoders in the SIO and the HSTX, the clock of the HSTX and its coupled mode
  with the PIO. Firmware has to start clk_hstx, as the SDK does.
- RP2040 and RP2350: UART flow control, SPI slave mode, TI and Microwire frames, and the
  SPI receive timeout. Scenarios can act as an SPI master with `s.spi()`.
  I2C: 10-bit addresses, general calls, START bytes, several masters on one bus, and
  clock stretching by targets written in Rust. PIO supports sticky pin writes
  and inline output enable. RP2350 PIO now enforces ACCESSCTRL isolation, synchronises
  GPIO inputs and preserves divider phase and stalled instructions across save and restore.
  SLEEP stops the peripheral clocks that firmware selects, including SPI, I2C and USB.
  SSI and QMI writes can leave stale XIP data until firmware invalidates it.
  RP2040 gains 60-bit SSI FIFO addresses, cache SRAM and flush waits.
  RP2350 gains cache pinning, Non-secure access checks and write-back to
  optional APS6404 PSRAM on CS1. Exact mode times SSI and QMI transfers.
  USB devices support isochronous transfers, remote wakeup and injected bus errors.
  Scenarios can exchange HID reports, read and write sectors and issue raw USB requests.
  Saved states have a new format.
- STM32 board definitions now describe the Blue Pill and Nucleo headers, including the Nucleo-144 D11 bridge. Other changes include SPI slave mode, half-duplex, receive-only and transmit-only modes, and the
  hardware CRC. The H743 and H753 also send their underrun patterns.
  F4, G0, L4 and H7 boards report and drive GPIOs above 63 on modelled ports.
  I2C adds slave mode, 10-bit addresses, arbitration, general calls, SMBus and PEC.
  Scenarios can drive a slave with `s.i2c()`. G0, L4 and H7 support wake-up on an
  I2C address match. USART adds RTS/CTS, half-duplex, synchronous clocks, LIN
  breaks, IrDA pulses and smartcard timing on F1 and F4, external clock input
  on supported v2 instances, and USART3 and USART4 on G071.
  F1 and F4 sample asynchronous data and LIN breaks on the remapped or alternate RX pin.
  G071 and H7 shift RX and TX on external CK with NSS in USART slave mode. Each STM32 board
  exposes TX, CK and DE where available in GPIO snapshots, including smartcard NACK.
  G0, L4 and H7 sample RX on asynchronous and synchronous transfers and respect
  the LPUART driver enable delays. LPUART samples retain the BRR fraction through the final stop vote.
  Auto baud checks intermediate 0x55 edges and reports failed measurements through ABRF, ABRE, FE and RXNE.
  Smartcard mode times fractional stops, parity NACK and guard time. On v2 it also tracks
  block length, character and block timeouts, inverse convention and automatic retries.
  Half-duplex receivers sample both local and external drives on the shared TX line.
  L476 UART4 and UART5 support DMA2, interrupts, Stop wakeup and alternate-function pins.
  F446 adds USART3 and UART4/5 with DMA1, interrupts and alternate-function pins.
  F103 adds bxCAN with 14 filter banks and retains the USB packet memory conflict check.
  F446 adds CAN1 and CAN2 with 28 shared filter banks.
  L476 adds CAN1 with 14 filter banks. `mimop can` joins these boards to
  one cable and records a VCD trace. Scenarios act as the other node with `s.can`.
  H743 and H753 add FDCAN1 and FDCAN2 with CAN FD, the shared message RAM, clock calibration
  and time-triggered CAN.
  Timers add down and centre-aligned counting, encoder and slave modes, input
  filters, complementary PWM, break inputs, commutation and DMA bursts.
  Hall sensor interfaces capture TI1F_ED through TRC, and OCxFE starts one-pulse outputs at the trigger.
  TISEL, TIMx_OR, ETRSEL and OCREF_CLR take comparators, oscillators, MCO, the RTC, ADC watchdogs,
  SAI and SPDIFRX frames and the pads of other timers. TIM1 and TIM15 of G071 can run from PLLQ.
  The system break follows HSE failures on all STM32 MCUs, and the PVD and SRAM parity errors where
  the chip has them. `inject_hse_failure`, `set_vdd_mv` and `inject_sram_parity_error` of the library
  cause them. BKE now gates the system break.
  G071, L476, H743 and H753 support LPTIM and wake-up from Stop. Input 1 can clock the whole LPTIM,
  filters included, and SAI frames can trigger and clock it on H743 and H753.
  G071 adds three ADC watchdogs with delayed outputs to TIM1 ETR, VREFBUF,
  triggered DAC channels and comparators with EXTI and timer break outputs.
  G071 adds bidirectional break, timer input selection, UIFREMAP, TIM1 grouped PWM with TRGO2
  and system breaks on core lockup and flash double errors.
  F411 and F446 support triggered and automatic injected ADC conversions and
  configurable internal voltages. F446 adds ADC2, ADC3, dual and triple
  conversion, and two DAC outputs with software, EXTI and timer triggers and DMA.
  F411 and F446 capture internal triggers, route cyclic timer links and accept USB FS SOF
  on TIM2. TIM11 distinguishes GPIO aliases from F446 SPDIFRX. F446 adds PB8 TIM2_ETR,
  TIM6–8 and TIM12–14 with interrupts, DMA where available, pins and debug freeze.
  L476 supports injected ADC queues, differential inputs, offsets, oversampling,
  discontinuous sequences, auto-delay, dual simultaneous conversion, three
  watchdogs, DAC, comparators, op-amps with calibration and DFSDM filters.
  L476 adds TIM1/8 grouped PWM, TRGO2, break input selection, LPTIM remapping,
  TIM2 USB FS SOF and system breaks on core lockup and flash double errors.
  H743 and H753 support automatic injection, two queued ADC contexts, dual
  simultaneous conversion, internal voltages, VREFBUF, DAC waves and DMA,
  comparators, op-amps with calibration and DFSDM with direct ADC input.
  H743 and H753 add timer triggers for ADC and DAC and HRTIM counting, compare,
  capture, complementary outputs, interrupts, burst DMA, burst mode with software,
  HRTIM and external triggers, filtered fault pins,
  external event capture, blanking, windowing, edge-driven set/reset and the
  initial chopper pulse at zero carrier duty. TIM and HRTIM accept system breaks from
  core lockup and RAM and flash double errors. TIM2 and TIM5 accept OTG2 FS SOF.
  F103 supports discontinuous sequences, dual ADC conversion and configurable internal inputs.
  F103 adds option halfword programming, write protection and readout regression.
  F411 and F446 support stream FIFO packing, burst transfers and suspension.
  G071 supports synchronized DMA requests and request generation from EXTI, LPTIM and TIM14.
  F446 adds independent ADC2 and ADC3 conversions with DMA2 requests.
  F411 and F446 add OPTCR programming, RDP, PCROP and erase timing by parallelism.
  G071 adds option loading, page protection, fast rows and ECC interrupts.
  L476 adds option loading, page protection, bank swap, fast rows and ECC interrupts.
  H743 and H753 support RAM data and check-bit fault injection with single-bit
  correction and double-bit detection. Optional M7 caches expose stale memory
  when firmware skips cache maintenance.
  H743 and H753 map attached SRAM, NOR, NAND and SDRAM through FMC.
  F446 exposes FMC bank, timing and SDRAM configuration registers on LQFP64.
  L476 exposes NOR/SRAM and NAND configuration registers on LQFP64.
  G071 honors the IWDG Stop and Standby option bits.
  F103, F411, F446, G071 and L476 drive observed SPI master pins and sample external slave clocks and NSS.
  Wired Motorola transfers on those parts preserve the bit position on restore.
  Slave selection without a clock leaves the transmit buffer intact.
  SPI probes and GPIO inputs can join a transfer mid-word. Board GPIO snapshots expose peripheral output enables.
  F103 models narrow APB writes to GPIO and AFIO.
  F411 and F446 distinguish APB writes from byte and halfword writes to GPIO.
  F411, F446, G071 and L476 delay TI slave MISO release according to BR.
  F411 and F446 add I2S master and slave transfers, PLLI2S, I2S_CKIN, DMA and interrupts.
  F411 routes duplex audio through I2S2ext and I2S3ext. F446 links two I2S components through CK and WS.
  F446 and L476 accept SAI block and pin declarations and preserve queued samples across reset.
  F446 recovers SPDIFRX signals from GPIO with parity checks, channel status, DMA and interrupts.
  F446 and H7 SPDIFRX stop on misplaced preambles and invalid pulse intervals.
  Both F446 SAI instances support timed slots, DMA2 and interrupts. SAI1 can use I2S_CKIN.
  F411, F446 and G071 accept I2S audio components through alternate-function pins.
  G071 and L476 use a single receive buffer for receive-only SPI with CRC.
  G071 preserves the transfer width for SPI data packing and CRC input.
  G071 adds SPI1 I2S slave transfers and master clocks from SYSCLK, PLLP, HSI16 or I2S_CKIN.
  G071 and L476 report a split SPI CRC16 mismatch after the second byte and release NSS after the last word in pulse mode.
  L476 adds both SAI instances, with PLL P clocks, external clock inputs and DMA channel selection.
  L476 prevents switching away from a disconnected SAI external clock.
  L476 applies the peripheral access rules to CPU, DMA and debugger transfers.
  Saved states have a new format.
- STM32H743 and H753: the software lock of the DWT (`DWT_LAR`, `DWT_LSR`).
  DMAMUX1 and DMAMUX2 gate requests, chain channel events and report overruns.
  DMA streams buffer and pack transfers, arbitrate requests and flush on suspension.
  MDMA accepts DMA completion, QUADSPI and DMA2D requests, follows hardware-triggered
  lists and writes acknowledgement masks. BDMA supports double buffering in D3.
  DMA2D fills, copies, converts and blends pixels with watermark interrupts.
  DMA and MDMA read mapped QUADSPI NOR through the configured SDR protocol.
  MB1364 boards can exchange SPI and I2S through their configured pads on a shared tick grid.
  SPI probes preserve attached frame devices and the phase of an active transfer.
  SPI and I2S fit five 24-bit samples in a 16-byte FIFO. SPI DMA accepts short final packets.
  SPI masters can extend transfers through TSER and signal each reload with TSERF.
  SPI slaves follow external SCK with the kernel clock stopped. Half-duplex pairs share one data wire.
  Changing half-duplex direction while SPI stays enabled raises a diagnostic.
  Automatic SPI suspension preserves CSTART and resumes on SUSPC. Software suspension requires an SPE cycle.
  TI transfers restart with a sync pulse after starvation. Clearing UDR at idle sends one more underrun pattern.
  SPI diagnoses CPU, DMA and BDMA accesses narrower than the configured frame.
  Active NSS inputs trigger a mode fault in multimaster SPI. An overrun blocks
  further reception until firmware clears OVR. SPI slaves can shift Motorola
  frames on external clock edges with hardware or software slave selection.
  Wired SPI masters drive SCK and MOSI, sample MISO on clock edges and pulse NSS according to SSOM and MIDI.
  NSS pulses retain their timing while SPI waits for a FIFO refill.
  SPI, I2S and SAI preserve divider progress when switching away from PC9.
  TI transfers use fixed bit order and a synchronization pulse before each word.
  TI slaves time MISO release from the last falling edge. SPI1–3 accept PC9 as the SPI or I2S kernel clock.
  SPI1–3 support I2S clock and data pins, full duplex, FIFO transfers and
  timestamped samples through the Rust audio port. I2S honors bit order and resynchronizes variable-length slave slots on WS.
  SPDIFRX recovers biphase data from GPIO with channel status, DMAMUX and IRQ 97.
  SAI1–4 generate timed audio frames with synchronized blocks and DMA requests.
  MB1364 SAI audio components follow the pin mux and retain the clock phase when SD moves.
  SAI1 and SAI4 sample up to three PDM microphone pairs through GPIO or the Rust input API.
  F446, L476 and H7 SAI support GPIO clocks, companding, mute and slot release.
  SAI flags misplaced slave frame sync and drives AC’97 sync with an external bit clock.
  F446 and H7 SPDIFRX accept live metadata masks and DMA enables, signal block start
  at the B preamble and preserve stereo alignment after packed-data overrun.
  DMA, BDMA and MDMA share the CPU's peripheral access rules.
  Flash adds bank swap, boot addresses, protected regions and burst CRC.
- The address of the browser client follows the project: components, wiring, layout, scenario, seed, analog
  inputs and small firmware. A reload or a bookmark opens it again, and the address works as a link.
- Files that the browser client saves are saved under a name and, where the browser allows it, in a folder of your choice.

## [0.1.0] - 2026-12-31

The first release. mimop runs microcontroller firmware on the command line and in a
browser, and emulates the peripherals of the chip and the LEDs and buttons on the board.

### Boards and MCUs

- 15 boards: Arduino UNO; Raspberry Pi Pico and Pico 2; Seeed Studio XIAO RP2040, RP2350,
  CH32X035 and nRF52840; nRF52840 DK; Blue Pill; and ST Nucleo-G071RB, F411RE, F446RE,
  L476RG, H743ZI2 and H753ZI.
- CPUs: AVR, Cortex-M0+, M3, M4F, M7 and M33, and RISC-V (Hazard3 on RP2350 and
  QingKe V4C on CH32X035). Both cores of RP2040 and RP2350 run.
- GPIO, UART, SPI, I2C, timers with PWM, ADC and interrupts on every MCU. DMA, PIO, RTC,
  watchdogs, flash programming, deep sleep, USB device and Ethernet where the MCU has them.
  Some of these are partial:
  [MCU support](https://github.com/sksat/mimop/blob/main/docs/mcu.md) lists what is missing.
- Firmware that uses a feature mimop does not emulate stops with a message that names it.
- Chip revisions and errata of RP2040 and RP2350, with `--revision`, `--package` and `--errata` in the CLI and project manifests. RP2040 models USB abort and reset recovery. RP2350 adds pad masks, guarded OTP reads, lock keys, Hazard3 interrupt and breakpoint behaviour and reset checks. Both list errata requiring a matching mask ROM.
- Tested with Embassy, FreeRTOS, Zephyr, Tock, Hubris, F Prime and C2A.

### Running firmware

- `mimop run` runs ELF, UF2, Intel HEX and raw binary files for a given virtual time.
- `mimop check` checks registers, memory, UART output and other values against
  assertions, for CI. `mimop test-runner` runs embedded tests from `cargo test`.
- UART output, semihosting, RTT and defmt logs.
- `--uart` connects a UART to a serial terminal or another program, and `--usb` the USB
  serial port of the firmware.
- Ethernet on Nucleo-H743ZI2 and H753ZI, with frames read from and written to pcap files.
- Displays, buttons, joysticks, SPI flash and I2C EEPROM connected with `--component`.
- Projects (`mimop.toml`) that keep the board, firmware, components and scenario together.

### Debugging

- GDB with `--gdb`, and probe-rs with `--probe-port`, including flash programming.
- Waveforms of pins and UART lines (VCD), code coverage and profiles.
- Saved states: save the whole board and continue from there later.
- Recorded inputs: the same firmware with the same inputs gives the same result every time.

### Scenarios

- Tests in TypeScript or Rust that wait for UART output or pin changes, give the next input
  and check the result in virtual time.
- Fault injection: UART errors, flipped bits in RAM, DMA bus errors and watchdog resets,
  depending on the board.

### Browser client

- <https://mimop.dev> runs firmware in the page, with samples and sample projects.
- Operate the board by its buttons, pins and connectors, wire components to it, and use the
  terminal, the scenario editor, the memory view and the registers.
- Share the board, firmware, scenario and paused state as a link.
- `mimop serve` opens the same client with a native emulator, and `mimop run --web` shows
  a run in the browser.

### Libraries

- `mimop` runs firmware from Rust programs and tests. Each board has its own crate, and
  boards and components can be added outside this repository.
- `@sksat/mimop-component-view` draws the boards and components in React.

[0.1.0]: https://github.com/sksat/mimop/releases/tag/v0.1.0
