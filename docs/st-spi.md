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
  digital inter-board connections. v1/v2 masters clock their paired controller
  internally. General master GPIO output and bit-level TI on v1/v2 remain open.
- H7 adds observed master pad edges and slave TI synchronization. For the
  unpredictable start-of-frame underrun the frame API returns no response.
  Overrun inhibits reception until cleared. Exact detection points, all
  SUSP and CRC interactions, NSS pulse and delay fields and TI MISO release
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
  link. F4 and G071 use Rust ports after I2S selection. Board component
  routing for these chips, SAI and SPDIFRX remains open.
- SAI models A/B FIFOs, free and masked TDM slots, synchronization, AC'97
  slots, SPDIF output, clock gates, IRQ and DMA. Rust supplies PDM bits.
  Complete GPIO waveforms including MCLK, external slave synchronization,
  mute, tristate, companding, codec handshakes and PDM startup timing remain
  open. SPDIFRX consumes recovered unit intervals through `spdif_symbol`,
  checks preambles and parity and exposes data and status. Raw input clock
  recovery, jitter, retries, idle timeout scheduling and exact buffer timing
  remain open. Some unmodeled options still lack an explicit diagnostic.

## Verification

- All 364 common STM32 tests passed. The chip serial contracts cover
  mid-word deselection, all four Motorola phases and polarities, bit order,
  H7 reload, randomized step versus batch execution and in-flight restore.
  The H7 and L476 SVD tests pass. RM0433 §51.3 overrides inherited PDM
  registers on SAI2/3. Table 447 ends at DIR, so the three SVD-only
  SPDIFRX identification words remain unmapped.
- All 26 targeted CLI, MB1364 and H743 firmware cases passed, including
  the four requested SPI examples, the I2S PAC fixture and H753 to nRF
  replay. Formatting, strict all-target Clippy and 80 Python tests passed.
- Broader runs at intermediate revisions passed 2361/2362, 1472/1473
  and 519/521 cases. The F411 snapshot fixture, Blue Pill USB build
  and L476 inventory failures passed on rerun. The CLI scenario
  `wire_slave_records_and_replays_host_write` remains blocked by the
  PlatformIO download of the AVR platform. The full suites were not
  repeated together at the final revision.

## Performance

Callgrind 3.24 instruction counts for the same local mimop-icount firmware
on 2ae1bff5 and the build started at 5b1f681e, before the final MMIO
inventory and test corrections. The CI baseline check rejected the host
tool versions and lacks the nRF entries. These are direct measurements.
The zero-regression target is unmet.

| Part | Workload | Execution | Before | After | Change |
| --- | --- | --- | ---: | ---: | ---: |
| nrf52840 | busy_loop | run_until | 150,019,962 | 150,019,994 | +0.000% |
| nrf52840 | radio | run_until | 155,074,276 | 155,077,470 | +0.002% |
| nrf52840 | uarte_dma | run_until | 370,538,539 | 371,212,263 | +0.182% |
| stm32f411 | spi_loop | run_until | 156,717,801 | 161,468,589 | +3.031% |
| stm32g071 | spi_loop | run_until | 748,507,930 | 737,975,710 | -1.407% |
| stm32h743 | busy_loop | run_until | 182,533,728 | 182,533,728 | +0.000% |
| stm32h743 | busy_loop | step_one | 101,728,373 | 101,728,373 | +0.000% |
| stm32h743 | spi_loop | run_until | 55,935,484 | 56,078,243 | +0.255% |

An optimized standalone H7 I2S controller loop sent 100,000 stereo pairs
at approximately 633,000 pairs/s during concurrent builds. The loop writes
packed 16-bit samples, advances 128 ticks per pair and checks both outputs.
A separate Callgrind run used 136,965,956 instructions for 10,000 pairs.
This excludes firmware execution, board routing and DMA.
