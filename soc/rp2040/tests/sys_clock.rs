//! clk_sys at the frequency that the firmware selects (RP2040 datasheet §2.15).
use mimop::{debug::DebugTarget, state::SaveState, time::Tick};
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::sys_clock::{Chip, Layout};

struct Rp2040(Rp2040System);

impl Chip for Rp2040 {
    const LAYOUT: Layout = Layout {
        mhz: 125,
        resets: 0x4000_c000,
        clocks: 0x4000_8000,
        xosc: 0x4002_4000,
        rosc: [0x4006_0010, 0x4006_0020],
        rosc_div1: 0xaa1,
        pll_sys: 0x4002_8000,
        timer: 0x4005_4000,
        timer_intr: 0x34,
        uart0: 0x4003_4000,
        dma: 0x5000_0000,
        dma_ctrl: 1 | 2 << 2 | 0x3f << 15,
        dma_access: &[],
        postdiv1: 6,
        div_shift: 8,
        ticks: &[(0x4005_802c, 1 << 9 | 12)],
    };
    fn new() -> Self {
        Self(Rp2040System::new())
    }
    fn start(&mut self, code: &[u16], regs: [u32; 8]) {
        let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
        self.0.bus.sram_mut().load(0x2000_0000, &bytes);
        self.0
            .set_boot_params(0x2000_0000, 0x2000_2000, 0x2000_0100);
        self.0.core0.cpu.pc = 0x2000_0000;
        self.0.core0.cpu.r[..8].copy_from_slice(&regs);
    }
    fn reg(&mut self, index: usize) -> u32 {
        self.0.core0.cpu.r[index]
    }
    fn poke(&mut self, address: u32, value: u32) {
        assert_eq!(self.0.write_memory(address, &value.to_le_bytes()), 4);
        self.0.refresh_system_deadline();
    }
    fn peek(&mut self, address: u32) -> u32 {
        let mut word = [0; 4];
        assert_eq!(self.0.read_memory(address, &mut word), 4);
        u32::from_le_bytes(word)
    }
    fn time(&self) -> u64 {
        self.0.time().0
    }
    fn run_until_time(&mut self, time: u64) {
        self.0.run_until_time(Tick(time));
        assert_eq!(self.0.halt_reason(), None);
    }
    fn step(&mut self) {
        self.0.step_one();
    }
    fn fork(&mut self) -> Self {
        Self(self.0.fork().unwrap())
    }
    fn save(&mut self) -> Vec<u8> {
        self.0.save_state().unwrap()
    }
    fn fix_sys_clock(&mut self, fixed: bool) {
        self.0.fix_sys_clock(fixed);
    }
}

mimop_testkit::sys_clock_contract!(Rp2040);
