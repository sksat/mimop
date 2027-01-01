//! clk_sys at the frequency that the firmware selects (RP2350 datasheet §8.1).
use mimop::{state::SaveState, time::Tick};
use mimop_rp2350::system::{CpuCore, Rp2350System};
use mimop_testkit::sys_clock::{Chip, Layout};

struct Rp2350(Rp2350System);

impl Rp2350 {
    fn cpu(&mut self) -> &mut mimop_rp2350::cpu::CpuState {
        let CpuCore::Arm(core) = &mut self.0.core0 else {
            unreachable!()
        };
        core
    }
}

impl Chip for Rp2350 {
    const LAYOUT: Layout = Layout {
        mhz: 150,
        resets: 0x4002_0000,
        clocks: 0x4001_0000,
        xosc: 0x4004_8000,
        rosc: [0x400e_8014, 0x400e_8024],
        rosc_div1: 0xaa01,
        pll_sys: 0x4005_0000,
        timer: 0x400b_0000,
        timer_intr: 0x3c,
        uart0: 0x4007_0000,
        dma: 0x5000_0000,
        dma_ctrl: 1 | 2 << 2 | 0x3f << 17,
        // ACCESSCTRL.CLOCKS keeps DMA out after a reset.
        dma_access: &[(0x4006_00c0, 0xacce_00f8)],
        postdiv1: 5,
        div_shift: 16,
        ticks: &[(0x4010_801c, 12), (0x4010_8018, 1)],
    };
    fn new() -> Self {
        Self(Rp2350System::new())
    }
    fn start(&mut self, code: &[u16], regs: [u32; 8]) {
        let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
        self.0.bus.sram_mut().load(0x2000_0000, &bytes);
        let cpu = self.cpu();
        cpu.reg.set_pc(0x2000_0000);
        cpu.reg.set_sp_main(0x2000_2000);
        cpu.reg.r[..8].copy_from_slice(&regs);
    }
    fn reg(&mut self, index: usize) -> u32 {
        self.cpu().reg.r[index]
    }
    fn poke(&mut self, address: u32, value: u32) {
        assert_eq!(self.0.probe_write(address, &value.to_le_bytes()), 4);
    }
    fn peek(&mut self, address: u32) -> u32 {
        let mut word = [0; 4];
        assert_eq!(self.0.probe_read(address, &mut word), 4);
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

mimop_testkit::sys_clock_contract!(Rp2350);
