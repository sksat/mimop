//! RP2350 CLOCKS, datasheet §8.3 register list and per-slice fields.
use super::{
    pll::Pll,
    xosc::{XOSC_HZ, Xosc},
};
use crate::timer::SYS_CLK_HZ;
use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4001_0000;
// Ordered by register offset / 4 through INTS (0xd0). RO fields are absent
// from write masks, including SELECTED, ENABLED and status bits.
const MASKS: [u32; 53] = [
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x0013_1de0,
    0xffff_ffff,
    0,
    0x63,
    0x00ff_0000,
    0,
    0xe1,
    0xffff_ffff,
    0,
    0x0000_0ce0,
    0x0003_0000,
    0,
    0x0013_0ce0,
    0x0003_0000,
    0,
    0x0013_0ce0,
    0x000f_0000,
    0,
    0x0013_0ce0,
    0x000f_0000,
    0,
    3,
    3,
    3,
    0x0001_11ff,
    0,
    0x000f_ffff,
    0x01ff_ffff,
    0x01ff_ffff,
    7,
    15,
    0xff,
    0,
    0,
    0xffff_ffff,
    0x7fff_ffff,
    0xffff_ffff,
    0x7fff_ffff,
    0,
    0,
    0,
    1,
    1,
    0,
];
const RESET: [u32; 53] = [
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0x41,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0x10000,
    1,
    0,
    0,
    0,
    0xff,
    0,
    0,
    0,
    0x01ff_ffff,
    1,
    8,
    0,
    0,
    0,
    0xffff_ffff,
    0x7fff_ffff,
    0xffff_ffff,
    0x7fff_ffff,
    0,
    0,
    0,
    0,
    0,
    0,
];
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Clock {
    Ref,
    Sys,
    Peri,
    Usb,
    Adc,
    Hstx,
}

/// Frequency of the ring oscillator after a reset.
pub(crate) const ROSC_HZ: u64 = super::Rosc::RESET_HZ;
pub(crate) const LPOSC_HZ: u64 = 32_768;

pub const FC0_RUNNING: u32 = 1 << 8;
pub const FC0_DONE: u32 = 1 << 4;
pub const FC0_PASS: u32 = 1;
pub const FC0_FAIL: u32 = 1 << 16;
pub const FC0_FAST: u32 = 1 << 24;
pub const FC0_SLOW: u32 = 1 << 20;

/// Transfers stalled in the APB bridge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Apb {
    /// End of the transfer that the bridge is going to abandon.
    pub(crate) busy: u64,
    /// When core 0, core 1 and DMA leave their transfers.
    wait: [u64; 3],
    /// The DMA channel that owns the stalled transfer, and whether the write stalled.
    pub(crate) dma: Option<(u8, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Clocks {
    pub(crate) resus: mimop_rp_common::clock_gates::Resus,
    pub(crate) off: u64,
    /// INFRA blocks without a clock or held in reset by the PSM.
    #[serde(skip)]
    pub(crate) infra_off: u64,
    pub(crate) apb: Apb,
    #[serde(skip)]
    pub(crate) bus_until: u64,
    #[serde(skip)]
    pub(crate) cpu_until: u64,
    pub(crate) asleep: bool,
    restart: [u8; 2],
    pub(crate) dispatch: crate::system::gate::Dispatch,
    #[serde(with = "mimop::state::array")]
    regs: [u32; 53],
    fc0_started_at: Option<u64>,
    fc0_result: u32,
    fc0_flags: u32,
    hstx: HstxRate,
    hstx_nudges: u8,
    /// `rosc_clksrc` and `rosc_clksrc_ph`, a copy from the oscillator.
    #[serde(skip)]
    pub(crate) rosc: [u64; 2],
}

/// `source / sys / div` cycles of clk_hstx per cycle of clk_sys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct HstxRate {
    source: u64,
    sys: u64,
    div: u64,
    /// Input cycles by which the divider runs ahead.
    lead: u64,
}
impl Default for HstxRate {
    fn default() -> Self {
        Self {
            source: 0,
            sys: 1,
            div: 1,
            lead: 0,
        }
    }
}

