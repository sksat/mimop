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
