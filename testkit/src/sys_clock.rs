//! Contract of the RP chips that run clk_sys at the frequency that the firmware selects.
//!
//! Time outside the chip does not depend on clk_sys, the cores and PWM do.

/// Register addresses that differ between the chips, and the nominal clk_sys.
pub struct Layout {
    pub mhz: u32,
    pub resets: u32,
    pub clocks: u32,
    pub xosc: u32,
    /// DIV and COUNT of the ring oscillator, and the value that divides DIV by 1.
    pub rosc: [u32; 2],
    pub rosc_div1: u32,
    pub pll_sys: u32,
    pub timer: u32,
    /// Raw interrupts of TIMER.
    pub timer_intr: u32,
    pub uart0: u32,
    pub dma: u32,
    /// CTRL of an enabled word transfer without a request or a chain.
    pub dma_ctrl: u32,
    /// Writes that let DMA reach CLOCKS.
    pub dma_access: &'static [(u32, u32)],
    /// FBDIV 125 and POSTDIV1 give twice the nominal frequency.
    pub postdiv1: u32,
    /// Shift of the integer part of CLK_SYS_DIV.
    pub div_shift: u32,
    /// Writes that give TIMER and SysTick one tick each microsecond from 12 MHz.
    pub ticks: &'static [(u32, u32)],
}

pub trait Chip: Sized {
    const LAYOUT: Layout;
    fn new() -> Self;
    /// Core 0 runs `code` from 0x20000000 with `regs` in r0 to r7.
    fn start(&mut self, code: &[u16], regs: [u32; 8]);
    fn reg(&mut self, index: usize) -> u32;
    fn poke(&mut self, address: u32, value: u32);
    fn peek(&mut self, address: u32) -> u32;
    fn time(&self) -> u64;
    fn run_until_time(&mut self, time: u64);
    fn step(&mut self);
    fn fork(&mut self) -> Self;
    fn save(&mut self) -> Vec<u8>;
    fn fix_sys_clock(&mut self, fixed: bool);
}

/// `adds r7, #1`, `b .-2`
const COUNT: [u16; 2] = [0x3701, 0xe7fd];

/// clk_ref and clk_peri run from the crystal and clk_sys from the PLL, at twice the nominal
/// frequency over `postdiv2`.
fn clocked<C: Chip>(postdiv2: u32) -> C {
    let l = C::LAYOUT;
    let mut c = C::new();
    c.poke(l.resets + 0x3000, u32::MAX);
    c.poke(l.xosc + 12, 1);
    c.poke(l.xosc, 0xfab << 12);
    c.start(&COUNT, [0; 8]);
    c.run_until_time(u64::from(l.mhz) * 50);
    for (offset, value) in [
        (0, 1),
        (8, 125),
        (12, l.postdiv1 << 16 | postdiv2 << 12),
        (4, 0),
    ] {
        c.poke(l.pll_sys + offset, value);
    }
    c.poke(l.clocks + 0x30, 2);
    c.poke(l.clocks + 0x48, 1 << 11 | 4 << 5);
    for &(address, value) in l.ticks {
        c.poke(address, value);
    }
    c.poke(l.clocks + 0x3c, 1);
    c
}

/// Time until `done`, which the chip reaches within a millisecond.
fn elapsed<C: Chip>(c: &mut C, start: u64, mut done: impl FnMut(&mut C) -> bool) -> u64 {
    let end = start + u64::from(C::LAYOUT.mhz) * 1000;
    while !done(c) {
        assert!(c.time() < end, "no event");
        c.step();
    }
    c.time() - start
}

/// A UART frame and a TIMER alarm take the same time at every clk_sys.
pub fn time_outside_does_not_depend_on_clk_sys<C: Chip>() {
    let l = C::LAYOUT;
    for postdiv2 in [1, 2, 4] {
        let mut c: C = clocked(postdiv2);
        for (offset, value) in [(0x24, 1), (0x28, 0), (0x2c, 0x70), (0x30, 0x101)] {
            c.poke(l.uart0 + offset, value);
        }
        c.poke(l.uart0, 0x55);
        let start = c.time();
        // 10 bits of 16 cycles at 12 MHz. A tick is longer than a unit of time below the
        // nominal frequency.
        let frame = elapsed(&mut c, start, |c| c.peek(l.uart0 + 0x18) & 8 == 0);
        let expected = u64::from(l.mhz) * 160 / 12;
        assert!(frame.abs_diff(expected) <= 4, "UART {postdiv2}: {frame}");

        let now = c.peek(l.timer + 0x28);
        c.poke(l.timer + 0x10, now + 30);
        let start = c.time();
        let alarm = elapsed(&mut c, start, |c| c.peek(l.timer + l.timer_intr) & 1 != 0);
        let expected = u64::from(l.mhz) * 29..=u64::from(l.mhz) * 30 + 4;
        assert!(expected.contains(&alarm), "TIMER {postdiv2}: {alarm}");
    }
}