impl Default for Clocks {
    fn default() -> Self {
        Self {
            regs: RESET,
            resus: Default::default(),
            off: 0,
            infra_off: 0,
            apb: Default::default(),
            bus_until: 0,
            cpu_until: 0,
            asleep: false,
            restart: [0; 2],
            dispatch: false.into(),
            fc0_started_at: None,
            fc0_result: 0,
            fc0_flags: 0,
            hstx: HstxRate::default(),
            hstx_nudges: 0,
            rosc: [ROSC_HZ; 2],
        }
    }
}
impl Clocks {
    pub(crate) fn for_variant(variant: crate::errata::ChipVariant) -> Self {
        let mut clocks = Self::default();
        if variant.revision == "A2" {
            // §8.1.1: clk_sys runs from clk_ref after a reset.
            clocks.regs[0x3c / 4] = 0;
        }
        clocks
    }

    fn ring(&self, output: usize) -> Option<u64> {
        Some(self.rosc[output]).filter(|&hz| hz != 0)
    }

    pub(crate) fn refresh_cpu(&mut self) {
        self.cpu_until = if self.restart == [0; 2] {
            self.bus_until.max(self.apb.wait[0]).max(self.apb.wait[1])
        } else {
            u64::MAX
        };
    }

    /// §2.1.4: the bridge abandons a transfer after 65,535 cycles.
    pub(crate) fn stall_apb(&mut self, now: u64) {
        self.apb.busy = self.apb.busy.max(now).saturating_add(65_535);
        self.bus_until = self.bus_until.max(self.apb_until());
    }

    /// Includes the tick at which the master takes the error.
    pub(crate) fn apb_until(&self) -> u64 {
        self.apb.busy.saturating_add((self.apb.busy != 0).into())
    }

    pub(crate) fn wait_apb(&mut self, master: usize) {
        self.apb.wait[master] = self.apb.busy;
        self.refresh_cpu();
    }

    pub(crate) fn waits_apb(&self, master: usize, now: u64) -> bool {
        self.apb.wait[master] > now
    }

    pub(crate) fn leave_apb(&mut self, master: usize) {
        self.apb.wait[master] = 0;
        self.refresh_cpu();
    }

