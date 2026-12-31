use mimop_rp2040::system::Rp2040System as System;
const BOARD: &str = "pico";
/// Address 0 holds the ROM tables, so the core needs code of its own to keep running.
fn spinning() -> System {
    let mut s = System::new();
    s.bus.sram_mut().load(0x2000_0000, &[0xfe, 0xe7]);
    s.set_boot_params(0x2000_0000, 0x2000_4000, 0);
    s.core0.cpu.pc = 0x2000_0000;
    s
}
include!("support/i2c_timed.rs");
fn master(s: &mut System) -> &mut mimop_rp_common::dw_apb_i2c::I2c {
    &mut s.periph.i2c0
}