/// The count of the core in the same time follows clk_sys.
pub fn cores_follow_clk_sys<C: Chip>() {
    let counts = [4, 2, 1].map(|postdiv2| {
        let mut c: C = clocked(postdiv2);
        let (start, before) = (c.time(), c.reg(7));
        c.run_until_time(start + 30_000);
        c.reg(7) - before
    });
    assert!(counts[0] > 1000);
    assert!(counts[1].abs_diff(counts[0] * 2) <= 2, "{counts:?}");
    assert!(counts[2].abs_diff(counts[0] * 4) <= 4, "{counts:?}");
}

/// With a fixed clk_sys the registers change, but the cores keep the nominal frequency.
pub fn a_fixed_clk_sys_ignores_the_registers<C: Chip>() {
    let counts = [1, 4].map(|postdiv2| {
        let mut c: C = clocked(postdiv2);
        c.fix_sys_clock(true);
        let (start, before) = (c.time(), c.reg(7));
        c.run_until_time(start + 30_000);
        let fixed = c.reg(7) - before;
        c.fix_sys_clock(false);
        let before = c.reg(7);
        c.run_until_time(start + 60_000);
        (fixed, c.reg(7) - before)
    });
    assert!(counts[0].0.abs_diff(counts[1].0) <= 1, "{counts:?}");
    assert!(counts[0].1.abs_diff(counts[0].0 * 2) <= 4, "{counts:?}");
    assert!(counts[1].1.abs_diff(counts[1].0 / 2) <= 4, "{counts:?}");
}

/// Firmware that changes the divider over and over gives the same state one tick at a time,
/// in batches and after a restore.
pub fn batches_and_restores_match_steps_across_changes<C: Chip>() {
    let l = C::LAYOUT;
    let mut c: C = clocked(2);
    // loop: str r0, [r1]; movs r3, #200; 1: adds r7, #1; subs r3, #1; bne 1b
    //       str r2, [r1]; movs r3, #50;  1: adds r7, #1; subs r3, #1; bne 1b; b loop
    let code = [
        0x6008, 0x23c8, 0x3701, 0x3b01, 0xd1fc, 0x600a, 0x2332, 0x3701, 0x3b01, 0xd1fc, 0xe7f4,
    ];
    let div = l.clocks + 0x40;
    c.start(
        &code,
        [1 << l.div_shift, div, 3 << l.div_shift, 0, 0, 0, 0, 0],
    );
    let mut batched = c.fork();
    let mut start = c.time();
    for span in [1, 7, 211, 500, 701, 1103, 5003, 20_011] {
        start += span;
        batched.run_until_time(start);
        while c.time() < start {
            c.step();
        }
        assert_eq!(c.time(), batched.time(), "span {span}");
        assert!(c.save() == batched.save(), "span {span}");
        batched = batched.fork();
    }
    assert!(c.reg(7) > 1000);
}

/// A DMA write changes clk_sys like a write of the core.
pub fn dma_changes_clk_sys<C: Chip>() {
    let l = C::LAYOUT;
    let counts = [false, true].map(|dma| {
        let mut c: C = clocked(2);
        c.poke(0x2000_1000, 2 << l.div_shift);
        if dma {
            for &(address, value) in l.dma_access {
                c.poke(address, value);
            }
            for (offset, value) in [
                (0, 0x2000_1000),
                (4, l.clocks + 0x40),
                (8, 1),
                (12, l.dma_ctrl),
            ] {
                c.poke(l.dma + offset, value);
            }
        }
        c.run_until_time(c.time() + 100);
        let (start, before) = (c.time(), c.reg(7));
        c.run_until_time(start + 30_000);
        c.reg(7) - before
    });
    assert!(counts[0].abs_diff(counts[1] * 2) <= 2, "{counts:?}");
}

/// clk_sys and COUNT of the ring oscillator follow its divider.
pub fn the_ring_divider_changes_clk_sys<C: Chip>() {
    let l = C::LAYOUT;
    let counts = [16, 4].map(|div| {
        let mut c: C = clocked(2);
        c.poke(l.clocks + 0x3c, 0);
        c.poke(l.clocks + 0x3c, 2 << 5);
        c.poke(l.clocks + 0x3c, 1 | 2 << 5);
        c.poke(l.rosc[0], l.rosc_div1 - 1 + div);
        c.poke(l.rosc[1], 200);
        let (start, before) = (c.time(), c.reg(7));
        let count = elapsed(&mut c, start, |c| c.peek(l.rosc[1]) == 0);
        c.run_until_time(start + 100_000);
        (count, c.reg(7) - before)
    });
    assert!(counts[0].0.abs_diff(counts[1].0 * 4) <= 100, "{counts:?}");
    assert!(counts[1].1.abs_diff(counts[0].1 * 4) <= 4, "{counts:?}");
}

/// Makes a test of each rule for a [`Chip`].
#[macro_export]
macro_rules! sys_clock_contract {
    ($chip:ty: $($rule:ident),+ $(,)?) => {
        $(
            #[test]
            fn $rule() {
                $crate::sys_clock::$rule::<$chip>();
            }
        )+
    };
    ($chip:ty) => {
        $crate::sys_clock_contract!(
            $chip: time_outside_does_not_depend_on_clk_sys,
            cores_follow_clk_sys,
            a_fixed_clk_sys_ignores_the_registers,
            batches_and_restores_match_steps_across_changes,
            dma_changes_clk_sys,
            the_ring_divider_changes_clk_sys,
        );
    };
}
