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
RM0433 §51.3 restricts the PDM interface to two instances.

## Wire behavior and remaining limits

- SPI slave selection follows external pad changes. Deselecting discards a
  partial word. The model does not cover all changes to direction or CRC
  during a transfer, pad release delays, late observers, passive probes or
  automatic inter-board routing. Wired v1/v2 masters drive GPIO on half
  cycles when a controller or external input was connected at configuration.
  A passive GPIO reader alone does not request clock events. Observed v1/v2
  TI transfers include the leading sync pulse, FRE and the short v2 word
  dummy bit (RM0383 Figs. 195–198 and 207, RM0444 §35.5.13). Unobserved
  TI timing and exact MISO release remain incomplete.
- H7 adds observed master pad edges and slave TI synchronization. For the
  unpredictable start-of-frame underrun the frame API returns no response.
  The pad path uses the configured underrun pattern. UDRDET captures at
  frame start, frame end or NSS. The model exposes the flag on capture.
  RM0433 §50.5 Fig. 625 gives no exact cycle count for propagation or
  clearing. Overrun inhibits reception until cleared. Some SUSP and CRC
  interactions, NSS pulse and delay fields and TI MISO release
  (half a baud period plus two to four kernel clocks) need further work.
- I2S supports Philips, left and right justified, PCM short and long, 16/24/32
  bits, master and slave, prescaling, MCK, DMA and interrupts. Clock sources
  include F4 PLLI2S, G071 SYSCLK/PLLP/HSI16 and the H7 SPI123 kernel mux.
  External I2S_CKIN, variable slave slots, malformed sync, slave suspension,
  asynchronous starts and every pin, clock-gate and error transition are
  incomplete. Sub-tick transitions can coincide at one CPU tick.
- Audio samples use virtual timestamps, signed values and channel numbers.
  A queued input takes precedence when due. An unconnected input defaults
  to silence. MB1364 accepts
  `audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1`.
  Directions are relative to the MCU. The nRF52840 uses PSEL routes. The
  H753 to nRF replay transfers samples into EasyDMA without a digital clock
  link. F411, F446 and G071 boards accept a single data direction, e.g.
  `audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1`. The extension and paired full
  duplex links, SAI and SPDIFRX still require Rust attachment.
- SAI models A/B FIFOs, free and masked TDM slots, synchronization, AC'97
  slots, SPDIF output, clock gates, IRQ and DMA. Rust supplies PDM bits.
  The block models companding, mute detection and inactive-slot release.
  Configured AF pins carry SCK, FS, SD and MCLK. External slave clocks can
  start reception on FS. Live AF changes, malformed sync, precise release
  timing, codec handshakes and PDM startup and pad timing remain incomplete.
- SPDIFRX accepts raw GPIO transitions or recovered unit intervals through
  `spdif_symbol`. It models clock acquisition, retries, timeouts, preambles,
  parity, data and status. Jitter tolerance and exact buffer timing still
  need validation. Some unmodeled options lack an explicit diagnostic.

## Verification

- Two H743 Nucleo boards exchange bytes in all four SPI modes using the
  GPIO API. The test delivers the last clock before releasing NSS at the
  same tick. Philips I2S replay drives WS and SD before CK and restores
  both boards mid-slot. These tests supply the wires in Rust.
- All 68 common SPI generation contracts and nine SAI contracts passed.
  Tests cover SPDIF clock recovery, retries and acquisition restore,
  F446 and H743 idle timeouts, H743 SAI master and slave edges, and F4
  and G071 board audio attachment.
- All 372 common STM32 tests passed. The chip serial contracts cover
  mid-word deselection, all four Motorola phases and polarities, bit order,
  H7 reload, randomized step versus batch execution and in-flight restore.
  The H7 and L476 SVD tests pass. RM0433 §51.3 overrides inherited PDM
  registers on SAI2/3. Table 447 ends at DIR, so the three SVD-only
  SPDIFRX identification words remain unmapped.
- All 26 targeted CLI, MB1364 and H743 firmware cases passed, including
  the four requested SPI examples, the I2S PAC fixture and H753 to nRF
  replay. Formatting, strict all-target Clippy and 80 Python tests passed.
- Nextest ran 4,053 tests across the touched crates, boards and CLI.
  4,051 passed and 434 additional tests were skipped. One failure was
  the stale H743 decoder fingerprint. All 20 H743 library tests passed
  after checking the new register boundaries against RM0433 Tables 441
  and 447 and updating the two affected windows. The CLI scenario
  `wire_slave_records_and_replays_host_write` failed before emulation
  because PlatformIO could not fetch the AVR platform for Arduino Uno.
- The broad build preceded the last H743 and nRF scheduling optimizations.
  Targeted reruns passed all 184 nRF library tests, 35 H743 serial
  contracts and eight Nucleo H743 board serial tests.

## Performance

Callgrind 3.24 instruction counts for the same local mimop-icount firmware
on 2ae1bff5 and the code in 7b56010a. The CI baseline check rejected the host
tool versions and lacks the nRF entries. These are direct measurements.
The zero-regression target is unmet.

| Part | Workload | Execution | Before | After | Change |
| --- | --- | --- | ---: | ---: | ---: |
| nrf52840 | busy_loop | run_until | 150,019,962 | 150,019,994 | +0.000% |
| nrf52840 | radio | run_until | 155,074,276 | 155,077,470 | +0.002% |
| nrf52840 | uarte_dma | run_until | 370,538,539 | 371,154,294 | +0.166% |
| stm32f411 | spi_loop | run_until | 156,717,801 | 156,059,544 | -0.420% |
| stm32g071 | spi_loop | run_until | 748,507,930 | 739,357,054 | -1.223% |
| stm32h743 | busy_loop | run_until | 182,533,728 | 182,533,728 | +0.000% |
| stm32h743 | busy_loop | step_one | 101,728,373 | 101,728,373 | +0.000% |
| stm32h743 | spi_loop | run_until | 55,935,484 | 55,621,402 | -0.562% |

An optimized standalone H7 I2S controller loop sent 100,000 stereo pairs
at approximately 251,000 pairs/s during concurrent builds. The loop writes
packed 16-bit samples, advances 128 ticks per pair and checks both outputs.
A separate Callgrind run used 136,965,894 instructions for 10,000 pairs.
This excludes firmware execution, board routing and DMA.
