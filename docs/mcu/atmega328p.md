# ATmega328P

8-bit AVR microcontroller by Microchip. Arduino sketches built with PlatformIO run unmodified.

| | |
|---|---|
| Boards | [Arduino UNO](../boards/arduino-uno.md), [Arduino Nano](../boards/arduino-nano.md) |
| Documents | [Datasheet][atmega328p], [errata][atmega328p-errata] |

## Packages and revisions

The socketed UNO R3 uses PDIP28 and the Nano VQFN32. The SoC registry also accepts
TQFP32 and VQFN28 ([DS40002061B][atmega328p], ordering information, p. 635). The 32-pin packages
have two more ADC inputs, ADC6 and ADC7.
Revisions A, B and D are selectable. D is the default. C was never released.

See [errata](#errata) for the differences.

## Supported functions

<!-- support:begin atmega328p -->
| | Support | Details |
|---|:-:|---|
| avr-gdb, flash load and data spaces, Z2/Z3/Z4 on instruction data accesses | ✅ | |
| debugWIRE | ✅ | DWEN with unprogrammed lock bits takes over RESET. BREAK halts execution in this mode ([§25.4][atmega328p]). Section 25 omits the wire command encoding and sleep clock list. mimop has no wire transport and retains normal sleep clocks. |
| Timer0, Timer1 and Timer2 in normal and CTC modes, Timer1 capture or ICR1 TOP | ✅ | |
| Fast, phase correct and phase and frequency correct PWM, compare outputs and external T0/T1 clocks | ✅ | |
| Timer2 from a watch crystal or external clock (`ASSR`) | ✅ | |
| UART, SPI | ✅ | |
| TWI (I2C) 7-bit master and slave transmit and receive, general call writes, address masking, interrupts and clock stretching, wake on address match | 🟡 | The bits of a transfer do not appear on SDA and SCL. |
| Electrical bus arbitration | ✅ | |
| Supply voltage, brown-out reset and `OSCCAL` | ✅ | Typical levels and the typical curve of the oscillator. [Details](#supply-voltage-and-oscillator) |
| Programming over SPI (ISP) or the parallel interface | ❌ | |
| ADC: single conversions, free running mode | ✅ | |
| ADC: all seven interrupt flag triggers | ✅ | |
| Analog comparator, external interrupts, watchdog | ✅ | |
| EEPROM | ✅ | |
| Flash writing with SPM, lock bits, boot fuses | ✅ | mimop halts on duplicate buffer loads, reserved signature reads or blocked RWW accesses. Section 27 gives no result for these cases. |
| Clock fuses | ✅ | CLKPR takes effect at the write boundary. The ripple counter phase is unspecified. |
| `SLEEP`, SMCR, BODS and PRR | ✅ | |
<!-- support:end -->

## Timers and PWM

Set the DDR bit to drive a compare output. Disconnecting OC restores the
PORT latch. The UNO LED on D13 is separate from the six PWM pins.

| Timer | OCnA | OCnB | External counter input |
|---|---|---|---|
| 0 | D6 (PD6) | D5 (PD5) | D4 (PD4) |
| 1 | D9 (PB1) | D10 (PB2) | D5 (PD5) |
| 2 | D11 (PB3) | D3 (PD3) | See ASSR below |

T0 and T1 sample the pad every I/O cycle, including D5 driven by OC0B.
Allow three cycles for synchronization. Keep each half-period longer
than one cycle and the clock below half the I/O frequency. Faster edges
can alias. The model does not simulate metastability. GTCCR can reset
the shared Timer0/1 divider (PSRSYNC) and Timer2 divider (PSRASY).
Set TSM with the selected reset bits to hold them until release.

## ADC and Timer2

With ADATE set, ADTS 1–7 select ACI, INTF0, OCF0A, TOV0, OCF1B, TOV1
or ICF1. Only a rising flag starts a conversion. Clear the flag between
samples even if its interrupt is masked. After three CPU synchronization
cycles the ADC samples at two ADC clocks and finishes at 13.5. Timer1
capture accepts ICP1 (PB0) or the comparator output via ACIC.

The UNO uses the TOSC pins for its 16 MHz clock. To simulate a modified board
with a separate Timer2 clock, choose one source before running the firmware.

| Source | CLI | `[[boards]]` in mimop.toml | Rust on Atmega328pSystem |
|---|---|---|---|
| 32,768 Hz crystal | `--timer2-clock crystal` | `timer2_clock = "crystal"` | `soc.timer2.connect_crystal()` |
| External signal, e.g. 1 MHz | `--timer2-clock 1000000` | `timer2_clock = "1000000"` | `soc.timer2.connect_external_clock(1_000_000)?` |

Set EXCLK before AS2 for an external signal. Its frequency must be below
4 MHz. Without the selected source the emulator warns and Timer2 stops.
Each buffered write takes two rising TOSC1 edges. A second write to the
same busy register warns and is discarded. Hardware can corrupt the value.
After Power-save, TCNT2 reads the pre-sleep count until the next TOSC1
edge. Wait for an update to finish before going back to sleep to avoid
a repeated wake. The model assumes a stable source and keeps register
values when switching clocks or restarting the oscillator. Compare outputs
change in the timer clock domain. Interrupt flags cross to the CPU after
one timer cycle and three processor cycles.

## Sleep

`SLEEP` takes one cycle. With SMCR.SE clear, execution continues immediately.
With SE set, reserved mode codes 4 and 5 halt the emulator.

| Mode | Enabled interrupts that wake the CPU | UNO start-up cycles |
|---|---|---:|
| Idle | All modeled sources, including INT0/INT1 edges, comparator, SPI, USART RX and all timers | 0 |
| ADC Noise Reduction | Common sources below, asynchronous Timer2, ADC completion and EEPROM/SPM ready | 0 |
| Power-down | Common sources | 16,384 |
| Power-save | Common sources and Timer2 compare or overflow | 16,384 |
| Standby | Common sources | 6 |
| Extended Standby | Common sources and Timer2 compare or overflow | 6 |

All modes accept pin changes (PCINT), **low levels** on INT0/INT1, TWI slave
address matches and watchdog interrupts. On the ATmega328P, INT0/INT1 edge
detection requires the I/O clock and wakes only Idle. External and watchdog
resets restart at the reset vector. An external wait advances virtual time
through the requested timeout and reports `DORMANT waiting for external input`.

Idle and ADC Noise Reduction start an enabled, idle ADC. PRR freezes the
selected peripheral clocks. Power-save and Extended Standby also support
synchronous Timer2.

The table uses the UNO low fuse 0xFF. Add four halted cycles, then four for
interrupt entry if SREG.I is set. The handler runs before the instruction
following `SLEEP`. With I clear, execution resumes there without an ISR.
A timed MCUCR.BODS/BODSE sequence adds about 60 µs in the four deepest modes
when BOD is enabled. BODLEVEL selects 4.3, 2.7 or 1.8 V or disables detection.
Standby and Extended Standby require the resonator.
Power-down and Power-save use the oscillator start-up counts in
[Tables 9-4, 9-6, 9-12 and 9-14][atmega328p]. Internal RC sources take six oscillator cycles.

## TWI

[Host transfers and components](../connecting.md#i2c-targets) use bus 0 on the UNO.
The master clock follows `TWBR` and `TWPS`. Each address or data byte takes nine
clocks including ACK. START, repeated START and STOP each take one clock.
A pending `TWINT` pauses the next phase until firmware clears the flag.
While TWEN is set, SDA and SCL leave the port and read high, as with the pull-ups of a
bus. SCL is low while `TWINT` stretches the clock, and SDA is low after a START. The bits of a
transfer do not appear on the pins. There are no rise times or shorts. Submit `I2cTransfer` requests at the same tick as each other or the
firmware START to compete. Later host requests return a busy error. The first
differing address, direction, data or reader ACK bit decides the winner. Zero
wins. Losing hosts return their partial results. AVR loss gives `0x38` or, if
the winning address selects the AVR, `0x68`, `0x78` or `0xB0`. The clock
model uses symmetric periods rounded to CPU cycles during contention.
Conflicting STOP, repeated START and data phases warn and abort the transfer.

## Pins

An input passes the synchronizer and the edge detectors of the [datasheet][atmega328p]. Firmware that writes
PORTx, DDRx or PINx and reads PINx in the next instruction gets the old level, as on the chip, and needs
a `nop` in between. A pin change sets PCIFx after three clocks, and the noise canceler of ICP1 takes four
equal samples. INTF0 and INTF1 are set at the clock that samples the edge.

## SPI and USART

Both show their signals on the pins, one edge at a time, so a display or a flash works with the SPI and
with the SPI mode of the USART. SS of a master turns it into a slave when the pin is an input and goes
low. The datasheet leaves some cases open:

| Case | mimop |
|---|---|
| XCK of a synchronous master between frames | The clock keeps running |
| USART in SPI mode with DDR of XCK cleared | XCK does not leave the chip, and the transfer runs |
| UMSEL = 2 (reserved) | Works as the asynchronous mode |
| A frame that arrives while the receive buffer and the shift register are full | The shift register keeps the old frame, and DOR is set |
| RXD with nothing connected | Idle |

## Supply voltage and oscillator

VCC is 5 V until an input changes it. In a file for [`--input`](../testing.md#timed-input) and in scenarios, it is the analog input `VCC`:

```toml
[[event]]
t = "10ms"
adc = "VCC"
volts = 2.5
```

| Supply | Effect |
|---|---|
| Below the level that BODLEVEL selects (4.3, 2.7 or 1.8 V) by more than 25 mV | Brown-out reset with BORF. SRAM keeps its contents |
| Above the level by 25 mV | The start-up time of the fuses begins |
| Below 1.3 V | Power-on reset with PORF. The registers and the SRAM are lost, and read zero afterwards. The chip starts again above 1.4 V |
| Too low for the clock, such as 16 MHz at 3.3 V | A warning. The chip keeps running |

The levels are the typical ones of [tables 29-11 and 29-12][atmega328p]. AVCC, which the ADC can use as its reference,
follows VCC. A chip that sleeps with the detector turned off by BODS checks the supply when it wakes up.

With the internal RC oscillator, `OSCCAL` sets the clock along the typical curve for 25 °C ([figure 31-370][atmega328p]), from
4.2 to 13.4 MHz in two overlapping ranges. Its reset value, which is also the calibration byte of the signature row, is
`0xB2` and gives 8 MHz. It is different on each real chip. The oscillator also times the writes to EEPROM and flash, whatever
clock the CPU uses.

## Flash writing

SPM erases and writes 128-byte pages, and each operation takes 4.5 ms. Flash bytes that
were not loaded read as `0xFF`. The calibrated RC oscillator times the operation, so
[OSCCAL](#supply-voltage-and-oscillator) changes its length.

SPM in the application section has no effect. The emulator halts on a duplicate word load, a reserved
signature address, and a read or fetch from the blocked RWW section.

## Fuses and the boot section

The UNO starts sketches at address zero because mimop ships without a bootloader. A real
UNO starts in the 512-byte boot section at byte address `0x7E00`. To do the same, supply
an image that includes code there and change the high fuse:

```bash
mimop run combined.hex --board arduino-uno --hfuse 0xDE
```

| Option | Default |
|---|---|
| `--hfuse` | `0xDF` (BOOTRST=1) |
| `--lfuse` | `0xFF` |
| `--efuse` | `0xFD` |
| `--lock-bits` | `0xFF` |

Pass the actual bytes, with zero for a programmed bit. BOOTSZ, BOOTRST and the boot lock
bits control execution and access, and software can read the bytes with LPM.
Restoring a state restores its fuses.

The UNO has a 16 MHz resonator. Use `--lfuse 0xE2` for 8 MHz internal RC,
`0x62` for the same source divided by eight or `0xE3` for 128 kHz. Missing
sources, incompatible resonator ranges and reserved settings halt execution.
CKDIV8 sets the initial divider. Write 0x80 to CLKPR, then write CLKPS within
four CPU cycles. The divider changes at the write boundary. Hardware produces
two active edges during the switch, which takes one old period plus one to two new
periods. The datasheet leaves the exact ripple counter phase open. CKOUT drives PB0 (D8) even during reset.
With CKOUT enabled the board counts two ticks per CPU cycle to capture both
edges in VCD. The SoC always counts CPU cycles.

Firmware loading starts at reset release. External and watchdog resets hold
execution for oscillator start-up plus 14 oscillator cycles and the selected
delay (65 ms on the default UNO). EEPROM programming takes 3.4 ms for an
atomic write or 1.8 ms for either half. Independent deadlines round up to a
CPU cycle when the divider changes.

## Errata

[How to select a revision and single errata](../../README.md#chip-revisions-and-errata).

| Erratum | Revisions | | Behaviour |
|---|---|:-:|---|
| OSC32K | A, B | ✅ | The CPU does not start with CKSEL 4 or 5. Asynchronous Timer2 warns once on a connected crystal and keeps the nominal frequency, because Microchip gives no error magnitude. The UNO has no 32 kHz crystal, so it does not start with these settings on any revision. |
| TWI-SETUP | D | ✅ | Warns once if a slave transmitter writes TWDR and clears TWINT in consecutive instructions above 2 MHz. Put a delay between them. Microchip specifies no minimum delay, so mimop checks for adjacent two-cycle stores. It does not inject a false START or STOP. |
| ACME-MUX | A, B, D | ✅ | Setting ACME with MUX3 high disconnects the multiplexer until ACME is cleared. The ADC and the comparator then read 0 mV, as the floating level is not documented, and mimop warns once. Clear MUX3 before setting ACME. |

Their names on the command line start with `ATMEGA328P-`. The source is
[Microchip DS80000855][atmega328p-errata].

[atmega328p]: https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-DS-DS40002061B.pdf
[atmega328p-errata]: https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-SilConErrataClarif-DS80000855A.pdf
