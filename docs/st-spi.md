# STM32 serial interface audit

## Support by part

The SPI slave, half-duplex, receive-only and CRC cells all remain partial on
each part. Each has frame exchange, DMA, interrupts, one-wire direction
selection, receive-only master clocks and hardware CRC. Paired Motorola
controllers and external slave clock and NSS transitions now have a bit path.
Ordinary SPI components keep the frame deadline.

| MCU | SPI | SPI I2S | Other audio |
| --- | --- | --- | --- |
| F103 medium density | v1, AFIO routing, no TI format | Absent on this variant (RM0008 §25.2.2) | — |
| F411 | v1 | SPI1–5, only I2S2ext and I2S3ext (RM0383 §20.4) | — |
| F446 | v1 | SPI1–3, two ordinary instances share clocks through `wire_i2s` (RM0390 §26.6.2) | SAI1/2, SPDIFRX |
| G071 | v2, packed DR | SPI1 (RM0444 §35.7) | — |
| L476 | v2, packed DR | Absent | SAI1/2 |
| H743 and H753 | v3, TSER reload, TSERF, MODF, TI synchronization | SPI1–3 (RM0433 §50.9) | SAI1–4, PDM on 1/4, SPDIFRX |

All listed audio implementations are partial. The manuals restrict CRC on
G071 and L476 to 8 or 16 data bits (RM0444 §35.5.14 and RM0351 §42.4.14).
With eight-bit data, CRC16 comparison and IRQ wait for the second byte.
In receive-only CRC mode the first unread frame occupies the sole buffer.
The next frame raises OVR regardless of FRXTH (RM0444 §35.5.9 and
RM0351 §42.4.9).
RM0433 §51.3 Table 430 limits PDM to SAI1 and SAI4, with D1–D3 and CK1–CK2.
The generic four-pair field in §51.6.18 exceeds the available pins.

## Wire behavior and remaining limits

- SPI slave selection follows external pad changes. Deselecting discards a
  partial word. On v1/v2, an unclocked Motorola NSS pulse preserves the
  queued word. Firmware can load DR after selection up to the first SCK
  edge (RM0383 §20.3 and RM0444 §35.5.8). The model does not cover all changes to direction or CRC
  during a transfer or all pad release delays. On all generations,
  `bus.observe_spi_transfer(id)` requests the next edge of an active master
  transfer without driving MISO. An attached frame device still exchanges
  the word on its final edge. An ordinary GPIO read alone does not switch
  on edge scheduling. Attaching an external MISO drive mid-word preserves
  earlier samples using the undriven bus default. The v1/v2 paths count
  the leading TI sync pulse and the short v2 word
  dummy bit (RM0383 Figs. 195–198 and 207, RM0444 §35.5.13). Queued v2
  transfers include the NSSP gap. With observed pads, v2 releases NSS
  half a cycle after the final trailing edge and preserves the high period
  across a late refill and restore. TI slaves hold MISO for half a baud
  period plus five peripheral cycles after the last sample. This is the
  integer between the strict bounds in RM0383 Fig. 196, RM0390 §26,
  RM0444 §35.5.13 and RM0351 §42.4.13.
- H7 stores 17–24 bit frames in three FIFO bytes per 32-bit access.
  A single residual frame of this size sets neither RXWNE nor RXPLVL.
  SPI and I2S require two packets to fit. The last short SPI packet can
  trigger TXP, DMA and IRQ as soon as the remaining data fits. With SPE
  clear, TXDR writes are discarded and transmit DMA waits (RM0433
  §§50.4.11, 50.4.14 and 50.11.6). SPI4–6 mask reserved high bits of
  DSIZE, CRCSIZE, CRCPOLY and UDRDR. The bus diagnoses TXDR writes and
  RXDR reads narrower than a frame without altering FIFO contents.
  DMA1 and BDMA tests start byte streams before enabling 16-bit SPI.
- H7 slaves shift on external SCK even with the kernel stopped (RM0433
  §50.6). Paired half-duplex controllers use only master MOSI and slave
  MISO, switching direction with SPE cleared (Fig. 613). The H7 bus
  diagnoses HDDIR changes with SPE held high in half-duplex mode. The model checks
  polynomial degree against DSIZE and rejects a CRC reload that would set
  TSIZE to 0xffff (RM0433 §§50.5.3 and 50.11.2). In-flight TXCRC and RXCRC
  reads show the last completed word. RM0433 §§50.11.11–12 warn that these
  reads may be incorrect during communication.
