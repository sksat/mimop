mod common;
use common::*;
use mimop::{
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
};
#[test]
fn resume_mid_frame() {
    let Some(mut b) = boot("clock480") else {
        return;
    };
    b.set_button("B1", true).unwrap();
    b.drive_gpio(3, Some(true)).unwrap();
    run(&mut b, 70000);
    let mut copy = Board::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    assert_eq!(copy.external_gpio_drive(), b.external_gpio_drive());
    assert_eq!(copy.firmware_fingerprint(), b.firmware_fingerprint());
    assert_eq!(copy.soc().bus().pwr().vos(), 0);
    run(&mut b, 1500000);
    for t in (70001..1500000).step_by(7919) {
        run(&mut copy, t);
    }
    run(&mut copy, 1500000);
    assert_eq!(copy.snapshot(), b.snapshot());
    assert_eq!(copy.take_vcp_tx(), b.take_vcp_tx());
    assert_eq!(copy.save_state().unwrap(), b.save_state().unwrap());
}

// RM0433 §30.4. Clock absence starts from the last CKIN transition, even across a snapshot.
#[test]
fn dfsdm_spi_clock_loss_restores() {
    let Some(mut b) = boot("clock480") else {
        return;
    };
    let d = 0x40017000;
    for (a, v) in [
        (0x580244f0, 1 << 28),
        (d, 0x800100c0),
        (d + 0x104, 64),
        (d + 0x100, 0x20001),
    ] {
        b.soc_mut().cpu_write32(a, v).unwrap();
    }
    b.dfsdm_pins(0, false, true).unwrap();
    b.dfsdm_pins(0, true, true).unwrap();
    assert_eq!(b.soc_mut().cpu_read32(d + 0x11c), Ok(256));
    b.soc_mut().cpu_write32(d + 0x10c, 65536).unwrap();
    run(&mut b, 7);
    let mut restored = Board::new();
    restored.restore_state(&b.save_state().unwrap()).unwrap();
    for b in [&mut b, &mut restored] {
        run(b, 15);
        assert_eq!(b.soc_mut().cpu_read32(d + 0x108).unwrap() & 65536, 0);
        run(b, 16);
        assert_ne!(b.soc_mut().cpu_read32(d + 0x108).unwrap() & 65536, 0);
    }
}
