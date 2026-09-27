//! RP2350 GPIO coprocessor (GPIOC, CP0) — Phase R-4 coproc Step 1.
//!
//! GPIOC is a per-core fast path onto the SIO GPIO registers (RP2350
//! datasheet §3.6.1): every operation is defined by pico-sdk's
//! `hardware/gpio_coproc.h` as "equivalent to" a SIO GPIO register access,
//! so this module does not keep any state of its own. It translates each
//! accepted `MCR`/`MCRR`/`MRC`/`MRRC` on CP0 into the equivalent SIO MMIO
//! accesses through the core's own bus (`BusAccessor`). On the full system
//! that is `SystemBus` → `Sio::write` → `SioWriteEffect::GpioDirty`, so GPIOC
//! writes join the same FUNCSEL-merging GPIO resolve as `STR`s to SIO.
//!
//! Instruction map (`two == false`, CRn == 0 and opc2 == 0 for MCR/MRC;
//! CRm selects the register):
//!
//! | instruction | opc1  | CRm            | operation                        |
//! |-------------|-------|----------------|----------------------------------|
//! | MCR         | 0..=3 | c0/c1/c4/c5    | lo/hi OUT/OE put/xor/set/clr (Rt = mask) |
//! | MCR         | 5..=7 | c0/c4          | single-bit OUT/OE xor/set/clr (Rt = pin) |
//! | MCRR        | 0..=3 | c0/c4          | hilo OUT/OE put/xor/set/clr (Rt = lo, Rt2 = hi) |
//! | MCRR        | 4     | c0/c4          | single-bit put (Rt = pin, Rt2 = value) |
//! | MCRR        | 5..=7 | c0/c4          | conditional single-bit xor/set/clr |
//! | MCRR        | 8..=11| c0/c4          | indexed put/xor/set/clr (Rt = mask, Rt2 = index) |
//! | MRC         | 0     | c0/c1/c4/c5/c8/c9 | lo/hi OUT / OE / IN read      |
//! | MRRC        | 0     | c0/c4/c8       | hilo OUT / OE / IN read (Rt = lo, Rt2 = hi) |
//!
//! CRm c0/c1 = OUT lo/hi, c4/c5 = OE lo/hi, c8/c9 = IN lo/hi. IN is the pad
//! input (`SIO GPIO_IN` / `GPIO_HI_IN`), not the OUT latch.
//!
//! KNOWN LIMITATION (inherited from `crate::sio`, not specific to GPIOC):
//! the SIO `GPIO_IN` / `GPIO_HI_IN` values are not updated from the pads.
//! Nothing in the system copies the resolved pad level (external input
//! layer or an output looped back through the pad) into
//! `Sio::gpio` / `Sio::gpio_hi`; they hold only what `set_input` stored
//! directly (the tests do this). So the IN reads here return the same
//! value as an `LDR` from `GPIO_IN`, which on the full system is 0 unless
//! a test presets it, where silicon would return the pad level.
//!
//! Every other CP0 encoding — `MCR #4`, other opc1/CRm/CRn/opc2 values,
//! `CDP`, and all `MCR2`/`MRC2`/`MCRR2`/`MRRC2` forms — is rejected by the
//! coprocessor, which on silicon is an UNDEFINSTR UsageFault. The emulator
//! has no UsageFault delivery yet, so it surfaces
//! `CpuError::UndefinedInstruction` and halts (see `cpu::coproc`).
//!
//! Modelling choices for inputs the SDK leaves undefined (not verified on
//! hardware):
//! * single-bit forms use `pin[5:0]` (pins 32..=63 address the hi bank);
//! * the conditional / put value is `Rt2[0]`;
//! * indexed forms select lo/hi with `index[0]` (the SDK defines only 0/1).
//!
//! MCRR / MRRC "hilo" forms are single-cycle on silicon. Here they are two
//! bus accesses inside one instruction; the system resolves GPIO once per
//! step after the core retires the instruction, so no observer can see the
//! half-updated state (both writes set the same `gpio_dirty` flag).

use essiun_core::bus::{BusAccessor, BusError};

use super::coproc::{CoprocRequest, CoprocResponse};

/// SIO base address (RP2350 datasheet §3.1.11). The offsets below follow
/// the lo/hi-interleaved register table in `crate::sio`.
const SIO_BASE: u32 = 0xD000_0000;

/// Which GPIO register family an operation targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// GPIO_OUT / GPIO_HI_OUT.
    Out,
    /// GPIO_OE / GPIO_HI_OE.
    Oe,
}

/// Which read-back source an MRC / MRRC samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Out,
    Oe,
    /// Pad input (GPIO_IN / GPIO_HI_IN).
    In,
}

/// 32-bit half of the 64-bit GPIO view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half {
    /// GPIO0-31.
    Lo,
    /// GPIO32-63 (the GPIO_HI_* window).
    Hi,
}

/// SIO-style write operation (`opc1 & 3` in every write form).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOp {
    Put,
    Xor,
    Set,
    Clr,
}

impl WriteOp {
    fn from_bits(bits: u8) -> Self {
        match bits & 3 {
            0 => Self::Put,
            1 => Self::Xor,
            2 => Self::Set,
            _ => Self::Clr,
        }
    }
}

/// A decoded GPIOC operation (instruction shape only; operand values come
/// from the `CoprocRequest`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpiocOp {
    /// `gpioc_{lo,hi}_{out,oe}_{put,xor,set,clr}` — MCR, Rt = mask/value.
    Mask {
        target: Target,
        half: Half,
        op: WriteOp,
    },
    /// `gpioc_hilo_{out,oe}_*` — MCRR, Rt → lo, Rt2 → hi, one operation.
    Hilo { target: Target, op: WriteOp },
    /// `gpioc_bit_{out,oe}_{xor,set,clr}` — MCR, Rt = pin. Never `Put`.
    Bit { target: Target, op: WriteOp },
    /// `gpioc_bit_{out,oe}_put` (`Put`) and `*_{xor2,set2,clr2}` — MCRR,
    /// Rt = pin, Rt2[0] = value.
    BitCond { target: Target, op: WriteOp },
    /// `gpioc_index_{out,oe}_*` — MCRR, Rt = mask/value, Rt2 = index.
    Index { target: Target, op: WriteOp },
    /// `gpioc_{lo,hi}_{out,oe,in}_get` — MRC.
    Read { source: Source, half: Half },
    /// `gpioc_hilo_{out,oe,in}_get` — MRRC, lo → Rt, hi → Rt2.
    ReadHilo { source: Source },
}