- RM0433 §50.11.1 distinguishes automatic suspension from CSUSP. With
  MASRX the model stops at a frame boundary, preserves CSTART and resumes
  when firmware frees FIFO space and clears SUSP. An automatic stop at
  TSER reload preserves the CRC calculation. The model omits possible
  extra clocks from SCK feedback latency on short frames or loaded pads.
  CSUSP clears CSTART. Clearing SUSP alone cannot resume an interrupted
  transaction, even when only its CRC remains. Disabling SPI cancels that
  pending frame. The next enable initializes a fresh transaction.
- H7 adds observed master pad edges and slave TI synchronization. For the
  unpredictable start-of-frame underrun the frame API returns no response.
  The pad path uses the configured underrun pattern. UDRDET captures at
  frame start, frame end or NSS. The model exposes the flag on capture.
  RM0433 §50.5 Fig. 625 gives no exact cycle count for propagation or
  clearing. Clearing UDR between words sends one more underrun pattern
  before consuming queued data. The cutoff for a clear near the last bit
  is unspecified. Overrun inhibits reception until cleared. Observed Motorola
  transfers use SSOM and MIDI for the NSS pulse (Fig. 620). When TXDR is
  empty, the model keeps the same pulse and waits for data before clocking
  the next word. The figure does not explicitly show starvation. Both CPHA
  settings are tested with refills before, during and after the pulse. TI sends a fresh sync
  clock after starvation or MASRX, including a refill at the same tick
  after the last edge has settled. TI slave MISO release
  uses half a baud period plus three kernel clocks from the final falling
  edge. RM0433 §50.5.1 permits two to four. The model uses the midpoint
  even when several edges are processed together.
- I2S supports Philips, left and right justified, PCM short and long, 16/24/32
  bits, master and slave, prescaling, MCK, DMA and interrupts. Clock sources
  include F4 PLLI2S, G071 SYSCLK/PLLP/HSI16 and the H7 SPI123 kernel mux.
  F411, F446, G071 and H7 can use I2S_CKIN. A rising input advances the
  divider. With the source stopped, the phase holds without a timer.
  H7 SPI1–3 masters also accept PC9 in SPI mode. Both observed SCK
  and TI slave MISO release advance on external kernel edges. SPI, I2S and SAI
  retain divider progress when switching clocks. A pending switch away
  from stopped PC9 waits for a rising edge and a live target. That edge
  completes the switch. RM0433 Fig. 61 bounds the gating delay without
  specifying an exact latency. Internal PLL startup and arbitrary clock
  phase offsets during switching remain approximate.
  H7 I2S supports both bit orders, realigns at WS, flags early sync
  through TIFRE and detects late sync with FIXCH. Variable channel lengths
  exclude right-justified data (RM0433 §50.9). Slave stop uses SPE only
  (§50.9.8). Asynchronous starts, noisy sync and some pin, clock-gate
  and error transitions remain incomplete. Sub-tick transitions can coincide at one CPU tick.
- Audio samples use virtual timestamps, signed values and channel numbers.
  A queued input takes precedence when due. An unconnected input defaults
  to silence. MB1364 accepts
  `audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1`.
  Directions are relative to the MCU. The nRF52840 uses PSEL routes. The
  H753 to nRF replay transfers samples into EasyDMA without a digital clock
  link. F411, F446 and G071 boards accept a single data direction, e.g.
  `audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1`. The extension and paired full
  duplex links also accept board declarations. SPDIFRX uses GPIO or the Rust symbol API.
- SAI models A/B FIFOs, free and masked TDM slots, synchronization, AC'97
  slots, SPDIF output, clock gates, IRQ and DMA. F446 SAI1 and H7 use
  I2S_CKIN. F446 SAI2 selects HSI/HSE instead (RM0390 RCC_DCKCFGR).
  L476 uses SAI1_EXTCLK and SAI2_EXTCLK. When no driver is
  connected to the selected AF, switching away from EXTCLK leaves that
  selector unchanged and raises a diagnostic. Other fields still update.
  RM0351 §6.4.28 gives no absence timeout. Either driven level counts as a
  connected source, so a paused driver is indistinguishable from a live one.
  H7 samples PDM through Rust or GPIO, drives CK1/2 and applies live delays
  after two frames. Discard both startup frames as required in RM0433 §51.4.10.
  The block models companding, mute detection and inactive-slot release.
  Configured AF pins carry SCK, FS, SD and MCLK. External slave clocks can
  start reception on FS. Early and missing FS edges raise AFSDET and
  LFSDET without moving the word boundary. AC’97 drives FS even with
  external SCK and forces tag bit 2 low. SPDIF forces master transmit mode,
  rejects synchronous operation and restarts with B after underrun recovery.
  SAI refreshes enabled blocks after AF changes. Remapping only SD leaves
  the pending clock edge unchanged while other signal changes can restart
  the divider. Precise release timing and codec handshakes remain incomplete. The first two invalid
  PDM words and sub-tick microphone setup and hold times are unspecified here.
