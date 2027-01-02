# STM32

The STM32 chips use different versions of the same peripherals. This page compares them and
describes what they have in common. The page of each chip lists the state of all its functions.

HAL, embassy-stm32, FreeRTOS and Zephyr firmware is part of the test suite. See the
[applications that run](../../README.md#running-real-world-applications).

Exceeding a clock or voltage limit prints a warning and continues. Pass `--op-limits strict` to
halt on it.

Access the peripheral registers with the width that the reference manual names. A byte or halfword
store can change other bytes of the same register, in firmware as in a debugger.

GPIO numbers count 16 per port: PA0 is 0, PB0 is 16.

## Documents

| Chip | Reference manual | Board |
|---|---|---|
| [STM32G071](stm32g071.md) | [RM0444][rm0444] | [Nucleo-G071RB](../boards/nucleo-g071rb.md) |
| [STM32F103](stm32f103.md) | [RM0008][rm0008] | [Blue Pill](../boards/blue-pill.md) |
| [STM32F411](stm32f411.md) | [RM0383][rm0383] | [Nucleo-F411RE](../boards/nucleo-f411re.md) |
| [STM32F446](stm32f446.md) | [RM0390][rm0390] | [Nucleo-F446RE](../boards/nucleo-f446re.md) |
| [STM32L476](stm32l476.md) | [RM0351][rm0351] | [Nucleo-L476RG](../boards/nucleo-l476rg.md) |
| [STM32H743, STM32H753](stm32h743.md) | [RM0433][rm0433] | [Nucleo-H743ZI2, Nucleo-H753ZI](../boards/nucleo-144.md) |

## Timers and watchdogs

<!-- support:begin stm32-timers -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Up-counting, compare, PWM | ✅ | ✅ | ✅ | ✅ | ✅ |
| Input capture | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA on update and compare | ✅ | ✅ | ✅ | ✅ | ✅ |
| Down- and centre-aligned counting, repetition and one-pulse | ✅ | ✅ | ✅ | ✅ | ✅ |
| Slave modes, input filters, encoder and ITR0–3 | ✅ | ✅ | ✅ / 🟡 | ✅ | ✅ |
| Complementary outputs, dead time, break and commutation | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA bursts, DMA on trigger and commutation | ✅ | ✅ | ✅ | ✅ | ✅ |
| LPTIM | ✅ | · | · | ✅ | ✅ |
| HRTIM | · | · | · | · | 🟡 |
| IWDG and WWDG, WWDG early warning, debug freeze | ✅ | ✅ | ✅ | ✅ | ✅ |
| IWDG refresh window | ✅ | · | · | ✅ | ✅ |
| IWDG in Stop and Standby | ✅ | ✅ | ✅ | ✅ | ✅ |
<!-- support:end -->

TIM counts up, down or on both slopes. A qualified TI or ETR edge can reset,
gate, start or clock a counter. Encoder mode reads the levels on both pins.
TI1S combines three pad levels by XOR. A TRC capture from an internal timer
samples CNT before a slave reset. With TI1F_ED it measures the time between two changes
of a Hall sensor. Input prescaling applies to these captures. OCxCE can hold the reference
low from a qualified ETR edge or the OCREF_CLR input until update. In one-pulse mode,
OCxFE starts the pulse at the trigger. UIFREMAP copies UIF to CNT bit 31
on G071, L476 and H7.

Timer links propagate in instance order within a tick. In a cycle, each route
delivers each edge polarity at most once per cascade. This ordering is a model
choice. Enable TRGO follows CEN and the gate in gated mode. MSM and ordinary
links share the same tick. The model omits sub-clock synchronization delays.

Advanced timers drive complementary outputs with dead time, off-state and
idle levels, break, automatic re-enable, locking and preloaded commutation.
TIM1 on G071 and TIM1/8 on L476 and H7 also have internal channels 5 and 6,
GC5C grouping and a second ADC trigger output. The model decodes the split
SMS and OCxM fields where available, including combined and asymmetric PWM
and retriggerable one-pulse modes. TIM DMA bursts transfer consecutive
register slots through DMAR in one service pass.

G071 and L476 have LPTIM1–2, H743 and H753 have LPTIM1–5. They support
one-shot and continuous operation, PWM and set-once outputs, external
counting, encoder and timeout modes. LSE and LSI keep a timer running in
Stop. With CKSEL set, Input 1 clocks the whole timer, so it counts pulses without an
oscillator and loses the first five edges after ENABLE. CKFLT and TRGFLT then still
need the internal clock. Comparators, RTC signals, SAI frames and other LPTIMs can be inputs
or triggers where the manual connects them.
ARR and CMP writes are acknowledged on the next kernel clock.

### Timer gaps by instance

TISEL, `TIMx_OR`, ETRSEL and the LPTIM options connect on-chip signals to the timer inputs.
The selected signal replaces the pad. A level that is present when firmware selects it
makes no edge. Internal clocks start with phase 0 at the selection. A clock faster than
the CPU is sampled at CPU ticks, so a prescaled HSE or MCO is needed to measure it.
Selecting a reserved source halts. A DCR burst that passes through DMAR also halts.

Break pin selection and polarity use AF1/2 or OR2/3 where implemented.
BRK2 has a separate flag and shares the break interrupt. Comparators and DFSDM watchdogs
pass through the same filter as the pads. The system break comes from these sources:

| System break | G071 | F103, F411, F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|
| HSE failure seen by the CSS | TIM1/15/16/17 | TIM1, F446 also TIM8 | TIM1/8/15/16/17 | TIM1/8/15/16/17 |
| Core lockup, PVD, flash double error | SYSCFG_CFGR2 | · | SYSCFG_CFGR2 | SYSCFG_CFGR |
| RAM error | SRAM parity | · | SRAM2 parity | ECC double error |

A source holds MOE clear while it is active and BKE is set. TIM1/8 report SBIF even
without BKE. The smaller timers and the F1 and F4 report BIF. For G071 TIM15 the model
follows the status register in [RM0444 §25.4.13][rm0444] despite the SBIF label in figure 261.
On H7 the system break also drives HRTIM SYSFLT. G071 supports active-low bidirectional
break on open-drain pads and software disarming.

These faults need a call from Rust, on `system`:

| Call | Effect |
|---|---|
| `inject_hse_failure()` | Stops HSE if CSSON and HSERDY are set. A SYSCLK from HSE moves to HSI (on L476 to the clock in STOPWUCK), and the NMI repeats until firmware clears the CSS flag. |
| `set_vdd_mv(mv)` | Sets the supply that the PVD of G071, L476, H743 and H753 compares, 3300 mV at the start. It sets PVDO and EXTI line 16. The ADC reference stays as it is. |
| `inject_sram_parity_error()` | Reports a parity error on G071 and L476 if the option bytes enable the check. It raises the NMI, on G071 also a HardFault. |

TIM channels, ETR, break pads and LPTIM routes were checked
against STM32_open_pin_data revision `45c04599` for the R packages and
H743ZI/H753ZI.

| Manual | Limits that remain |
|---|---|
| G071 [RM0444][rm0444] | COMP3 does not exist on this chip. Its selections stay inactive. |
| F446 [RM0390][rm0390] | TIM2 ITR1 can select TIM8 or USB OTG FS SOF. USB OTG HS is not emulated, so its SOF gives no trigger ([§17.4.19][rm0390]). |
| H743/H753 [[RM0433 table 341][rm0433]][rm0433] | TIM2 TS 8 and TIM3 TS 8 (Ethernet PPS) need PTP. TIM2 TS 9 and TIM5 TS 11 (OTG1 SOF) need a host on that port. Neither gives a trigger. OTG2 SOF and the FDCAN start of cycle do. |

The infrared interface (IRTIM) of G071 and L476, which combines TIM16 and TIM17, is not emulated.

The IWDG uses a nominal clock of 40 kHz on the F103 and 32 kHz elsewhere. It runs through
Stop and Standby unless the option bytes freeze it. The host sets them on the G071 and L476, the
firmware in `FLASH_OPTSR_PRG` on the H743 and H753.

After a reset, firmware can read the accumulated flags in `RCC_CSR` (`RCC_RSR` on the
H743 and H753) and clear them with `RMVF`. With `--verbose`, the CLI prints which
watchdog fired last and when. The `watchdog-reset` fault injects an IWDG reset.

On the H743 and H753, set `RCC_GCR.WW1RSC` before enabling WWDG1. Otherwise the emulator
reports a broken operating condition.

## Serial interfaces

<!-- support:begin stm32-serial -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| **UART**: asynchronous mode, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART flow control (RTS and CTS) | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART synchronous mode, half-duplex | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART LIN, IrDA, smartcard | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART RS-485 driver enable, auto baud rate | ✅ | · | · | ✅ | ✅ |
| **SPI**: master, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| SPI slave | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| SPI half-duplex, receive-only | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| SPI hardware CRC | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| I2S | 🟡 | · | 🟡 | · | 🟡 |
| **I2C**: 7-bit master, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C slave, 10-bit addresses, general call, arbitration | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C SMBus, PEC | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C address wake-up from Stop | ✅ | · | · | ✅ | ✅ |
| **USB device**: full speed, CPU transfers | · | ✅ | ✅ | ✅ | ✅ |
| USB isochronous transfers, remote wakeup | · | ❌ | ❌ | ❌ | ❌ |
| USB DMA, high speed | · | · | · / ❌ | · | ❌ |
| USB host | · | · | ❌ | ❌ | ❌ |
| CAN | · | ✅ | · / ✅ | ✅ | ✅ |
| Ethernet | · | · | · | · | ✅ |
| Ethernet PTP time stamps, IP filters, ARP offload, low-power idle and wake-up | · | · | · | · | ❌ |
<!-- support:end -->

[STM32 I2C targets](../connecting.md#i2c-targets) support clock stretching,
interrupts and DMA. G071 I2C2 lacks SMBus and address wake-up (· for both).
For wake-up, enable address interrupts and WUPEN with the digital filter
disabled. Select HSI16 on G071 and L476, or HSI or CSI on H7.
The model compares transmitted bits in wire order and reports arbitration
at transfer boundaries. It models SCL holds and bus idle time for SMBus
timeouts. It does not simulate analog filtering, glitches or individual
SCL edges.

**SPI, I2S, SAI and SPDIFRX.** The pins carry every clock, select and data edge, so GPIO
inputs, [other controllers](../connecting.md#rp-and-stm32-serial-wiring) and
[audio components](../connecting.md#audio) can take part in a transfer. A slave drops an
unfinished word when it is deselected. The
CRC of the G071 and L476 needs frames of 8 or 16 bits.

| Function | Chips | Not emulated yet |
|---|---|---|
| SPI slave, half-duplex | All | Some changes of direction or NSS within a word. Extra clocks caused by the delay of SCK on the pad |
| SPI hardware CRC | All | Clocks that reach a slave while it is not selected should advance its CRC |
| I2S | F411 (SPI1–5), F446 and H7 (SPI1–3), G071 (SPI1) | Asynchronous start, disturbed WS, clock gates during a transfer |
| SAI | F446 and L476 (SAI1–2), H7 (SAI1–4, PDM on 1 and 4) | AC'97 codec handshake, exact release time of SD |
| SPDIFRX | F446, H7 | Behaviour with a noisy input |

The manuals leave some points open:

| Point | mimop |
|---|---|
| H7: first frame sent by a slave with an empty FIFO and UDRDET = 0 | The pin carries the underrun pattern, host transfers return no word |
| H7: NSS pulse (SSOM, MIDI) when TXDR is empty | Same pulse, then the clock waits for data |
| Release of MISO by a TI slave | Middle of the range in the manual |
| CRC registers of the H7 during a transfer | Value after the last complete word |
| First two PDM frames | Undefined samples. Discard them, as the manual says |

The F103, F411 and F446 use the SR/DR register interface. They support
8 or 9 slots including parity, fractional stop bits, mute with idle or address
wake-up, LIN breaks, synchronous master mode and single-wire half-duplex.
The F4 also supports 8× oversampling and single-sample reception. USART6
flow-control pins are unavailable on the modeled F4 packages.
G071 USART3 and USART4 use the basic feature set and share IRQ 29 with LPUART1.

Ordinary asynchronous transfers use frame deadlines. Wire observation adds
edges within a frame. See [UART flow control](../connecting.md#uart-flow-control).

External GPIO changes on the selected STM32 RX pin feed the start-bit detector,
data and stop-bit samples and LIN break timer. In synchronous master mode the
selected CK edges sample RX. G071 and H7 also route slave CK and NSS. IrDA input uses
active-low pulses. The receiver accepts pulses that last two PSC cycles and
rejects shorter ones. The manuals allow either result between one and two cycles.

TX, CK and DE are visible in board GPIO snapshots on routed pins. This
includes smartcard NACK on TX. G071 and H7 use the selected NSS input
and all CPOL and CPHA combinations in synchronous slave mode.

L476 UART4 and UART5 use APB1 and DMA2. UART5 transmits on PC12 and receives on PD2.
F446 USART3, UART4 and UART5 use APB1 and DMA1.
UART4 and UART5 lack synchronous and smartcard modes on these chips.

| Mode | Support |
|---|---|
| RS-485 driver enable, receiver timeout, auto baud rate | On equipped v2 instances. RX edge measurements support all four patterns. Mode 3 checks intermediate edges against the adjacent vote windows at BR0. [RM0444 §33.5.9][rm0444], [RM0351 §40.5.6][rm0351] and [RM0433 §48.5.9][rm0433] leave the exact synchronization margin unspecified |
| Half-duplex | Local and external low levels share the same pad sampler, including LPUART. Decoded frames are injected past the pad and model equal-period overlap only |
| Synchronous mode | Master CK samples RX. G071 and H7 slave RX and TX follow CK and NSS pads. LBCL applies only to the master |
| Smartcard | CK follows GTPR.PSC. The TX pad carries data and parity NACK in both directions. A half stop skips the stop vote. A 1.5-bit stop is checked one bit after the parity slot. TC waits for guard time on success |
| Smartcard on v2 | SCARCNT controls retries. TCBGT precedes TC where available. Receiver timeout covers block and character waits. EOBF counts BLEN + 4 characters. MSBFIRST and DATAINV select inverse convention and keep parity in the final slot |
| IrDA | TX pulse timing on the observed wire. RX accepts SIR pulses or decoded frames |
| Sampling | `push_timed_rx` samples a sender with a different bit period. GPIO events can cause noise and framing errors. No analog noise or clock jitter |

Some instances lack modes, as on the chip: LPUART has no receiver timeout, auto baud
rate, LIN, synchronous mode, IrDA or smartcard mode, and UART4, UART5, UART7 and UART8 of
the H743 and H753 have no clock output or smartcard mode. Reserved word lengths, an
invalid `PRESC`, and `BRR` bit 3 with `OVER8` set halt the emulator.

LPUART schedules samples from the falling edge using the full BRR/256 divisor.
The VCD GPIO tracks and logic view use the board snapshots. Choose a sampling
interval shorter than the shortest pulse to see it. A terminal and the UART
track of a VCD show only the bytes. Rust tests can also use the USART directly.

| Method | Purpose |
|---|---|
| `push_timed_rx` | Send a byte with a given bit time, for auto baud rate |
| `push_break` | Hold the line low, for LIN |
| `push_rx_on_pin` | Send a byte to the selected RX pin, or to the TX pin in half-duplex mode |
| `observe_wire`, `take_wire_events` | Record drive, release, collisions, driver enable, clock and breaks |

USB needs a 48 MHz clock from the firmware and uses the embedded full-speed PHY. OTG_FS
is on PA11 and PA12 with AF10. On the F103, enabling CAN1 and USB together halts because
they share the packet memory.

## ADC and DAC

<!-- support:begin stm32-analog -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Regular sequences, timer and EXTI triggers, DMA | ✅ | ✅ | ✅ | ✅ | ✅ |
| Injected conversions | · | ✅ | ✅ | ✅ | ✅ |
| Analog watchdog | ✅ | ✅ | ✅ | ✅ | ✅ |
| Discontinuous mode | ✅ | ✅ | ✅ | ✅ | ✅ |
| Oversampling | ✅ | · | · | ✅ | ✅ |
| Differential inputs | · | · | · | ✅ | ✅ |
| Dual mode | · | ✅ | · / ✅ | ✅ | ✅ |
| DAC | ✅ | · | · / ✅ | ✅ | ✅ |
<!-- support:end -->

Conversions take as long as in the [reference manuals](#documents) and have no noise or error.
Set input voltages on the analog pins with input files, scenarios or the web UI.

| Chip | Behaviour |
|---|---|
| F103, F411 and F446 | Changing a sequence register while its group converts halts, where the chip restarts the conversion |
| F446 | The common DMA buffer holds three results. A fourth halts |
| L476 | `VREF+` is bonded to `VDDA` in this package, where the datasheet requires VREFBUF to stay off. Enabling it halts |
| H743 and H753 | Without DMA, the end-of-sequence flag appears only when the last result reaches the data register, as on the chip. Read the register after each conversion |
| H743 and H753 | If a differential input leaves its negative channel out of `PCSEL`, `mimop` warns and takes that side as 0 V. ST's HAL does this on ADC3, and Zephyr on every ADC. The [board notes](../../board/nucleo-h743zi2/README.md#analog-inputs) list the channel numbers |

**DAC.** Each channel supports software, timer and EXTI triggers, DMA, noise and triangle
waves. The G071, L476, H743 and H753 add the output buffer with its trimming registers and
sample-and-hold. The voltage follows the data register without settling time, loading or
buffer errors. A connected DAC takes priority over an external input on the same pad. The
manuals leave a trigger during a pending conversion open: `mimop` halts.

**Operational amplifiers on the L476, H743 and H753.** The output drives its pad and the
internal ADC inputs. Calibration works as in the reference manual: `CALOUT` changes at trim code
16, which is also the factory code. ST publishes neither the factory code nor the offset per
step, so the trim codes do not move the output. Without internal feedback the output is 3.3 V or
0 V, whichever the two input pins select. Set the voltage of the negative input to that of the
positive input for an external network that closes the loop: the output then rests at 1.65 V.

## Flash

<!-- support:begin stm32-flash -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Programming and erasing | ✅ | ✅ | ✅ | ✅ | ✅ |
| Fast row programming | 🟡 | · | · | 🟡 | · |
| Write protection | ✅ | ✅ | ✅ | ✅ | ✅ |
| Option programming and reload | ✅ | ✅ | ✅ | ✅ | ✅ |
| Read protection and debug access | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| Watchdog, reset and boot options | 🟡 | ✅ | ✅ | 🟡 | 🟡 |
| PCROP | ✅ | · | ✅ | ✅ | 🟡 |
| Secure-only regions | · | · | · | · | 🟡 |
| ECC error reporting | ✅ | · | · | ✅ | ✅ |
| Bank swap | · | · | · | ✅ | ✅ |
| Flash CRC | · | · | · | · | 🟡 |
<!-- support:end -->

| | Programs | Erases |
|---|---|---|
| F103C8 | halfwords | 1 KiB pages |
| F411RE, F446RE | bytes, halfwords or words | sectors |
| G071RB, L476RG | aligned double words or 256-byte rows | 2 KiB pages |
| H743, H753 | 256-bit flash words | sectors in both banks |

Instructions and CPU data reads wait for a busy bank. Code in SRAM or another
bank can keep running. A second programming store can set a sequence error.
The H7 has a queue and stalls when it fills. DMA streams and MDMA program H7 flash
through the same queue. A stream waits on a busy source bank. MDMA halts on a
busy bank or an ECC fault. The H7 model treats a second, different write to a
programmed word as a double ECC error. Silicon may produce a different result.

**Option bytes.** On F103, unlock KEYR and OPTKEYR, erase with OPTER and
program halfwords at `0x1fff_f800` with OPTPG. The controller supplies the
complement. Reset loads OBR and WRPR. Each WRP bit covers four pages.
On F4, unlock OPTCR and set OPTSTRT. Reset applies the programmed sector
mask. SPRMOD changes the mask to active-high execute-only protection.
G071 and L476 take the two OPTKEYR keys after the main unlock. Set OPTSTRT,
wait for completion, then set OBL_LAUNCH to reset and load the options.
A pin reset alone leaves the active options unchanged on these two devices.

Write protection blocks programming and erasure and sets WRPRTERR or WRPERR.
A data read of execute-only code sets RDERR or H7 RDPERR. RDP blocks debugger
access to main flash. Returning to level 0 erases user flash, subject to
PCROP and H7 secure-area retention. Level 2, where available, disables debug
access and cannot be reversed by firmware or reset. Saved states include
the programmed options and operations in progress. This models firmware
behavior only. Host image loading and state files remain accessible.

The models apply hardware watchdog start and low-power entry reset options.
L476 also clears SRAM2 on reset when SRAM2_RST is clear.
BOOT pins default low. G071 can select the SRAM vector table and halts on
system ROM boot. L476RG has two fixed banks. DUALBANK applies only to smaller
parts ([RM0351 §3.7.8][rm0351]). BFB2 selects the second image directly and FB_MODE
exchanges both aliases. H7 loads BOOT_ADD0 and applies SWAP_BANK_OPT on
reset, including the bank-specific register windows ([RM0433 Table 20][rm0433]).
The models omit the ROM bootloader, its fallback checks, analog brownout
thresholds, debug attachment history and RDP restrictions on code booted
outside flash. H7 models nonsecure access restrictions and warns on SECURITY.
Use `bus.provision_secure_area(bank, scar)` at tick zero to supply a secure-only
range in physical bank 0 or 1. Nonsecure code can remove it with an authorized
bank erase. Protection removal takes effect when the bank erase starts.
The ST secure library and secure execution transitions are unavailable.

**Rows and ECC.** Run the writer at 8 MHz or faster. Erase the page or bank on
G071, or the bank on L476, then issue 64 consecutive word stores with FSTPG.
The model commits the row at completion. On error it keeps complete double
words already accepted. It omits concurrent reads at launch and analog voltage
ramping. `system.inject_flash_ecc(address, double)` on G071 and L476 reports
an error at a main flash byte address. The first failing double word stays
latched until software clears the flag. Single errors can request the flash
interrupt. Double errors pend NMI. Injection reports the event directly,
without corrupting storage or simulating cache-dependent repeat reads.
[RM0444 §3.3.3][rm0444] specifies three zero low address bits, while the ECCR
register description calls the field a double-word offset. G071 exposes
the low 16 bits of the aligned byte address, so the two 64 KiB halves alias.

**Timing.** The F103 uses 40 µs per halfword and 20 ms per erase.
F4 uses 16 µs per store and the parallelism-dependent erase times in
[F411 Table 45](https://www.st.com/resource/en/datasheet/stm32f411re.pdf#page=93)
and [F446 Table 48](https://www.st.com/resource/en/datasheet/stm32f446re.pdf#page=112).
[G071 §5.3.10](https://media.digikey.com/pdf/Data%20Sheets/ST%20Microelectronics%20PDFS/STM32G071_Rev1_DS.pdf#page=76)
and [L476 §6.3.10](https://www.stmcu.jp/wp/wp-content/uploads/2017/08/DS10198_Rev8.pdf#page=164)
give typical row times of 1.70 and 1.91 ms. H7 uses
[H743 Table 140](https://www.st.com/resource/en/datasheet/stm32h743zi.pdf).
Option programming has no separate calibrated timing in these models.
F4 uses a word interval, G0 and L4 use a page erase plus a programming
interval, and H7 retains its 100 ms estimate.

## DMA, memory and other peripherals

<!-- support:begin stm32-other -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Circular and memory-to-memory DMA | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA streams, FIFO packing and bursts | · | · | 🟡 | · | 🟡 |
| DMAMUX | 🟡 | · | · | · | 🟡 |
| BDMA | · | · | · | · | 🟡 |
| MDMA | · | · | · | · | 🟡 |
| DMA2D (Chrom-ART) | · | · | · | · | 🟡 |
| QUADSPI | · | · | · / ❌ | ❌ | 🟡 |
| External memory (FMC) | · | · | · / ✅ | ✅ | 🟡 |
| SDIO, SDMMC | · | · | ❌ | ❌ | ❌ |
| RTC: calendar, alarms, wakeup timer, timestamps | ✅ | · | ✅ | ✅ | ✅ |
| RTC: counter with second, alarm and overflow interrupts | · | ✅ | · | · | · |
| RTC: tamper inputs | 🟡 | ✅ | 🟡 | 🟡 | ✅ |
| RTC: clock and calibration outputs, reference clock input | ❌ | ❌ | ❌ | ❌ | ❌ |
| RTC backup registers | ✅ | ✅ | ✅ | ✅ | ✅ |
| CRC unit | ✅ | ✅ | ✅ | ✅ | ✅ |
| RNG | · | · | · | ❌ | ✅ |
| RAMECC | · | · | · | · | 🟡 |
| HASH and CRYP (H753 only) | · | · | · | · | ✅ |
| Comparators | ✅ | · | · | ✅ | ✅ |
| USB PD | ❌ | · | · | · | · |
| Operational amplifiers | · | · | · | ✅ | ✅ |
| Voltage reference buffer (VREFBUF) | ✅ | · | · | ✅ | ✅ |
| DFSDM | · | · | · | ✅ | ✅ |
| SAI | · | · | · / 🟡 | 🟡 | 🟡 |
| SPDIFRX, camera interface (DCMI) | · | · | · / 🟡 | · | 🟡 |
| HDMI-CEC | ❌ | · | · / ❌ | · | ❌ |
| FMPI2C | · | · | · / ❌ | · | · |
| LCD-TFT and JPEG codec | · | · | · | · | ❌ |
| Segment LCD, touch sensing (TSC), firewall | · | · | · | ❌ | · |
| SWPMI | · | · | · | ❌ | ❌ |
| MDIOS, hardware semaphores (HSEM), clock recovery (CRS) | · | · | · | · | ❌ |
| Supply supervision (PVD, brown-out reset) | 🟡 | ❌ | ❌ | 🟡 | 🟡 |
| Trace (ITM, ETM, TPIU) | · | ❌ | ❌ | ❌ | ❌ |
<!-- support:end -->

In a column for two MCUs, `· / ❌` means that only the F446 has the peripheral.
The PVD compares the voltage from `set_vdd_mv` in the Rust API, or the PVD_IN pad
on L476 and the H7 (`set_pvd_in_mv`). A low voltage does not reset the chip. The PVD of F103,
F411 and F446 and the analog voltage detector (AVD) of the H7 are not emulated.

**DMA streams.** The F4 and H7 share a 16-byte FIFO per stream, priority arbitration,
packing in both directions, double buffering and flushing on disable. Direct transmit
preloads one item. Peripheral flow control starts at 65535. A final single or burst
request through `dma_last_request` flushes the stream. SDIO cannot supply that
signal yet. The bus grants requests immediately, so contention errors such as
`DMEIF` and the timing of H7 bufferable writes are missing. F446 ADC2 and ADC3
can send independent requests to DMA2. ADC multimode is unavailable.

**DMAMUX.** Synchronization and request generators count acknowledgements, chain
events and report overruns. EXTI, low-power timers and G071 TIM14 can drive
requests. Some D3 wake and interrupt sources need explicit input through
`dmamux_edge`. Configuration writes take effect immediately.

**FMC on the F446 and L476.** The registers, clock gate and reset are present. The LQFP64
package has no pins for an external memory, so none can be attached.

**RTC.** The clock follows virtual time and runs from the LSE, the LSI or the HSE. In Stop
and Standby, use the LSE or LSI. After a system reset, wait for `RSF` or set `BYPSHAD`
before reading the calendar. The backup registers survive a system reset.

| | Tamper inputs | Missing |
|---|---|---|
| G071 | PC13, PA0 | Internal tampers |
| F103 | PC13 | |
| F411 | PC13 | Alternate pins |
| F446 | PC13, PA0 | Alternate pins |
| L476 | PC13, PA0 | TAMP3 |
| H743, H753 | PC13, PC1, and PI8 where the package has it | |

A tamper clears the backup registers unless the firmware disables that. On the H743 and
H753 it also blocks the 4 KiB of backup SRAM, until the firmware writes a zero word there.
Changes of supply, voltage and temperature do not count as tampers.

The LSE of the F103 is ready at once.

[rm0008]: https://www.st.com/resource/en/reference_manual/rm0008-stm32f101xx-stm32f102xx-stm32f103xx-stm32f105xx-and-stm32f107xx-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
[rm0351]: https://www.st.com/resource/en/reference_manual/rm0351-stm32l47xxx-stm32l48xxx-stm32l49xxx-and-stm32l4axxx-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
[rm0383]: https://www.st.com/resource/en/reference_manual/rm0383-stm32f411xce-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
[rm0390]: https://www.st.com/resource/en/reference_manual/rm0390-stm32f446xx-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
[rm0433]: https://www.st.com/resource/en/reference_manual/rm0433-stm32h742-stm32h743753-and-stm32h750-value-line-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
[rm0444]: https://www.st.com/resource/en/reference_manual/rm0444-stm32g0x1-advanced-armbased-32bit-mcus-stmicroelectronics.pdf