    /// Whether the clock on the far side of an asynchronous bus crossing is stopped
    /// (§2.1.4). clk_ref always has a source.
    pub(crate) fn crossing_stopped(
        &self,
        address: u32,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> bool {
        let stable = xosc.stable(now);
        let generator = |offset: u32, sources: [bool; 4]| {
            let ctrl = self.read(offset, now);
            let source = (ctrl >> 5 & 7) as usize;
            !clock_enabled(ctrl) || !sources.get(source).copied().unwrap_or(true)
        };
        let usb = usb.output_hz(stable).is_some();
        let sys = sys.output_hz(stable).is_some();
        match address & 0xffff_8000 {
            0x400a_0000 => self.off & 1 << 2 != 0 || generator(0x6c, [usb, sys, true, stable]),
            0x400c_0000 => self.off & 1 << 9 != 0 || generator(0x54, [true, sys, usb, true]),
            0x4010_0000 => self.off & crate::system::gate::REF_POWMAN != 0,
            0x4012_0000..=0x4013_8000 => self.off & crate::system::gate::REF_OTP != 0,
            _ => false,
        }
    }

    pub(crate) fn restart(&self, id: usize) -> u8 {
        self.restart[id]
    }

    pub(crate) fn set_restart(&mut self, id: usize, ticks: u8) {
        self.restart[id] = ticks;
        self.refresh_cpu();
    }

    /// Frequencies of `clk_sys` and `clk_ref`, without those whose source is stopped.
    pub(crate) fn running(
        &self,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> (Option<u64>, Option<u64>) {
        let stable = xosc.stable(now);
        let crystal = stable.then_some(XOSC_HZ);
        let auxiliary = |offset| self.read(offset, now) >> 5 & 7;
        // GPIN pins carry no clock.
        let reference = match self.read(0x30, now) & 3 {
            0 => self.ring(1),
            1 => match auxiliary(0x30) & 3 {
                0 => usb.output_hz(stable),
                3 => crystal,
                _ => None,
            },
            2 => crystal,
            _ => Some(LPOSC_HZ),
        }
        .map(|hz| div_int(hz, (self.read(0x34, now) >> 16) & 0xff, 256));
        let sys = if self.resus.latched || self.read(0x3c, now) & 1 == 0 {
            reference
        } else {
            match auxiliary(0x3c) {
                0 => sys.output_hz(stable),
                1 => usb.output_hz(stable),
                2 => self.ring(0),
                3 => crystal,
                _ => None,
            }
        }
        .map(|hz| div_frac16(hz, self.read(0x40, now)));
        (sys, reference)
    }

    pub fn read(&self, offset: u32, now: u64) -> u32 {
        if offset > 0xd0 || offset & 3 != 0 {
            return 0;
        }
        match offset {
            0x38 => 1 << (self.regs[12] & 3),
            0x44 if self.resus.latched => 1,
            0x88 | 0xc4 => u32::from(self.resus.latched),
            0x44 => 1 << (self.regs[15] & 1),
            0x08 | 0x14 | 0x20 | 0x2c | 0x50 | 0x5c | 0x68 | 0x74 => 1,
            // §8.1.3.5.1: the fabric and CLOCKS keep their clocks in wake mode.
            0xbc if !self.asleep => self.regs[43] | 0x41,
            0xbc | 0xc0 => self.regs[((offset - if self.asleep { 8 } else { 16 }) / 4) as usize],
            0xa4 => match self.fc0_started_at {
                None => 0,
                Some(start) if now < start + self.fc0_duration() => FC0_RUNNING,
                Some(_) => self.fc0_flags | FC0_DONE,
            },
            0xa8 => self.fc0_result,
            0xd0 => (u32::from(self.resus.latched) | self.regs[51]) & self.regs[50],
            o if o <= 0x74 && o % 12 == 0 && o != 0x30 && o != 0x3c => {
                let v = self.regs[(o / 4) as usize];
                v | (u32::from(v & (1 << 11) != 0 && v & (1 << 10) == 0) << 28)
            }
            _ => self.regs[(offset / 4) as usize],
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        if offset > 0xd0 || offset & 3 != 0 {
            return;
        }
        let i = (offset / 4) as usize;
        let before = self.regs[i];
        self.regs[i] = (self.regs[i] & !MASKS[i]) | (kind.apply(self.regs[i], value) & MASKS[i]);
        if offset == 0x54 && (before ^ self.regs[i]) & 1 << 20 != 0 {
            self.hstx_nudges = (self.hstx_nudges + 1) % 12;
        }
        if offset == 0x84 {
            self.resus.control(self.regs[i]);
        }
        if (0xac..=0xb8).contains(&offset) {
            self.dispatch = (self.regs[43..47] != RESET[43..47]).into();
            self.select(self.asleep && self.dispatch.configured);
        }
        if offset == 0xa0 {
            self.fc0_started_at = (self.fc0_src() != 0).then_some(now);
            self.fc0_result = 0;
            self.fc0_flags = 0;
        }
    }

    pub(crate) fn blocked(&self, address: u32) -> bool {
        self.off != 0 && self.off & crate::system::gate::endpoint(address) != 0
    }
    pub(crate) fn select(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.off = 0x7fff_ffff_ffff_ffff
            & !(u64::from(self.read(0xbc, 0)) | u64::from(self.read(0xc0, 0)) << 32);
    }
    fn fc0_src(&self) -> u8 {
        (self.regs[40] & 0xff) as u8
    }

    pub fn fc0_source_after(&self, value: u32, kind: WriteKind) -> u8 {
        (kind.apply(self.regs[40], value) & 0xff) as u8
    }

    /// The interval is 2**INTERVAL microseconds (datasheet §8.1.4 table 574),
    /// plus DELAY reference-clock periods (§8.1.6.2 FC0_DELAY).
    fn fc0_duration(&self) -> u64 {
        let ref_khz = u64::from(self.regs[35] & 0x000f_ffff);
        let delay = u64::from(self.regs[38] & 7);
        let delay_ticks = if ref_khz == 0 {
            0
        } else {
            (SYS_CLK_HZ * delay).div_ceil(ref_khz * 1000)
        };
        delay_ticks + ((SYS_CLK_HZ / 1_000_000) << (self.regs[39] & 0xf))
    }

    pub fn fc0_source_hz(
        &self,
        src: u8,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> Option<u64> {
        let stable = xosc.stable(now);
        match src {
            1 => sys.output_hz(stable),
            2 => usb.output_hz(stable),
            3 | 4 => self.ring(usize::from(src) - 3),
            14 => Some(LPOSC_HZ),
            5 => stable.then_some(XOSC_HZ),
            8 => self.frequency_hz(Clock::Ref, sys, usb, xosc, now),
            9 => self.frequency_hz(Clock::Sys, sys, usb, xosc, now),
            10 => self.frequency_hz(Clock::Peri, sys, usb, xosc, now),
            11 => self.frequency_hz(Clock::Usb, sys, usb, xosc, now),
            12 => self.frequency_hz(Clock::Adc, sys, usb, xosc, now),
            13 => self.frequency_hz(Clock::Hstx, sys, usb, xosc, now),
            _ => None,
        }
    }

    pub fn start_fc0(&mut self, hz: u64, now: u64) {
        let khz = hz / 1000;
        let frac = (hz % 1000) * 32 / 1000;
        self.fc0_result = ((khz as u32) << 5) | frac as u32;
        let min = u64::from(self.regs[36] & 0x01ff_ffff);
        let max = u64::from(self.regs[37] & 0x01ff_ffff);
        self.fc0_flags = if khz < min {
            FC0_SLOW | FC0_FAIL
        } else if khz > max {
            FC0_FAST | FC0_FAIL
        } else {
            FC0_PASS
        };
        self.fc0_started_at = Some(now);
    }

    /// Configured clock frequency; sources the emulator cannot observe give None.
    pub fn frequency_hz(
        &self,
        clock: Clock,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> Option<u64> {
        let stable = xosc.stable(now);
        match clock {
            Clock::Ref => {
                let ctrl = self.read(0x30, now);
                let source = match ctrl & 3 {
                    2 => Some(XOSC_HZ), // the SDK waits for XOSC STABLE before switching
                    1 => match (ctrl >> 5) & 3 {
                        0 => usb.output_hz(stable),
                        _ => None, // GPIN, pll_usb primary ref OPCG
                    },
                    3 => Some(LPOSC_HZ),
                    _ => self.ring(1),
                }?;
                Some(div_int(source, (self.read(0x34, now) >> 16) & 0xff, 256))
            }
            Clock::Sys => {
                let ctrl = self.read(0x3c, now);
                let source = if self.resus.latched || ctrl & 1 == 0 {
                    self.frequency_hz(Clock::Ref, sys, usb, xosc, now)
                } else {
                    match (ctrl >> 5) & 7 {
                        0 => sys.output_hz(stable),
                        1 => usb.output_hz(stable),
                        2 => self.ring(0),
                        3 if stable => Some(XOSC_HZ),
                        _ => None, // GPIN
                    }
                }?;
                Some(div_frac16(source, self.read(0x40, now)))
            }
            Clock::Peri => {
                let (ctrl, div_off) = (self.read(0x48, now), 0x4c);
                if !clock_enabled(ctrl) {
                    return None;
                }
                let source = match (ctrl >> 5) & 7 {
                    0 => self.frequency_hz(Clock::Sys, sys, usb, xosc, now),
                    1 => sys.output_hz(stable),
                    2 => usb.output_hz(stable),
                    3 => self.ring(1),
                    4 if stable => Some(XOSC_HZ),
                    _ => None, // GPIN
                }?;
                Some(div_int(source, (self.read(div_off, now) >> 16) & 3, 4))
            }
            Clock::Hstx => {
                let (ctrl, div_off) = (self.read(0x54, now), 0x58);
                if !clock_enabled(ctrl) {
                    return None;
                }
                let source = match (ctrl >> 5) & 7 {
                    0 => self.frequency_hz(Clock::Sys, sys, usb, xosc, now),
                    1 => sys.output_hz(stable),
                    2 => usb.output_hz(stable),
                    _ => None, // GPIN
                }?;
                Some(div_int(source, (self.read(div_off, now) >> 16) & 3, 4))
            }
            Clock::Usb => {
                let (ctrl, div_off) = (self.read(0x60, now), 0x64);
                if !clock_enabled(ctrl) {
                    return None;
                }
                let source = match (ctrl >> 5) & 7 {
                    0 => usb.output_hz(stable),
                    1 => sys.output_hz(stable),
                    2 => self.ring(1),
                    3 if stable => Some(XOSC_HZ),
                    _ => None, // GPIN
                }?;
                Some(div_int(source, (self.read(div_off, now) >> 16) & 0xf, 16))
            }
            Clock::Adc => {
                let (ctrl, div_off) = (self.read(0x6c, now), 0x70);
                if !clock_enabled(ctrl) {
                    return None;
                }
                let source = match (ctrl >> 5) & 7 {
                    0 => usb.output_hz(stable),
                    1 => sys.output_hz(stable),
                    2 => self.ring(1),
                    3 if stable => Some(XOSC_HZ),
                    _ => None, // GPIN
                }?;
                Some(div_int(source, (self.read(div_off, now) >> 16) & 0xf, 16))
            }
        }
    }

    /// The rate that [`Self::hstx_cycles`] uses. `clk_sys` is its actual frequency.
    pub(crate) fn refresh_hstx(
        &mut self,
        clk_sys: u64,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) {
        let ctrl = self.read(0x54, now);
        let stable = xosc.stable(now);
        let source = match (ctrl >> 5) & 7 {
            _ if !clock_enabled(ctrl) => None,
            0 => Some(clk_sys),
            1 => sys.output_hz(stable),
            2 => usb.output_hz(stable),
            _ => None, // GPIN
        };
        let div = match (self.read(0x58, now) >> 16) & 3 {
            0 => 4,
            n => n.into(),
        };
        let delay = (ctrl >> 16 & 3) + u32::from(self.hstx_nudges);
        self.hstx = HstxRate {
            source: source.unwrap_or(0),
            sys: clk_sys,
            div,
            lead: (div - u64::from(delay) % div) % div,
        };
    }

    /// clk_hstx edges during the clk_sys cycle `now`.
    pub(crate) fn hstx_cycles(&self, now: u64) -> u64 {
        let HstxRate {
            source,
            sys,
            div,
            lead,
        } = self.hstx;
        if source == sys && div == 1 {
            return 1;
        }
        // Output cycles repeat every `sys * div` cycles of clk_sys.
        let inputs =
            |ticks: u64| (u128::from(ticks) * u128::from(source) / u128::from(sys)) as u64 + lead;
        let start = now % (sys * div);
        inputs(start + 1) / div - inputs(start) / div
    }

    pub(crate) fn hstx_valid(&self) -> bool {
        self.hstx.sys != 0 && (1..=4).contains(&self.hstx.div) && self.hstx.lead < 4
    }

    /// `clk_sys` is its actual frequency.
    pub fn clk_peri_hz(
        &self,
        clk_sys: u64,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> Option<u64> {
        let ctrl = self.read(0x48, now);
        if !clock_enabled(ctrl) {
            return None;
        }
        if (ctrl >> 5) & 7 == 0 {
            return Some(div_int(clk_sys, (self.read(0x4c, now) >> 16) & 3, 4));
        }
        self.frequency_hz(Clock::Peri, sys, usb, xosc, now)
    }
}

fn clock_enabled(ctrl: u32) -> bool {
    ctrl & (1 << 11) != 0 && ctrl & (1 << 10) == 0
}

fn div_int(source: u64, int: u32, max_plus_one: u32) -> u64 {
    source / u64::from(if int == 0 { max_plus_one } else { int })
}

fn div_frac16(source: u64, div: u32) -> u64 {
    let int = div >> 16;
    let frac = div & 0xffff;
    let denominator = if int == 0 { 1u32 << 16 } else { int } as u128 * 65536 + u128::from(frac);
    (u128::from(source) * 65536 / denominator) as u64
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hstx_cycles_follow_source_and_divider() {
        let (pll, xosc) = (Pll::default(), Xosc::default());
        let count = |c: &mut Clocks| {
            c.refresh_hstx(SYS_CLK_HZ, &pll, &pll, &xosc, 0);
            (0..120).map(|t| c.hstx_cycles(t)).sum::<u64>()
        };
        let mut c = Clocks::default();
        assert_eq!(count(&mut c), 0, "off after reset");
        c.write(0x54, 1 << 11, WriteKind::Normal, 0);
        assert_eq!(count(&mut c), 120);
        for (int, want) in [(2, 60), (3, 40), (0, 30)] {
            c.write(0x58, int << 16, WriteKind::Normal, 0);
            assert_eq!(count(&mut c), want);
        }
        c.hstx = HstxRate {
            source: 150,
            sys: 60,
            div: 2,
            lead: 0,
        };
        let cycles: Vec<u64> = (0..8).map(|t| c.hstx_cycles(t)).collect();
        assert_eq!(cycles, [1, 1, 1, 2, 1, 1, 1, 2]);
    }

    #[test]
    fn hstx_cycles_with_the_fastest_pll_do_not_overflow() {
        let c = Clocks {
            hstx: HstxRate {
                source: 3_840_000_000,
                sys: 3_840_000_000,
                div: 4,
                lead: 0,
            },
            ..Clocks::default()
        };
        let last = 4 * 3_840_000_000 - 1;
        assert_eq!(
            [last - 1, last, last + 1].map(|t| c.hstx_cycles(t)),
            [0, 1, 0]
        );
    }

    #[test]
    fn hstx_phase_and_nudge_delay_by_input_cycles() {
        let (pll, xosc) = (Pll::default(), Xosc::default());
        let edges = |c: &mut Clocks| {
            c.refresh_hstx(SYS_CLK_HZ, &pll, &pll, &xosc, 0);
            (0..8)
                .filter(|&t| c.hstx_cycles(t) == 1)
                .collect::<Vec<_>>()
        };
        let mut c = Clocks::default();
        c.write(0x58, 0, WriteKind::Normal, 0);
        c.write(0x54, 1 << 11, WriteKind::Normal, 0);
        assert_eq!(edges(&mut c), [3, 7]);
        c.write(0x54, 1 << 11 | 2 << 16, WriteKind::Normal, 0);
        assert_eq!(edges(&mut c), [1, 5]);
        c.write(0x54, 1 << 11 | 2 << 16 | 1 << 20, WriteKind::Normal, 0);
        assert_eq!(edges(&mut c), [2, 6]);
        c.write(0x54, 1 << 11 | 2 << 16, WriteKind::Normal, 0);
        assert_eq!(edges(&mut c), [3, 7], "a falling edge counts too");
    }
    #[test]
    fn resets_masks_selected_and_divider() {
        let (pll, xosc) = (Pll::default(), Xosc::default());
        let mut c = Clocks::default();
        assert_eq!(c.read(0x3c, 0), 0x41);
        assert_eq!(c.read(0x84, 0), 0xff);
        assert_eq!(c.read(0xac, 0), u32::MAX);
        assert_eq!(c.read(0xb0, 0), 0x7fff_ffff);
        c.write(0x3c, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(c.read(0x3c, 0), 0xe1);
        assert_eq!(c.read(0x44, 0), 2);
        c.write(0x44, 0, WriteKind::Normal, 0);
        assert_eq!(c.read(0x44, 0), 2);
        c.write(0x3c, 1, WriteKind::Clr, 0);
        assert_eq!(c.read(0x44, 0), 1);
        c.write(0x30, 2, WriteKind::Normal, 0);
        assert_eq!(c.read(0x38, 0), 4);
        c.write(0x48, 1 << 11, WriteKind::Normal, 0);
        assert_eq!(
            c.clk_peri_hz(1_000_000, &pll, &pll, &xosc, 0),
            Some(1_000_000)
        );
        c.write(0x4c, 2 << 16, WriteKind::Normal, 0);
        assert_eq!(
            c.clk_peri_hz(1_000_000, &pll, &pll, &xosc, 0),
            Some(500_000)
        );
    }

    #[test]
    fn configured_clock_tree_uses_each_slices_layout() {
        let now = 3210;
        let mut c = Clocks::default();
        let mut sys = Pll::default();
        let mut usb = Pll::default();
        let mut xosc = Xosc::default();
        xosc.write(12, 1, WriteKind::Normal, 0);
        xosc.write(0, 0x00fa_baa0, WriteKind::Normal, 0);
        sys.write(8, 125, WriteKind::Normal, true);
        sys.write(4, 0, WriteKind::Normal, true);
        sys.write(12, (5 << 16) | (2 << 12), WriteKind::Normal, true);
        usb.write(8, 100, WriteKind::Normal, true);
        usb.write(4, 0, WriteKind::Normal, true);
        usb.write(12, (5 << 16) | (5 << 12), WriteKind::Normal, true);
        c.write(0x30, 2, WriteKind::Normal, now);
        c.write(0x34, 2 << 16, WriteKind::Normal, now);
        c.write(0x3c, 1, WriteKind::Normal, now);
        c.write(0x48, (1 << 11) | (1 << 5), WriteKind::Normal, now);
        c.write(0x54, (1 << 11) | (1 << 5), WriteKind::Normal, now);
        c.write(0x60, 1 << 11, WriteKind::Normal, now);
        c.write(0x6c, 1 << 11, WriteKind::Normal, now);
        assert_eq!(
            c.frequency_hz(Clock::Ref, &sys, &usb, &xosc, now),
            Some(6_000_000)
        );
        assert_eq!(
            c.frequency_hz(Clock::Sys, &sys, &usb, &xosc, now),
            Some(150_000_000)
        );
        assert_eq!(
            c.frequency_hz(Clock::Peri, &sys, &usb, &xosc, now),
            Some(150_000_000)
        );
        assert_eq!(
            c.frequency_hz(Clock::Hstx, &sys, &usb, &xosc, now),
            Some(150_000_000)
        );
        assert_eq!(
            c.frequency_hz(Clock::Usb, &sys, &usb, &xosc, now),
            Some(48_000_000)
        );
        assert_eq!(
            c.frequency_hz(Clock::Adc, &sys, &usb, &xosc, now),
            Some(48_000_000)
        );
        c.write(0x4c, 3 << 16, WriteKind::Normal, now);
        assert_eq!(
            c.frequency_hz(Clock::Peri, &sys, &usb, &xosc, now),
            Some(50_000_000)
        );
        c.write(0x64, 2 << 16, WriteKind::Normal, now);
        assert_eq!(
            c.frequency_hz(Clock::Usb, &sys, &usb, &xosc, now),
            Some(24_000_000)
        );
        c.write(0x40, (1 << 16) | 32768, WriteKind::Normal, now);
        assert_eq!(
            c.frequency_hz(Clock::Sys, &sys, &usb, &xosc, now),
            Some(100_000_000)
        );
    }

    #[test]
    fn clk_ref_xosc_does_not_wait_for_stability() {
        let mut c = Clocks::default();
        c.write(0x30, 2, WriteKind::Normal, 0);
        let xosc = Xosc::default();
        assert!(!xosc.stable(0));
        assert_eq!(
            c.frequency_hz(Clock::Ref, &Pll::default(), &Pll::default(), &xosc, 0),
            Some(XOSC_HZ)
        );
    }

    #[test]
    fn unknown_sources_have_no_frequency() {
        let mut c = Clocks::default();
        c.write(0x30, 1 | 1 << 5, WriteKind::Normal, 0);
        assert_eq!(
            c.frequency_hz(
                Clock::Ref,
                &Pll::default(),
                &Pll::default(),
                &Xosc::default(),
                0
            ),
            None
        );
        c.write(0x30, 1, WriteKind::Normal, 0);
        c.write(0x34, 0, WriteKind::Normal, 0);
        assert_eq!(
            c.frequency_hz(
                Clock::Ref,
                &Pll::default(),
                &Pll::default(),
                &Xosc::default(),
                0
            ),
            None
        );
    }

    #[test]
    fn ints_masks_forced_interrupts() {
        let mut c = Clocks::default();
        c.write(0xcc, 1, WriteKind::Normal, 0);
        assert_eq!(c.read(0xd0, 0), 0);
        c.write(0xc8, 1, WriteKind::Normal, 0);
        assert_eq!(c.read(0xd0, 0), 1);
    }
    #[test]
    fn every_register_reset_and_writable_mask() {
        let mut c = Clocks::default();
        for (i, &expected) in RESET.iter().enumerate() {
            // SELECTED is a live one-hot view of SRC; the header's reset
            // literal describes an earlier mux state than CTRL's reset SRC.
            let expected = match i * 4 {
                0x44 => 2,
                0xbc | 0xc0 => RESET[i - 4],
                _ => expected,
            };
            assert_eq!(
                c.read((i * 4) as u32, 0),
                expected,
                "reset offset {:#x}",
                i * 4
            );
        }
        for (i, &mask) in MASKS.iter().enumerate() {
            c.write((i * 4) as u32, u32::MAX, WriteKind::Normal, 0);
            assert_eq!(
                c.regs[i],
                (RESET[i] & !mask) | mask,
                "RW mask offset {:#x}",
                i * 4
            );
        }
    }
}

// RP2350 §8.1.5
#[test]
fn forced_resus() {
    let mut c = Clocks::default();
    for (off, val) in [(0x3c, 1), (0xc8, 1), (0x84, 0x1000)] {
        c.write(off, val, WriteKind::Normal, 0);
    }
    assert_eq!((c.read(0x44, 0), c.read(0xd0, 0)), (1, 1));
    c.write(0x84, 1 << 16, WriteKind::Normal, 0);
    assert_eq!((c.read(0x44, 0), c.read(0xd0, 0)), (2, 0));
}
