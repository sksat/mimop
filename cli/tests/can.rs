//! RM0390 §30.7.1, RM0351 §46. Filtered receive and interrupt-driven reply.
use mimop::{Board, can::*};
use mimop_nucleo_f446re::NucleoF446re;
use mimop_nucleo_l476rg::NucleoL476rg;
use mimop_testkit::firmware::{build_f446_hal, build_l476_hal};

#[test]
fn two_clock_domains_and_interrupt() {
    let Some(tx) = build_f446_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let Some(rx) = build_l476_hal(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut a = NucleoF446re::new();
    a.load_elf(&tx.can).unwrap();
    let mut b = NucleoL476rg::new();
    b.load_elf(&rx.can).unwrap();
    let mut session = CanSession::default();
    session.add(Box::new(a), &[0]).unwrap();
    session.add(Box::new(b), &[0]).unwrap();
    session.bus.fault_next(Fault::Ack);
    let trace = session.run_until(10_000_000_000).unwrap();
    assert!(trace.iter().any(|e| e.kind == Kind::Error(Fault::Ack)));
    let frames: Vec<_> = trace
        .iter()
        .filter(|e| e.kind == Kind::Delivered)
        .map(|e| (e.frame.id, e.frame.data.clone()))
        .collect();
    assert_eq!(frames, [(0x123, vec![42]), (0x456, vec![42])], "{trace:?}");
}
