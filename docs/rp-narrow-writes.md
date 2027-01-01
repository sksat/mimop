# RP narrow writes

RP2040 §§2.1.2–4 and RP2350 §§2.1.3–5 describe the write bus.
For an IO word, repeat a byte four times or a halfword twice and discard
address bits 1:0. On RP2350 the +0x4000 peripheral alias instead drives
only the addressed lanes and zeros the others. Apply XOR, SET or CLR
(+0x1000, +0x2000 or +0x3000) to that operand. No implicit CPU or DMA
read precedes a store. Peripheral masks and side effects still apply.

The [Hazard3 manual](https://wren.wtf/hazard3/doc/) §§2.5.8–9 leaves unused
HWDATA lanes undefined. The [Hazard3 RTL](https://github.com/Wren6991/Hazard3/blob/stable/hdl/hazard3_core.v#L1343-L1345)
repeats SB and SH data, consistent with the RP2350 bus contract.
The model retains byte lanes for ordinary boot RAM stores and rejects
narrow M0+ PPB stores as unsupported. The latter are architecturally
unpredictable. OTP programming remains unsupported.

| Destination | Treatment |
| --- | --- |
| APB and AHB registers including DMA, PWM, TIMER, WATCHDOG, USB control, XIP_CTRL, SSI/QMI | IO word, including atomic aliases where supported |
| PIO registers and TX FIFOs, RP2350 HSTX control and FIFO | IO word, one FIFO push |
| UART DR, SPI SSPDR, I2C DATA_CMD | IO word before field selection, including command bits. The hardware atomic interposer can itself perform a read for aliases |
| SIO including interpolators and spinlocks | IO word, dedicated aliases only |
| USB DPSRAM | Memory lanes, no atomic aliases (RP2040 §4.1, RP2350 §12.7.3.7) |
| SRAM and writable XIP memory | Memory lanes |
| RP2350 SHA-256 | IO registers except WDATA, which consumes the transfer size (§12.13.3) |
| RP2350 boot RAM | Secure APB SRAM with atomic aliases (§4.3). The section does not explicitly specify narrow data writes. Lock registers are IO |
| RP2350 OTP | OTPD read-only, OTPC APB registers, no atomic access through SBPI (§13.3.2) |
| RP2350 ACCESSCTRL | IO word subject to the 0xacce key and permissions |
| Cortex PPB | M0+ system control and NVIC require words. M33 honours lanes where supported, including priorities and W1C fault bytes |
| Self-hosted CoreSight | Separate address map, no generic alias folding |

RP2350 §2.2 assigns distinct addresses using bit 14 inside OTP data and
CoreSight. Do not treat that bit as a global address mask. The datasheet
does not enumerate every endpoint supporting the zero-fill mirror or
specify useful atomic semantics for write-only FIFOs.

## Instruction counts

One x86-64 run per workload with Rust 1.101.0, release profile and
`perf stat -e instructions:u` around `mimop-icount run` with default
warmup and duration. Both builds used identical firmware. Counts
include startup. The path is `run_until` unless marked `step_one`.

| Chip and workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| `rp2040/blink_simple` | 61,238,465 | 61,230,590 | -0.01% |
| `rp2040/blink_toggle` | 100,840,076 | 99,731,501 | -1.10% |
| `rp2040/blink_toggle/step_one` | 212,184,848 | 212,184,726 | -0.00% |
| `rp2040/dma_blocks2` | 17,684,659 | 17,241,331 | -2.51% |
| `rp2040/dma_blocks4` | 54,739,575 | 53,250,527 | -2.72% |
| `rp2040/dma_memcpy_loop` | 490,433,343 | 482,811,641 | -1.55% |
| `rp2040/dma_pio_uart` | 61,537,858 | 61,530,977 | -0.01% |
| `rp2040/dma_scatter` | 814,165,684 | 796,373,654 | -2.19% |
| `rp2040/dma_uart_tx_loop` | 132,373,633 | 131,537,376 | -0.63% |
| `rp2040/dma_ws2812` | 168,621,572 | 166,752,534 | -1.11% |
| `rp2040/pio_blink` | 10,395,397 | 10,396,076 | +0.01% |
| `rp2040/pio_uart_tx` | 15,570,382 | 15,585,757 | +0.10% |
| `rp2040/pio_ws2812` | 42,007,131 | 42,023,988 | +0.04% |
| `rp2040/pwm_fade` | 141,808,084 | 137,714,120 | -2.89% |
| `rp2350/blink_sio` | 14,923,639 | 14,923,877 | +0.00% |
| `rp2350/blink_sio/step_one` | 292,059,065 | 292,058,819 | -0.00% |
| `rp2350/blink_sio_mpu` | 19,770,672 | 19,771,597 | +0.00% |
| `rp2350/dma_memcpy_loop` | 109,266,857 | 109,386,198 | +0.11% |
| `rp2350/dma_uart_tx_loop` | 104,267,285 | 104,270,387 | +0.00% |
| `rp2350/dma_ws2812` | 128,649,010 | 128,618,898 | -0.02% |
| `rp2350/h3_poll` | 19,087,281 | 16,209,233 | -15.08% |
| `rp2350/pio_blink` | 1,221,068 | 1,221,032 | -0.00% |
| `rp2350/pio_uart_tx` | 5,485,700 | 5,486,792 | +0.02% |
| `rp2350/pio_ws2812` | 34,571,175 | 34,573,519 | +0.01% |
| `rp2350/pwm_fade` | 108,744,045 | 108,743,870 | -0.00% |
