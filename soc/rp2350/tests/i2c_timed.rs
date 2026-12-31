use mimop_rp2350::system::Rp2350System as System;
const BOARD: &str = "pico2";
fn spinning() -> System {
    let mut s = System::new();
    s.bus.sram_mut().load(0x2000_0000, &[0xfe, 0xe7]);
    let mimop_rp2350::system::CpuCore::Arm(core) = &mut s.core0 else {
        unreachable!()
    };
    core.reg.set_pc(0x2000_0000);
    core.reg.set_sp_main(0x2004_0000);
    s
}
include!("../../rp2040/tests/support/i2c_timed.rs");
fn master(s: &mut System) -> &mut mimop_rp_common::dw_apb_i2c::I2c {
    s.periph.i2c0_mut()
}
fn gate(s: &mut System) {
    s.periph.sysctrl.clocks.write(
        0xac,
        1 << 11,
        mimop_rp_common::write_kind::WriteKind::Clr,
        0,
    );
}

fn peer(s: &mut System) -> &mut mimop_rp_common::dw_apb_i2c::I2c {
    s.periph.i2c1_mut()
}
fn route(s: &mut System, pin: u32) {
    s.periph
        .io_bank0
        .write(0x4002_8004 + 8 * pin, 3 | (3 << 16));
    mimop_rp2350::sysctrl::write(
        &mut s.periph,
        0x4003_8004 + 4 * pin,
        0x56,
        mimop_rp_common::write_kind::WriteKind::Normal,
        0,
    );
}
