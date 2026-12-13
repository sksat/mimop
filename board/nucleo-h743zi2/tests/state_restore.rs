mod common;
use common::*;
use essiun_core::{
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