/// CRm for the write forms that address a whole 64-bit family
/// (MCRR and single-bit MCR): c0 = OUT, c4 = OE.
fn target_of_crm(crm: u8) -> Option<Target> {
    match crm {
        0 => Some(Target::Out),
        4 => Some(Target::Oe),
        _ => None,
    }
}

impl GpiocOp {
    /// Decode a CP0 request. `None` means the coprocessor rejects the
    /// encoding (UNDEFINED).
    pub fn decode(request: &CoprocRequest) -> Option<Self> {
        match *request {
            CoprocRequest::Mcr {
                two: false,
                opc1,
                crn: 0,
                crm,
                opc2: 0,
                ..
            } => match opc1 {
                0..=3 => {
                    let (target, half) = match crm {
                        0 => (Target::Out, Half::Lo),
                        1 => (Target::Out, Half::Hi),
                        4 => (Target::Oe, Half::Lo),
                        5 => (Target::Oe, Half::Hi),
                        _ => return None,
                    };
                    Some(Self::Mask {
                        target,
                        half,
                        op: WriteOp::from_bits(opc1),
                    })
                }
                5..=7 => Some(Self::Bit {
                    target: target_of_crm(crm)?,
                    op: WriteOp::from_bits(opc1),
                }),
                _ => None,
            },
            CoprocRequest::Mcrr {
                two: false,
                opc1,
                crm,
                ..
            } => {
                let target = target_of_crm(crm)?;
                let op = WriteOp::from_bits(opc1);
                match opc1 {
                    0..=3 => Some(Self::Hilo { target, op }),
                    4..=7 => Some(Self::BitCond { target, op }),
                    8..=11 => Some(Self::Index { target, op }),
                    _ => None,
                }
            }
            CoprocRequest::Mrc {
                two: false,
                opc1: 0,
                crn: 0,
                crm,
                opc2: 0,
            } => {
                let (source, half) = match crm {
                    0 => (Source::Out, Half::Lo),
                    1 => (Source::Out, Half::Hi),
                    4 => (Source::Oe, Half::Lo),
                    5 => (Source::Oe, Half::Hi),
                    8 => (Source::In, Half::Lo),
                    9 => (Source::In, Half::Hi),
                    _ => return None,
                };
                Some(Self::Read { source, half })
            }
            CoprocRequest::Mrrc {
                two: false,
                opc1: 0,
                crm,
            } => {
                let source = match crm {
                    0 => Source::Out,
                    4 => Source::Oe,
                    8 => Source::In,
                    _ => return None,
                };
                Some(Self::ReadHilo { source })
            }
            _ => None,
        }
    }
}

/// Why GPIOC could not complete a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpiocFault {
    /// Reserved / unsupported CP0 encoding (UNDEFINED).
    Undefined,
    /// The SIO access itself failed (a bus without SIO mapped).
    Bus(BusError),
}

impl From<BusError> for GpiocFault {
    fn from(e: BusError) -> Self {
        Self::Bus(e)
    }
}

/// SIO register offset for a write of `op` to `target`/`half`
/// (see the table in `crate::sio`).
fn write_offset(target: Target, half: Half, op: WriteOp) -> u32 {
    let base = match (target, op) {
        (Target::Out, WriteOp::Put) => 0x010,
        (Target::Out, WriteOp::Set) => 0x018,
        (Target::Out, WriteOp::Clr) => 0x020,
        (Target::Out, WriteOp::Xor) => 0x028,
        (Target::Oe, WriteOp::Put) => 0x030,
        (Target::Oe, WriteOp::Set) => 0x038,
        (Target::Oe, WriteOp::Clr) => 0x040,
        (Target::Oe, WriteOp::Xor) => 0x048,
    };
    match half {
        Half::Lo => base,
        Half::Hi => base + 4,
    }
}

/// SIO register offset for a read of `source`/`half`.
fn read_offset(source: Source, half: Half) -> u32 {
    let base = match source {
        Source::In => 0x004,
        Source::Out => 0x010,
        Source::Oe => 0x030,
    };
    match (source, half) {
        (_, Half::Lo) => base,
        // GPIO_HI_IN is at 0x008 (IN lo/hi are adjacent words too).
        (_, Half::Hi) => base + 4,
    }
}

fn sio_write<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    target: Target,
    half: Half,
    op: WriteOp,
    value: u32,
) -> Result<(), BusError> {
    bus.write32(ctx, SIO_BASE + write_offset(target, half, op), value)
}

fn sio_read<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    source: Source,
    half: Half,
) -> Result<u32, BusError> {
    bus.read32(ctx, SIO_BASE + read_offset(source, half))
}

/// Single-bit write of `(value[0] << pin[5:0])` as `op` (SET/CLR/XOR).
/// `Put` selects SET or CLR from the value, as `gpioc_bit_*_put`.
fn bit_write<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    target: Target,
    op: WriteOp,
    pin: u32,
    value: bool,
) -> Result<(), BusError> {
    let pin = pin & 63;
    let half = if pin < 32 { Half::Lo } else { Half::Hi };
    let bit = 1u32 << (pin & 31);
    match op {
        WriteOp::Put => {
            let op = if value { WriteOp::Set } else { WriteOp::Clr };
            sio_write(bus, ctx, target, half, op, bit)
        }
        // Conditional forms with value == 0 write an all-zero mask, which
        // is a no-op on SET/CLR/XOR (as the SDK's `(uint64_t)val << pin`).
        _ => sio_write(bus, ctx, target, half, op, if value { bit } else { 0 }),
    }
}