- SPDIFRX accepts raw GPIO transitions or recovered unit intervals through
  `spdif_symbol`. It models clock acquisition, retries, timeouts, preambles,
  parity, data and status. After lock, a B preamble signals block start and
  latches whether to receive that block. Live mask changes preserve data in
  DR. Both DMA enables are writable while active (RM0390 Table 172 and
  RM0433 Table 446). Packed data uses the upper halfword for the earlier
  sample. An overrun drops the incoming subframe and, in stereo, its partner
  (RM0433 Figs. 681–682). Misplaced block markers and invalid pulse sequences
  stop reception before the next payload. Tests cover one-tick jitter,
  threshold crossings and a sample rate change. Exact buffer propagation
  delays and behavior with sustained noise remain unverified.

## Audio component declarations

Use the same declaration with `--component` and the browser. In `mimop.toml`,
put the pin assignments in `pins` and specify `type = "audio"`. Use `bus` for
the I2S instance. The optional `source` number and `sai` string belong at the
component level.

- F411 accepts `audio,ck=PB13,ws=PB12,sdout=PB15,sdin=PB14,i2s=2`.
  PB14 uses AF6 for I2S2ext and the other three pins use AF5 for I2S2.
  The extension has its own queue accessible through `extension_audio_port`.
- On F446 attach `audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1` first and then
  `audio,source=1,ck=PB13,ws=PB12,sdin=PB15,i2s=2`. Each declaration
  has its own data queue. The second instance uses the first instance's
  CK and WS only when both clock routes are configured. With two slaves
  use `i2s_input` on the first instance for external CK and WS. The second
  samples its own SD pin. Only one such pair is supported per board.
- SAI uses `ck` for SCK and `ws` for FS. Specify one data direction.
  Examples include `audio,ck=PB10,ws=PA3,sdout=PB2,sai=1A` on F446,
  `audio,ck=PB3,ws=PA4,sdin=PB5,sai=1B` on L476 and
  `audio,ck=PD0,ws=PD4,sdout=PD1,mck=PD15,sai=3A` on MB1364.
  Only blocks with all declared pins bonded on the board are selectable.
  The controller registers determine the direction during operation.

## Board links

The Rust call `master.run_linked_spi_until(tx_id, &mut peer, rx_id, limit)`
connects two MB1364 boards for an active, internally clocked transfer.
Configure the alternate functions on both boards first. The runner checks
the current SPI or I2S roles, routes the data pins in the selected directions,
and advances to the next master deadline. Save both boards at the same
boundary and repeat the call with the same IDs after restore.

The runner requires equal CPU clock rates and aligned ticks, one NSS or WS
pin per side and signals on ports A–D. It supports hardware NSS Motorola
full duplex and I2S with matching data directions. It returns an error for
an absent clock or diverging board times. It does not connect independent
clock grids, multiplex several peers or carry sub-tick edges. Other boards
can use the public GPIO output levels and enables to supply their own wires.

## Verification

- The F411 and F446 boards restore both data streams mid-slot. The F446
  slave-pair test switches PB13 away from CK and checks that reception
  stops. H743 remaps SD between clock edges without changing the deadline.
  F446, L476 and H743 accept matching SAI blocks and reject mixed pins.
  Browser configuration and TOML tests cover the new selectors.

- The MB1364 runner exchanges bytes in all four Motorola modes, delivers
  the last clock before releasing NSS, and reproduces both snapshots after
  a seven-edge split. Philips I2S replay drives WS and SD before CK, allows
  unused data pins to remain unconfigured and rejects two transmitters.
