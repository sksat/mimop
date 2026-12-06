//! Cortex-M4 r0p1 system control registers (DDI 0403E B3.2, PM0214).
//! Exception delivery, NVIC, STIR, MPU and debug registers are absent:
//! accesses to those addresses fault instead of pretending that interrupts work.
//! Implemented registers are word only, except SHPR1–3 and CFSR lanes. A request to
//! pend an exception is reported to the system as an unsupported halt.
use essiun_core::bus::BusError;
use essiun_cortex_m::mainline::exception::LazyFpContext;
use essiun_cortex_m::v6m::systick::{self, SysTick};

const BASE: u32 = 0xe000_e000;
#[derive(Debug)]
/// Implemented Cortex-M4 system control registers.
pub struct Scs {
    vtor: u32,
    prigroup: u32,
    scr: u32,
    ccr: u32,
    shpr: [u32; 3],
    shcsr: u32,
    cfsr: u32,
    hfsr: u32,
    dfsr: u32,
    mmfar: u32,
    bfar: u32,
    cpacr: u32,
    fpccr: u32,
    fpcar: u32,
    fpdscr: u32,
    pend: bool,
    reset_request: bool,
    systick: SysTick,
}
impl Scs {
    /// Create reset system control state.
    pub fn new() -> Self {
        Self {
            vtor: 0,
            prigroup: 0,
            scr: 0,
            ccr: 0x200,
            shpr: [0; 3],
            shcsr: 0,
            cfsr: 0,
            hfsr: 0,
            dfsr: 0,
            mmfar: 0,
            bfar: 0,
            cpacr: 0,
            fpccr: 0xc000_0000,
            fpcar: 0,
            fpdscr: 0,
            pend: false,
            reset_request: false,
            systick: SysTick::new(8),
        }
    }
    /// Reset the lazy timer at the current virtual tick.
    pub(crate) fn reset_at(&mut self, now: u64) {
        *self = Self::new();
        self.systick.advance(now);
    }
    /// Next SysTick transition that would require exception delivery.
    pub(crate) fn systick_deadline(&self) -> u64 {
        if self.systick.tickint() {
            self.systick.next_fire()
        } else {
            systick::NEVER
        }
    }
    /// Whether a TICKINT transition is due by `now`. Pure on purpose: the live
    /// counter is advanced only by CPU accesses, which both execution loops
    /// make at the same ticks, so the per-step check cannot shift its base
    /// relative to the batched loop.
    pub(crate) fn systick_exception_due(&self, now: u64) -> bool {
        self.systick_deadline() <= now
    }
    /// Side-effect-free timer view at a virtual tick.
    pub(crate) fn systick_at(&self, now: u64) -> SysTick {
        self.systick.view_at(now).0
    }
    /// Read a SysTick register at the CPU access tick.
    pub(crate) fn read_at(&mut self, address: u32, now: u64) -> Result<u32, BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.advance(now);
            return Ok(if offset == systick::SYST_CALIB {
                12500
            } else {
                self.systick.read(offset)
            });
        }
        self.read(address)
    }
    /// Write a SysTick register at the CPU access tick.
    pub(crate) fn write_at(&mut self, address: u32, value: u32, now: u64) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.write_on_tick(offset, value, now);
            return Ok(());
        }
        self.write(address, value)
    }
    /// Consume an unsupported exception pend request.
    pub fn take_pend(&mut self) -> bool {
        std::mem::take(&mut self.pend)
    }
    /// Consume a system reset request.
    pub fn take_reset_request(&mut self) -> bool {
        std::mem::take(&mut self.reset_request)
    }
    /// Read a word system register.
    pub fn read(&self, address: u32) -> Result<u32, BusError> {
        let offset = address.wrapping_sub(BASE);
        let v = match offset {
            0x010..=0x01c if offset & 3 == 0 => {
                // RM0383 §10.1.1: TENMS = 12500 at the 12.5 MHz HCLK/8 maximum.
                if offset == systick::SYST_CALIB {
                    12500
                } else {
                    self.systick.peek(offset)
                }
            }
            0x004 => 2, // ICTR: 86 external IRQs occupy three groups.
            0xd00 => 0x410f_c241,
            0xd04 => 0,
            0xd08 => self.vtor,
            0xd0c => 0xfa05_0000 | self.prigroup,
            0xd10 => self.scr,
            0xd14 => self.ccr,
            0xd18..=0xd20 if offset & 3 == 0 => self.shpr[((offset - 0xd18) / 4) as usize],
            0xd24 => self.shcsr,
            0xd28 => self.cfsr,
            0xd2c => self.hfsr,
            0xd30 => self.dfsr,
            0xd34 => self.mmfar,
            0xd38 => self.bfar,
            0xd3c => 0,
            0xd88 => self.cpacr,
            0xd40 => 0x0000_0030,
            0xd44 => 0x0000_0200,
            0xd48 => 0x0010_0000,
            0xd4c => 0,
            0xd50 => 0x0010_0030,
            0xd54 => 0,
            0xd58 => 0x0100_0000,
            0xd5c => 0,
            0xd60 => 0x0110_1110,
            0xd64 => 0x0211_2000,
            0xd68 => 0x2123_2231,
            0xd6c => 0x0111_1131,
            0xd70 => 0x0131_0132,
            0xf40 => 0x1011_0021,
            0xf44 => 0x1100_0011,
            0x008 => 0, // ACTLR
            0xf34 => self.fpccr,
            0xf38 => self.fpcar,
            0xf3c => self.fpdscr,
            _ => return Err(BusError::Unmapped { address }),
        };
        Ok(v)
    }
    /// Write a word system register.
    pub fn write(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        match offset {
            0xd04 => self.pend |= value & ((1 << 28) | (1 << 26) | (1 << 31)) != 0,
            0xd08 => self.vtor = value & 0x3fff_ff80,
            0xd0c => {
                if value >> 16 == 0x05fa {
                    self.prigroup = value & 0x700;
                    self.reset_request |= value & (1 << 2) != 0;
                }
            }
            0xd10 => self.scr = value & 0x16,
            0xd14 => self.ccr = value & 0x31b,
            0xd18..=0xd20 if offset & 3 == 0 => {
                self.shpr[((offset - 0xd18) / 4) as usize] = value
                    & match offset {
                        0xd18 => 0x00f0_f0f0,
                        0xd1c => 0xf000_0000,
                        _ => 0xf0f0_0000,
                    }
            }
            0xd24 => self.shcsr = value & 0x0007_0000,
            0xd28 => self.cfsr &= !value,
            0xd2c => self.hfsr &= !value,
            0xd30 => self.dfsr &= !value,
            0xd34 => self.mmfar = value,
            0xd38 => self.bfar = value,
            0xd3c | 0x008 => {}
            0xd88 => self.cpacr = value & 0x00f0_0000,
            0xf34 => self.fpccr = value & 0xc000_017b,
            0xf38 => self.fpcar = value & !7,
            0xf3c => self.fpdscr = value & 0x07c0_0000,
            _ => {
                self.read(address)?;
                return Ok(());
            }
        }
        Ok(())
    }
    /// Read a supported sub-register lane.
    pub fn read_lane(&self, address: u32, bytes: u32) -> Result<u32, BusError> {
        let base = address & !3;
        if !((0xe000_ed18..0xe000_ed24).contains(&base) || base == 0xe000_ed28)
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        Ok((self.read(base)? >> ((address & 3) * 8)) & (u32::MAX >> (32 - bytes * 8)))
    }
    /// Write a supported sub-register lane.
    pub fn write_lane(&mut self, address: u32, bytes: u32, value: u32) -> Result<(), BusError> {
        let base = address & !3;
        if !((0xe000_ed18..0xe000_ed24).contains(&base) || base == 0xe000_ed28)
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - bytes * 8)) << shift;
        if base == 0xe000_ed28 {
            self.write(base, (value << shift) & mask)
        } else {
            self.write(base, (self.read(base)? & !mask) | ((value << shift) & mask))
        }
    }
}
impl Default for Scs {
    fn default() -> Self {
        Self::new()
    }
}
impl LazyFpContext for Scs {
    fn lspact(&self) -> bool {
        self.fpccr & 1 != 0
    }
    fn set_lspact(&mut self, active: bool) {
        self.fpccr = (self.fpccr & !1) | u32::from(active);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lazy_fp_context_updates_only_lspact() {
        let mut scs = Scs::new();
        assert!(!scs.lspact());
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0000));
        scs.set_lspact(true);
        assert!(scs.lspact());
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0001));
        scs.set_lspact(false);
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0000));
    }
    #[test]
    fn fault_status_is_write_one_to_clear_and_fp_status_is_writable() {
        let mut scs = Scs::new();
        scs.cfsr = 0x1234;
        scs.hfsr = 0x4000_0002;
        scs.dfsr = 0x1f;
        scs.write(0xe000_ed28, 0x0030).unwrap();
        scs.write(0xe000_ed2c, 0x2).unwrap();
        scs.write(0xe000_ed30, 0x05).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x1204));
        assert_eq!(scs.read(0xe000_ed2c), Ok(0x4000_0000));
        assert_eq!(scs.read(0xe000_ed30), Ok(0x1a));
        scs.write(0xe000_ef34, u32::MAX).unwrap();
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_017b));
        scs.write(0xe000_ef34, 0).unwrap();
        assert_eq!(scs.read(0xe000_ef34), Ok(0));
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    #[test]
    fn cfsr_lanes_are_independent_w1c() {
        let mut scs = Scs::new();
        scs.cfsr = 0x1234_5678;
        assert_eq!(scs.read_lane(0xe000_ed28, 1), Ok(0x78));
        assert_eq!(scs.read_lane(0xe000_ed29, 1), Ok(0x56));
        assert_eq!(scs.read_lane(0xe000_ed2a, 2), Ok(0x1234));
        scs.write_lane(0xe000_ed29, 1, 0x12).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x1234_4478));
        scs.write_lane(0xe000_ed2a, 2, 0x1204).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x0030_4478));
    }
}