/// Execute one CP0 request against the SIO registers reachable through
/// `bus`.
pub fn execute<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    request: &CoprocRequest,
) -> Result<CoprocResponse, GpiocFault> {
    let op = GpiocOp::decode(request).ok_or(GpiocFault::Undefined)?;
    match (op, *request) {
        (GpiocOp::Mask { target, half, op }, CoprocRequest::Mcr { value, .. }) => {
            sio_write(bus, ctx, target, half, op, value)?;
        }
        (GpiocOp::Bit { target, op }, CoprocRequest::Mcr { value, .. }) => {
            bit_write(bus, ctx, target, op, value, true)?;
        }
        (GpiocOp::Hilo { target, op }, CoprocRequest::Mcrr { lo, hi, .. }) => {
            // Both halves in one instruction: GPIO is resolved only after
            // the instruction retires, so the pair is observed atomically.
            sio_write(bus, ctx, target, Half::Lo, op, lo)?;
            sio_write(bus, ctx, target, Half::Hi, op, hi)?;
        }
        (GpiocOp::BitCond { target, op }, CoprocRequest::Mcrr { lo, hi, .. }) => {
            bit_write(bus, ctx, target, op, lo, hi & 1 != 0)?;
        }
        (GpiocOp::Index { target, op }, CoprocRequest::Mcrr { lo, hi, .. }) => {
            let half = if hi & 1 == 0 { Half::Lo } else { Half::Hi };
            sio_write(bus, ctx, target, half, op, lo)?;
        }
        (GpiocOp::Read { source, half }, CoprocRequest::Mrc { .. }) => {
            return Ok(CoprocResponse::Word(sio_read(bus, ctx, source, half)?));
        }
        (GpiocOp::ReadHilo { source }, CoprocRequest::Mrrc { .. }) => {
            let lo = sio_read(bus, ctx, source, Half::Lo)?;
            let hi = sio_read(bus, ctx, source, Half::Hi)?;
            return Ok(CoprocResponse::Pair { lo, hi });
        }
        (op, request) => unreachable!("GPIOC decoded {request:?} as {op:?}"),
    }
    Ok(CoprocResponse::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::coproc::{CPACR_ADDR, build_request};
    use crate::cpu::decode::decode;
    use crate::cpu::execute::{CpuError, execute_one};
    use crate::cpu::state::{CpuState, Registers};
    use crate::sio::Sio;
    use essiun_core::bus::MockBus;
    use proptest::prelude::*;

    const CODE: u32 = 0x2000_0000;
    const SIO_END: u32 = SIO_BASE + 0x100;

    // SIO register offsets by datasheet name (RP2350 §3.1.11), used by the
    // SDK-reference model below.
    const GPIO_IN: u32 = 0x004;
    const GPIO_HI_IN: u32 = 0x008;
    const GPIO_OUT: u32 = 0x010;
    const GPIO_HI_OUT: u32 = 0x014;
    const GPIO_OUT_SET: u32 = 0x018;
    const GPIO_HI_OUT_SET: u32 = 0x01C;
    const GPIO_OUT_CLR: u32 = 0x020;
    const GPIO_HI_OUT_CLR: u32 = 0x024;
    const GPIO_OUT_XOR: u32 = 0x028;
    const GPIO_HI_OUT_XOR: u32 = 0x02C;
    const GPIO_OE: u32 = 0x030;
    const GPIO_HI_OE: u32 = 0x034;
    const GPIO_OE_SET: u32 = 0x038;
    const GPIO_HI_OE_SET: u32 = 0x03C;
    const GPIO_OE_CLR: u32 = 0x040;
    const GPIO_HI_OE_CLR: u32 = 0x044;
    const GPIO_OE_XOR: u32 = 0x048;
    const GPIO_HI_OE_XOR: u32 = 0x04C;

    /// RAM for the instruction stream + CPACR + an `Sio` at 0xD000_0000,
    /// i.e. the slice of `SystemBus` GPIOC depends on.
    struct SioBus {
        ram: MockBus,
        cpacr: u32,
        sio: Option<Sio>,
    }

    impl SioBus {
        fn sio(&self) -> &Sio {
            self.sio.as_ref().unwrap()
        }
    }

    impl BusAccessor<()> for SioBus {
        fn read8(&mut self, ctx: &(), a: u32) -> Result<u8, BusError> {
            self.ram.read8(ctx, a)
        }
        fn read16(&mut self, ctx: &(), a: u32) -> Result<u16, BusError> {
            self.ram.read16(ctx, a)
        }
        fn read32(&mut self, ctx: &(), a: u32) -> Result<u32, BusError> {
            if a == CPACR_ADDR {
                return Ok(self.cpacr);
            }
            match &mut self.sio {
                Some(sio) if (SIO_BASE..SIO_END).contains(&a) => Ok(sio.read(0, a - SIO_BASE)),
                _ => self.ram.read32(ctx, a),
            }
        }
        fn write8(&mut self, ctx: &(), a: u32, v: u8) -> Result<(), BusError> {
            self.ram.write8(ctx, a, v)
        }
        fn write16(&mut self, ctx: &(), a: u32, v: u16) -> Result<(), BusError> {
            self.ram.write16(ctx, a, v)
        }
        fn write32(&mut self, ctx: &(), a: u32, v: u32) -> Result<(), BusError> {
            match &mut self.sio {
                Some(sio) if (SIO_BASE..SIO_END).contains(&a) => {
                    sio.write(0, a - SIO_BASE, v);
                    Ok(())
                }
                _ => self.ram.write32(ctx, a, v),
            }
        }
    }

    /// Initial GPIO state for a test: (out lo, out hi, oe lo, oe hi, in lo, in hi).
    type GpioInit = (u32, u32, u32, u32, u32, u32);

    fn sio_with(init: GpioInit) -> Sio {
        let mut sio = Sio::new();
        sio.gpio.set_out(init.0);
        sio.gpio_hi.set_out(init.1);
        sio.gpio.set_oe(init.2);
        sio.gpio_hi.set_oe(init.3);
        sio.gpio.set_input(init.4);
        sio.gpio_hi.set_input(init.5);
        sio
    }

    fn gpio_of(sio: &Sio) -> GpioInit {
        (
            sio.gpio.out(),
            sio.gpio_hi.out(),
            sio.gpio.oe(),
            sio.gpio_hi.oe(),
            sio.gpio.input(),
            sio.gpio_hi.input(),
        )
    }

    fn setup(hw: (u16, u16), init: GpioInit, cpacr: u32) -> (CpuState, SioBus) {
        let state = CpuState {
            reg: Registers {
                pc: CODE,
                sp_main: 0x2004_0000,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut ram = MockBus::new(CODE, 0x100);
        ram.load(CODE, &hw.0.to_le_bytes());
        ram.load(CODE + 2, &hw.1.to_le_bytes());
        let bus = SioBus {
            ram,
            cpacr,
            sio: Some(sio_with(init)),
        };
        (state, bus)
    }

    const CP0_FULL: u32 = 0b11;

    use GpiocOp as G;
    use Half::{Hi, Lo};
    use Target::{Oe as TOe, Out as TOut};
    use WriteOp::{Clr, Put, Set, Xor};

    /// Every function of pico-sdk `hardware/gpio_coproc.h`, with the
    /// encoding `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` produces for
    /// the header's asm template. Operand registers: writes use Rt = r1,
    /// Rt2 = r2 (the SDK's operand order is kept, e.g. the indexed forms
    /// put the mask in Rt and the index in Rt2); reads write r3 (and r4).
    #[rustfmt::skip]
    const SDK: &[(&str, u16, u16, GpiocOp)] = &[
        // mcr p0, #op, r1, c0, c{0,1,4,5}
        ("gpioc_lo_out_put", 0xEE00, 0x1010, G::Mask { target: TOut, half: Lo, op: Put }),
        ("gpioc_lo_out_xor", 0xEE20, 0x1010, G::Mask { target: TOut, half: Lo, op: Xor }),
        ("gpioc_lo_out_set", 0xEE40, 0x1010, G::Mask { target: TOut, half: Lo, op: Set }),
        ("gpioc_lo_out_clr", 0xEE60, 0x1010, G::Mask { target: TOut, half: Lo, op: Clr }),
        ("gpioc_hi_out_put", 0xEE00, 0x1011, G::Mask { target: TOut, half: Hi, op: Put }),
        ("gpioc_hi_out_xor", 0xEE20, 0x1011, G::Mask { target: TOut, half: Hi, op: Xor }),
        ("gpioc_hi_out_set", 0xEE40, 0x1011, G::Mask { target: TOut, half: Hi, op: Set }),
        ("gpioc_hi_out_clr", 0xEE60, 0x1011, G::Mask { target: TOut, half: Hi, op: Clr }),
        ("gpioc_lo_oe_put", 0xEE00, 0x1014, G::Mask { target: TOe, half: Lo, op: Put }),
        ("gpioc_lo_oe_xor", 0xEE20, 0x1014, G::Mask { target: TOe, half: Lo, op: Xor }),
        ("gpioc_lo_oe_set", 0xEE40, 0x1014, G::Mask { target: TOe, half: Lo, op: Set }),
        ("gpioc_lo_oe_clr", 0xEE60, 0x1014, G::Mask { target: TOe, half: Lo, op: Clr }),
        ("gpioc_hi_oe_put", 0xEE00, 0x1015, G::Mask { target: TOe, half: Hi, op: Put }),
        ("gpioc_hi_oe_xor", 0xEE20, 0x1015, G::Mask { target: TOe, half: Hi, op: Xor }),
        ("gpioc_hi_oe_set", 0xEE40, 0x1015, G::Mask { target: TOe, half: Hi, op: Set }),
        ("gpioc_hi_oe_clr", 0xEE60, 0x1015, G::Mask { target: TOe, half: Hi, op: Clr }),
        // mcrr p0, #op, r1, r2, c{0,4}
        ("gpioc_hilo_out_put", 0xEC42, 0x1000, G::Hilo { target: TOut, op: Put }),
        ("gpioc_hilo_out_xor", 0xEC42, 0x1010, G::Hilo { target: TOut, op: Xor }),
        ("gpioc_hilo_out_set", 0xEC42, 0x1020, G::Hilo { target: TOut, op: Set }),
        ("gpioc_hilo_out_clr", 0xEC42, 0x1030, G::Hilo { target: TOut, op: Clr }),
        ("gpioc_hilo_oe_put", 0xEC42, 0x1004, G::Hilo { target: TOe, op: Put }),
        ("gpioc_hilo_oe_xor", 0xEC42, 0x1014, G::Hilo { target: TOe, op: Xor }),
        ("gpioc_hilo_oe_set", 0xEC42, 0x1024, G::Hilo { target: TOe, op: Set }),
        ("gpioc_hilo_oe_clr", 0xEC42, 0x1034, G::Hilo { target: TOe, op: Clr }),
        // single bit
        ("gpioc_bit_out_put", 0xEC42, 0x1040, G::BitCond { target: TOut, op: Put }),
        ("gpioc_bit_out_xor", 0xEEA0, 0x1010, G::Bit { target: TOut, op: Xor }),
        ("gpioc_bit_out_set", 0xEEC0, 0x1010, G::Bit { target: TOut, op: Set }),
        ("gpioc_bit_out_clr", 0xEEE0, 0x1010, G::Bit { target: TOut, op: Clr }),
        ("gpioc_bit_out_xor2", 0xEC42, 0x1050, G::BitCond { target: TOut, op: Xor }),
        ("gpioc_bit_out_set2", 0xEC42, 0x1060, G::BitCond { target: TOut, op: Set }),
        ("gpioc_bit_out_clr2", 0xEC42, 0x1070, G::BitCond { target: TOut, op: Clr }),
        ("gpioc_bit_oe_put", 0xEC42, 0x1044, G::BitCond { target: TOe, op: Put }),
        ("gpioc_bit_oe_xor", 0xEEA0, 0x1014, G::Bit { target: TOe, op: Xor }),
        ("gpioc_bit_oe_set", 0xEEC0, 0x1014, G::Bit { target: TOe, op: Set }),
        ("gpioc_bit_oe_clr", 0xEEE0, 0x1014, G::Bit { target: TOe, op: Clr }),
        ("gpioc_bit_oe_xor2", 0xEC42, 0x1054, G::BitCond { target: TOe, op: Xor }),
        ("gpioc_bit_oe_set2", 0xEC42, 0x1064, G::BitCond { target: TOe, op: Set }),
        ("gpioc_bit_oe_clr2", 0xEC42, 0x1074, G::BitCond { target: TOe, op: Clr }),
        // indexed: mcrr p0, #op, r1 (mask), r2 (index), c{0,4}
        ("gpioc_index_out_put", 0xEC42, 0x1080, G::Index { target: TOut, op: Put }),
        ("gpioc_index_out_xor", 0xEC42, 0x1090, G::Index { target: TOut, op: Xor }),
        ("gpioc_index_out_set", 0xEC42, 0x10A0, G::Index { target: TOut, op: Set }),
        ("gpioc_index_out_clr", 0xEC42, 0x10B0, G::Index { target: TOut, op: Clr }),
        ("gpioc_index_oe_put", 0xEC42, 0x1084, G::Index { target: TOe, op: Put }),
        ("gpioc_index_oe_xor", 0xEC42, 0x1094, G::Index { target: TOe, op: Xor }),
        ("gpioc_index_oe_set", 0xEC42, 0x10A4, G::Index { target: TOe, op: Set }),
        ("gpioc_index_oe_clr", 0xEC42, 0x10B4, G::Index { target: TOe, op: Clr }),
        // reads: mrc p0, #0, r3, c0, c{0,1,4,5,8,9} / mrrc p0, #0, r3, r4, c{0,4,8}
        ("gpioc_lo_out_get", 0xEE10, 0x3010, G::Read { source: Source::Out, half: Lo }),
        ("gpioc_hi_out_get", 0xEE10, 0x3011, G::Read { source: Source::Out, half: Hi }),
        ("gpioc_lo_oe_get", 0xEE10, 0x3014, G::Read { source: Source::Oe, half: Lo }),
        ("gpioc_hi_oe_get", 0xEE10, 0x3015, G::Read { source: Source::Oe, half: Hi }),
        ("gpioc_lo_in_get", 0xEE10, 0x3018, G::Read { source: Source::In, half: Lo }),
        ("gpioc_hi_in_get", 0xEE10, 0x3019, G::Read { source: Source::In, half: Hi }),
        ("gpioc_hilo_out_get", 0xEC54, 0x3000, G::ReadHilo { source: Source::Out }),
        ("gpioc_hilo_oe_get", 0xEC54, 0x3004, G::ReadHilo { source: Source::Oe }),
        ("gpioc_hilo_in_get", 0xEC54, 0x3008, G::ReadHilo { source: Source::In }),
    ];

    /// CP0 encodings the coprocessor rejects (assembler-produced).
    #[rustfmt::skip]
    const RESERVED: &[(&str, u16, u16)] = &[
        ("mcr p0, #4, r1, c0, c0", 0xEE80, 0x1010),
        ("mcr p0, #0, r1, c0, c2", 0xEE00, 0x1012),
        ("mcr p0, #0, r1, c1, c0", 0xEE01, 0x1010),
        ("mcr p0, #0, r1, c0, c0, #1", 0xEE00, 0x1030),
        ("mrc p0, #1, r3, c0, c0", 0xEE30, 0x3010),
        ("mrc p0, #0, r3, c0, c2", 0xEE10, 0x3012),
        ("mrrc p0, #1, r3, r4, c0", 0xEC54, 0x3010),
        ("mrrc p0, #0, r3, r4, c1", 0xEC54, 0x3001),
        ("mcrr p0, #12, r1, r2, c0", 0xEC42, 0x10C0),
        ("mcrr p0, #0, r1, r2, c1", 0xEC42, 0x1001),
        ("cdp p0, #0, c0, c0, c0, #0", 0xEE00, 0x0000),
        ("mcr2 p0, #0, r1, c0, c0", 0xFE00, 0x1010),
        ("mrc2 p0, #0, r3, c0, c0", 0xFE10, 0x3010),
        ("mcrr2 p0, #0, r1, r2, c0", 0xFC42, 0x1000),
        ("mrrc2 p0, #0, r3, r4, c0", 0xFC54, 0x3000),
    ];

    fn request_of(hw1: u16, hw2: u16) -> (u8, CoprocRequest) {
        let insn = decode(hw1, Some(hw2)).unwrap();
        build_request(&CpuState::default(), &insn)
    }

    // ----- encoding --------------------------------------------------

    #[test]
    fn sdk_encodings_decode_to_their_operation() {
        for &(name, hw1, hw2, op) in SDK {
            let (cp, req) = request_of(hw1, hw2);
            assert_eq!(cp, 0, "{name}");
            assert_eq!(GpiocOp::decode(&req), Some(op), "{name}");
        }
    }

    #[test]
    fn sdk_table_is_one_to_one() {
        // 55 SDK functions, 55 distinct operations and encodings.
        assert_eq!(SDK.len(), 55);
        for (i, a) in SDK.iter().enumerate() {
            for b in &SDK[i + 1..] {
                assert_ne!(a.3, b.3, "{} vs {}", a.0, b.0);
                assert_ne!((a.1, a.2), (b.1, b.2), "{} vs {}", a.0, b.0);
            }
        }
    }

    #[test]
    fn reserved_encodings_do_not_decode() {
        for &(asm, hw1, hw2) in RESERVED {
            let (cp, req) = request_of(hw1, hw2);
            assert_eq!(cp, 0, "{asm}");
            assert_eq!(GpiocOp::decode(&req), None, "{asm}");
        }
    }

    /// Exhaustive over the whole CP0 transfer / CDP field space: exactly
    /// the SDK operations decode, each from exactly one field tuple (the
    /// one in the SDK table); everything else is UNDEFINED.
    #[test]
    fn only_sdk_encodings_decode_in_the_whole_cp0_space() {
        let mut accepted = Vec::new();
        for two in [false, true] {
            for opc1 in 0u8..16 {
                for crm in 0u8..16 {
                    let mut reqs = vec![
                        CoprocRequest::Mcrr {
                            two,
                            opc1,
                            crm,
                            lo: 0,
                            hi: 0,
                        },
                        CoprocRequest::Mrrc { two, opc1, crm },
                    ];
                    for crn in 0u8..16 {
                        for opc2 in 0u8..8 {
                            if opc1 < 8 {
                                reqs.push(CoprocRequest::Mcr {
                                    two,
                                    opc1,
                                    crn,
                                    crm,
                                    opc2,
                                    value: 0,
                                });
                                reqs.push(CoprocRequest::Mrc {
                                    two,
                                    opc1,
                                    crn,
                                    crm,
                                    opc2,
                                });
                            }
                            for crd in 0u8..16 {
                                reqs.push(CoprocRequest::Cdp {
                                    two,
                                    opc1,
                                    crd,
                                    crn,
                                    crm,
                                    opc2,
                                });
                            }
                        }
                    }
                    for req in reqs {
                        if let Some(op) = GpiocOp::decode(&req) {
                            accepted.push((op, req));
                        }
                    }
                }
            }
        }
        assert_eq!(accepted.len(), SDK.len());
        for (op, req) in accepted {
            let &(name, hw1, hw2, _) = SDK.iter().find(|e| e.3 == op).expect("op in SDK table");
            assert_eq!(request_of(hw1, hw2).1, req, "{name}");
        }
    }

    /// Reference encoder (from the table in the module docs) for the
    /// round-trip proptest: `op` with core registers `rt` / `rt2`.
    fn encode(op: GpiocOp, rt: u16, rt2: u16) -> (u16, u16) {
        let opbits = |op: WriteOp| match op {
            Put => 0u16,
            Xor => 1,
            Set => 2,
            Clr => 3,
        };
        let crm_t = |t: Target| match t {
            TOut => 0u16,
            TOe => 4,
        };
        let crm_s = |s: Source| match s {
            Source::Out => 0u16,
            Source::Oe => 4,
            Source::In => 8,
        };
        let h = |half: Half| (half == Hi) as u16;
        let mcr = |opc1: u16, crm: u16| (0xEE00 | opc1 << 5, rt << 12 | 0x10 | crm);
        let mcrr = |opc1: u16, crm: u16| (0xEC40 | rt2, rt << 12 | opc1 << 4 | crm);
        match op {
            G::Mask { target, half, op } => mcr(opbits(op), crm_t(target) + h(half)),
            G::Bit { target, op } => mcr(4 + opbits(op), crm_t(target)),
            G::Hilo { target, op } => mcrr(opbits(op), crm_t(target)),
            G::BitCond { target, op } => mcrr(4 + opbits(op), crm_t(target)),
            G::Index { target, op } => mcrr(8 + opbits(op), crm_t(target)),
            G::Read { source, half } => (0xEE10, rt << 12 | 0x10 | (crm_s(source) + h(half))),
            G::ReadHilo { source } => (0xEC50 | rt2, rt << 12 | crm_s(source)),
        }
    }

    proptest! {
        /// op → encoding → decode is the identity for every SDK operation
        /// and any operand registers.
        #[test]
        fn encode_decode_round_trips(i in 0..SDK.len(), rt in 0u16..15, rt2 in 0u16..15) {
            let op = SDK[i].3;
            let (hw1, hw2) = encode(op, rt, rt2);
            let (cp, req) = request_of(hw1, hw2);
            prop_assert_eq!(cp, 0);
            prop_assert_eq!(GpiocOp::decode(&req), Some(op));
        }

        /// decode → encoding is the identity on any accepted CP0 word
        /// (no reserved encoding aliases onto a valid operation).
        #[test]
        fn accepted_cp0_words_re_encode_exactly(hw1_lo in 0u16..0x1000, top in 0u16..2, hw2 in any::<u16>()) {
            // 111T 11xx xxxx xxxx with coproc forced to 0.
            let hw1 = 0xEC00 | top << 12 | (hw1_lo & 0x3FF);
            let hw2 = hw2 & 0xF0FF;
            let Ok(insn) = decode(hw1, Some(hw2)) else { return Ok(()) };
            if !matches!(
                insn,
                crate::cpu::decode::DecodedInsn::Mcr { .. }
                    | crate::cpu::decode::DecodedInsn::Mrc { .. }
                    | crate::cpu::decode::DecodedInsn::Mcrr { .. }
                    | crate::cpu::decode::DecodedInsn::Mrrc { .. }
                    | crate::cpu::decode::DecodedInsn::Cdp { .. }
            ) {
                return Ok(());
            }
            let (_, req) = build_request(&CpuState::default(), &insn);
            if let Some(op) = GpiocOp::decode(&req) {
                let rt = hw2 >> 12;
                let rt2 = hw1 & 0xF;
                prop_assert_eq!(encode(op, rt, rt2), (hw1, hw2));
            }
        }
    }

    // ----- semantics: SDK "Equivalent to" reference -------------------

    /// The SIO access sequence pico-sdk documents for each function
    /// ("Equivalent to ..."), applied to `sio`. Returns what the read
    /// functions return (r3, r4).
    fn sdk_reference(name: &str, r1: u32, r2: u32, sio: &mut Sio) -> (Option<u32>, Option<u32>) {
        let w = |sio: &mut Sio, off: u32, v: u32| {
            sio.write(0, off, v);
        };
        // (lo, hi) register pair per 64-bit helper.
        let hilo = |sio: &mut Sio, regs: (u32, u32), x: u64| {
            sio.write(0, regs.0, x as u32);
            sio.write(0, regs.1, (x >> 32) as u32);
        };
        let out_put = (GPIO_OUT, GPIO_HI_OUT);
        let out_xor = (GPIO_OUT_XOR, GPIO_HI_OUT_XOR);
        let out_set = (GPIO_OUT_SET, GPIO_HI_OUT_SET);
        let out_clr = (GPIO_OUT_CLR, GPIO_HI_OUT_CLR);
        let oe_put = (GPIO_OE, GPIO_HI_OE);
        let oe_xor = (GPIO_OE_XOR, GPIO_HI_OE_XOR);
        let oe_set = (GPIO_OE_SET, GPIO_HI_OE_SET);
        let oe_clr = (GPIO_OE_CLR, GPIO_HI_OE_CLR);
        let pair = |x: u32, y: u32| (x as u64) | (y as u64) << 32;
        let bit = |pin: u32| 1u64 << pin;
        let cond = |pin: u32, val: u32| (val as u64) << pin;
        let index = |sio: &mut Sio, regs: (u32, u32), idx: u32, v: u32| {
            w(sio, if idx == 0 { regs.0 } else { regs.1 }, v)
        };
        let read = |sio: &mut Sio, off: u32| Some(sio.read(0, off));
        match name {
            "gpioc_lo_out_put" => w(sio, GPIO_OUT, r1),
            "gpioc_lo_out_xor" => w(sio, GPIO_OUT_XOR, r1),
            "gpioc_lo_out_set" => w(sio, GPIO_OUT_SET, r1),
            "gpioc_lo_out_clr" => w(sio, GPIO_OUT_CLR, r1),
            "gpioc_hi_out_put" => w(sio, GPIO_HI_OUT, r1),
            "gpioc_hi_out_xor" => w(sio, GPIO_HI_OUT_XOR, r1),
            "gpioc_hi_out_set" => w(sio, GPIO_HI_OUT_SET, r1),
            "gpioc_hi_out_clr" => w(sio, GPIO_HI_OUT_CLR, r1),
            "gpioc_lo_oe_put" => w(sio, GPIO_OE, r1),
            "gpioc_lo_oe_xor" => w(sio, GPIO_OE_XOR, r1),
            "gpioc_lo_oe_set" => w(sio, GPIO_OE_SET, r1),
            "gpioc_lo_oe_clr" => w(sio, GPIO_OE_CLR, r1),
            "gpioc_hi_oe_put" => w(sio, GPIO_HI_OE, r1),
            "gpioc_hi_oe_xor" => w(sio, GPIO_HI_OE_XOR, r1),
            "gpioc_hi_oe_set" => w(sio, GPIO_HI_OE_SET, r1),
            "gpioc_hi_oe_clr" => w(sio, GPIO_HI_OE_CLR, r1),
            "gpioc_hilo_out_put" => hilo(sio, out_put, pair(r1, r2)),
            "gpioc_hilo_out_xor" => hilo(sio, out_xor, pair(r1, r2)),
            "gpioc_hilo_out_set" => hilo(sio, out_set, pair(r1, r2)),
            "gpioc_hilo_out_clr" => hilo(sio, out_clr, pair(r1, r2)),
            "gpioc_hilo_oe_put" => hilo(sio, oe_put, pair(r1, r2)),
            "gpioc_hilo_oe_xor" => hilo(sio, oe_xor, pair(r1, r2)),
            "gpioc_hilo_oe_set" => hilo(sio, oe_set, pair(r1, r2)),
            "gpioc_hilo_oe_clr" => hilo(sio, oe_clr, pair(r1, r2)),
            "gpioc_bit_out_put" if r2 != 0 => hilo(sio, out_set, bit(r1)),
            "gpioc_bit_out_put" => hilo(sio, out_clr, bit(r1)),
            "gpioc_bit_out_xor" => hilo(sio, out_xor, bit(r1)),
            "gpioc_bit_out_set" => hilo(sio, out_set, bit(r1)),
            "gpioc_bit_out_clr" => hilo(sio, out_clr, bit(r1)),
            "gpioc_bit_out_xor2" => hilo(sio, out_xor, cond(r1, r2)),
            "gpioc_bit_out_set2" => hilo(sio, out_set, cond(r1, r2)),
            "gpioc_bit_out_clr2" => hilo(sio, out_clr, cond(r1, r2)),
            "gpioc_bit_oe_put" if r2 != 0 => hilo(sio, oe_set, bit(r1)),
            "gpioc_bit_oe_put" => hilo(sio, oe_clr, bit(r1)),
            "gpioc_bit_oe_xor" => hilo(sio, oe_xor, bit(r1)),
            "gpioc_bit_oe_set" => hilo(sio, oe_set, bit(r1)),
            "gpioc_bit_oe_clr" => hilo(sio, oe_clr, bit(r1)),
            "gpioc_bit_oe_xor2" => hilo(sio, oe_xor, cond(r1, r2)),
            "gpioc_bit_oe_set2" => hilo(sio, oe_set, cond(r1, r2)),
            "gpioc_bit_oe_clr2" => hilo(sio, oe_clr, cond(r1, r2)),
            "gpioc_index_out_put" => index(sio, out_put, r2, r1),
            "gpioc_index_out_xor" => index(sio, out_xor, r2, r1),
            "gpioc_index_out_set" => index(sio, out_set, r2, r1),
            "gpioc_index_out_clr" => index(sio, out_clr, r2, r1),
            "gpioc_index_oe_put" => index(sio, oe_put, r2, r1),
            "gpioc_index_oe_xor" => index(sio, oe_xor, r2, r1),
            "gpioc_index_oe_set" => index(sio, oe_set, r2, r1),
            "gpioc_index_oe_clr" => index(sio, oe_clr, r2, r1),
            "gpioc_lo_out_get" => return (read(sio, GPIO_OUT), None),
            "gpioc_hi_out_get" => return (read(sio, GPIO_HI_OUT), None),
            "gpioc_lo_oe_get" => return (read(sio, GPIO_OE), None),
            "gpioc_hi_oe_get" => return (read(sio, GPIO_HI_OE), None),
            "gpioc_lo_in_get" => return (read(sio, GPIO_IN), None),
            "gpioc_hi_in_get" => return (read(sio, GPIO_HI_IN), None),
            "gpioc_hilo_out_get" => return (read(sio, GPIO_OUT), read(sio, GPIO_HI_OUT)),
            "gpioc_hilo_oe_get" => return (read(sio, GPIO_OE), read(sio, GPIO_HI_OE)),
            "gpioc_hilo_in_get" => return (read(sio, GPIO_IN), read(sio, GPIO_HI_IN)),
            _ => unreachable!("{name}"),
        }
        (None, None)
    }

    /// Operand domain the SDK defines for a function: pins 0..=63, bool
    /// values, register index 0/1; masks are unconstrained.
    fn sdk_operands(name: &str, a: u32, b: u32) -> (u32, u32) {
        if name.starts_with("gpioc_bit_") {
            (a & 63, b & 1)
        } else if name.starts_with("gpioc_index_") {
            (a, b & 1)
        } else {
            (a, b)
        }
    }

    fn run_sdk(i: usize, init: GpioInit, a: u32, b: u32) -> (CpuState, SioBus) {
        let (name, hw1, hw2, _) = SDK[i];
        let (r1, r2) = sdk_operands(name, a, b);
        let (mut state, mut bus) = setup((hw1, hw2), init, CP0_FULL);
        state.r[1] = r1;
        state.r[2] = r2;
        state.r[3] = 0x3333_3333;
        state.r[4] = 0x4444_4444;
        execute_one(&mut state, &mut bus, &()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        (state, bus)
    }

    fn arb_init() -> impl Strategy<Value = GpioInit> {
        (
            any::<u32>(),
            any::<u32>(),
            any::<u32>(),
            any::<u32>(),
            any::<u32>(),
            any::<u32>(),
        )
    }

    proptest! {
        /// Every SDK function executed as a real instruction leaves SIO in
        /// the same state (and returns the same value) as the SIO register
        /// sequence the SDK documents as its equivalent.
        #[test]
        fn gpioc_matches_sdk_equivalent_sio_sequence(
            i in 0..SDK.len(),
            init in arb_init(),
            a in any::<u32>(),
            b in any::<u32>(),
        ) {
            let name = SDK[i].0;
            let (state, bus) = run_sdk(i, init, a, b);
            let (r1, r2) = sdk_operands(name, a, b);
            let mut reference = sio_with(init);
            let (want_r3, want_r4) = sdk_reference(name, r1, r2, &mut reference);
            prop_assert_eq!(gpio_of(bus.sio()), gpio_of(&reference), "{}", name);
            prop_assert_eq!(state.r[3], want_r3.unwrap_or(0x3333_3333), "{}", name);
            prop_assert_eq!(state.r[4], want_r4.unwrap_or(0x4444_4444), "{}", name);
            prop_assert_eq!((state.r[1], state.r[2]), (r1, r2), "{}", name);
            prop_assert_eq!(state.pc, CODE + 4);
        }
    }

    fn sdk(name: &str) -> usize {
        SDK.iter().position(|e| e.0 == name).unwrap()
    }

    #[test]
    fn in_reads_sample_pad_input_not_the_out_latch() {
        let init = (
            0x1111_1111,
            0x2222_2222,
            0xFFFF_FFFF,
            0xFFFF_FFFF,
            0xA5A5_5A5A,
            0x0000_C3C3,
        );
        let (state, _) = run_sdk(sdk("gpioc_lo_in_get"), init, 0, 0);
        assert_eq!(state.r[3], 0xA5A5_5A5A);
        let (state, _) = run_sdk(sdk("gpioc_hi_in_get"), init, 0, 0);
        assert_eq!(state.r[3], 0x0000_C3C3);
        let (state, _) = run_sdk(sdk("gpioc_hilo_in_get"), init, 0, 0);
        assert_eq!((state.r[3], state.r[4]), (0xA5A5_5A5A, 0x0000_C3C3));
    }

    #[test]
    fn hilo_write_updates_both_halves_in_one_instruction() {
        let (_, bus) = run_sdk(
            sdk("gpioc_hilo_out_put"),
            (0, 0, 0, 0, 0, 0),
            0xDEAD_BEEF,
            0x0000_FFFF,
        );
        assert_eq!(
            (bus.sio().gpio.out(), bus.sio().gpio_hi.out()),
            (0xDEAD_BEEF, 0xFFFF)
        );
        let (_, bus) = run_sdk(sdk("gpioc_hilo_oe_clr"), (0, 0, !0, !0, 0, 0), 0x0F, 0xF0);
        assert_eq!(
            (bus.sio().gpio.oe(), bus.sio().gpio_hi.oe()),
            (!0x0F, !0xF0)
        );
    }

    #[test]
    fn single_bit_forms_reach_the_hi_bank() {
        let (_, bus) = run_sdk(sdk("gpioc_bit_out_set"), (0, 0, 0, 0, 0, 0), 33, 0);
        assert_eq!((bus.sio().gpio.out(), bus.sio().gpio_hi.out()), (0, 0b10));
        let (_, bus) = run_sdk(sdk("gpioc_bit_oe_put"), (0, 0, 0, 0, 0, 0), 47, 1);
        assert_eq!(bus.sio().gpio_hi.oe(), 1 << 15);
        let (_, bus) = run_sdk(sdk("gpioc_bit_out_put"), (!0, !0, 0, 0, 0, 0), 0, 0);
        assert_eq!(bus.sio().gpio.out(), !1);
    }

    #[test]
    fn conditional_bit_forms_are_no_ops_when_value_is_zero() {
        let init = (0x00FF_00FF, 0x0F0F, 0x1234_5678, 0x9ABC, 0, 0);
        for name in [
            "gpioc_bit_out_xor2",
            "gpioc_bit_out_set2",
            "gpioc_bit_out_clr2",
            "gpioc_bit_oe_xor2",
            "gpioc_bit_oe_set2",
            "gpioc_bit_oe_clr2",
        ] {
            for pin in [0, 7, 31, 32, 40, 63] {
                let (_, bus) = run_sdk(sdk(name), init, pin, 0);
                assert_eq!(gpio_of(bus.sio()), init, "{name} pin {pin}");
            }
        }
    }

    /// Inputs the SDK leaves undefined use the documented modelling
    /// choices: pin[5:0], value[0], index[0].
    #[test]
    fn out_of_domain_operands_use_the_low_bits() {
        let zero = (0, 0, 0, 0, 0, 0);
        let run_raw = |name: &str, r1: u32, r2: u32| {
            let (_, hw1, hw2, _) = SDK[sdk(name)];
            let (mut state, mut bus) = setup((hw1, hw2), zero, CP0_FULL);
            state.r[1] = r1;
            state.r[2] = r2;
            execute_one(&mut state, &mut bus, &()).unwrap();
            gpio_of(bus.sio())
        };
        // pin 64 + 2 → pin 2; pin 0xFFFF_FFE1 → pin 33.
        assert_eq!(run_raw("gpioc_bit_out_set", 66, 0).0, 1 << 2);
        assert_eq!(run_raw("gpioc_bit_out_set", 0xFFFF_FFE1, 0).1, 1 << 1);
        // value 2 (bit 0 clear) → no-op / clear; value 3 → set.
        assert_eq!(run_raw("gpioc_bit_out_set2", 5, 2).0, 0);
        assert_eq!(run_raw("gpioc_bit_out_put", 5, 3).0, 1 << 5);
        // index 2 → lo, index 3 → hi.
        assert_eq!(run_raw("gpioc_index_out_put", 0xABCD, 2).0, 0xABCD);
        assert_eq!(run_raw("gpioc_index_out_put", 0xABCD, 3).1, 0xABCD);
    }

    #[test]
    fn mrc_apsr_nzcv_takes_the_top_nibble_of_gpio_in() {
        // mrc p0, #0, APSR_nzcv, c0, c8
        let init = (0, 0, 0, 0, 0xA000_0000, 0);
        let (mut state, mut bus) = setup((0xEE10, 0xF018), init, CP0_FULL);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(
            (state.apsr.n, state.apsr.z, state.apsr.c, state.apsr.v),
            (true, false, true, false)
        );
        assert_eq!(state.pc, CODE + 4);
    }

    #[test]
    fn reserved_encodings_are_undefined_and_have_no_effect() {
        let init = (0x1234, 0x5678, 0x9ABC, 0xDEF0, 0x1357, 0x2468);
        for &(asm, hw1, hw2) in RESERVED {
            let (mut state, mut bus) = setup((hw1, hw2), init, CP0_FULL);
            state.r[1] = 0xFFFF_FFFF;
            state.r[2] = 1;
            state.r[3] = 0x3333_3333;
            state.r[4] = 0x4444_4444;
            let err = execute_one(&mut state, &mut bus, &()).unwrap_err();
            assert_eq!(
                err,
                CpuError::UndefinedInstruction { halfword: hw1 },
                "{asm}"
            );
            assert_eq!(gpio_of(bus.sio()), init, "{asm}");
            assert_eq!(
                (state.r[3], state.r[4]),
                (0x3333_3333, 0x4444_4444),
                "{asm}"
            );
            assert_eq!(state.pc, CODE, "{asm}: faulting insn must not retire");
        }
    }

    #[test]
    fn cpacr_gate_precedes_gpioc() {
        // CP0 disabled: NOCP even for a reserved encoding, SIO untouched.
        let init = (0x1234, 0, 0, 0, 0, 0);
        for (hw1, hw2) in [(0xEE00, 0x1010), (0xEE80, 0x1010)] {
            let (mut state, mut bus) = setup((hw1, hw2), init, 0);
            state.r[1] = 0;
            let err = execute_one(&mut state, &mut bus, &()).unwrap_err();
            assert_eq!(err, CpuError::NoCoprocessor);
            assert_eq!(gpio_of(bus.sio()), init);
        }
    }

    #[test]
    fn bus_without_sio_reports_a_bus_error() {
        let (mut state, mut bus) = setup((0xEE10, 0x3010), (0, 0, 0, 0, 0, 0), CP0_FULL);
        bus.sio = None;
        state.r[3] = 0x3333_3333;
        let err = execute_one(&mut state, &mut bus, &()).unwrap_err();
        assert!(matches!(err, CpuError::BusError(_)), "{err:?}");
        assert_eq!(state.r[3], 0x3333_3333);
        assert_eq!(state.pc, CODE);
    }
}