- All six parts test late MISO and passive probes. Driving MISO low after
  the fifth half cycle gives three high samples and five low samples.
  The probe tests also check that loopback still returns the original byte.
- All 91 common SPI generation contracts, 12 SAI contracts and nine SPDIFRX contracts passed.
  Tests cover SPDIF clock recovery, retries and acquisition restore,
  F446 and H743 idle timeouts, H743 SAI master and slave edges, and F4
  and G071 board audio attachment.
- All 408 common STM32 tests passed. The chip serial contracts cover
  mid-word deselection, all four Motorola phases and polarities, bit order,
  H7 reload, randomized step versus batch execution and in-flight restore.
  The H7 and L476 SVD tests pass. RM0433 §§50.11.3 and 50.11.10–13
  override writable CRC results and full-width SPI4–6 fields in the H743
  SVD. RM0433 §51.3 overrides inherited PDM
  registers on SAI2/3. Table 447 ends at DIR, so the three SVD-only
  SPDIFRX identification words remain unmapped.
- All 26 targeted CLI, MB1364 and H743 firmware cases passed, including
  the four requested SPI examples, the I2S PAC fixture and H753 to nRF
  replay. The unmodified HAL `spi_hardware_cs.rs` reaches a diagnostic
  when starting its echo loop. Its endless transaction ends using CSUSP
  and then restarts without cycling SPE. RM0433 §50.11.1 requires clearing
  SUSP and cycling SPE. The test verifies the diagnostic and performs those
  writes in a separate replay before checking echo data and NSS timing.
  Formatting, strict all-target Clippy and 80 Python tests passed.
- Nextest passed all 4,135 selected tests across 401 binaries, with 434
  skipped. The PlatformIO registry returned HTTP 403. The Uno replay case
  passed with `PLATFORMIO_CORE_DIR=$HOME/avr-pio`, using platform-atmelavr
  5.1.0, ArduinoCore-avr 1.8.6, Debian AVR GCC 5.4.0 and SCons 4.8.1.
- TI release tests cover three dividers on F411, F446, G071, L476 and
  H743. H7 also checks fractional kernel timing, batched edges, another
  sync pulse, snapshot replay and external clock stalls. SPI1–3 resume
  after seven PC9 pulses and finish on pulse sixteen at MBR=0. H743 and
  MB1364 use snapshot schema 37 for the pending clock switch,
  NSS pulse, software stop and pending underrun pattern.
- External clock contracts cover all four I2S parts and all three SAI
  families. H743 replay restores SPI1 and SAI1 mid-transfer with different
  dividers on PC9 and compares step and batch state. Both PDM instances
  passed the GPIO clock and sample test.
- Nine H7 I2S contracts cover all five formats, both bit orders, DMA,
  suspension, variable-length slots and restore in both data and padding.
  SPI6 and SPI4 transfer in both directions using the same half-duplex wire.

## Performance

Callgrind 3.24 instruction counts for the same local mimop-icount firmware
on 2ae1bff5 and the code in 83eaaa8f. The CI baseline check rejected the host
tool versions and lacks the nRF entries. These are direct measurements.
None of the eight measured workloads increased its instruction count.

| Part | Workload | Execution | Before | After | Change |
| --- | --- | --- | ---: | ---: | ---: |
| nrf52840 | busy_loop | run_until | 150,019,962 | 150,019,962 | +0.000% |
| nrf52840 | radio | run_until | 155,074,276 | 155,074,276 | +0.000% |
| nrf52840 | uarte_dma | run_until | 370,538,539 | 370,487,011 | -0.014% |
| stm32f411 | spi_loop | run_until | 156,717,801 | 155,670,524 | -0.668% |
| stm32g071 | spi_loop | run_until | 748,507,930 | 740,450,618 | -1.076% |
| stm32h743 | busy_loop | run_until | 182,533,728 | 182,533,728 | +0.000% |
| stm32h743 | busy_loop | step_one | 101,728,373 | 101,728,373 | +0.000% |
| stm32h743 | spi_loop | run_until | 55,935,484 | 53,828,126 | -3.767% |

An optimized standalone H7 I2S controller loop sent 100,000 stereo pairs
at approximately 614,000 pairs/s during concurrent tests. The loop writes
packed 16-bit samples, advances 128 ticks per pair and checks both outputs.
A separate Callgrind run used 147,508,100 instructions for 10,000 pairs.
This excludes firmware execution, board routing and DMA.
