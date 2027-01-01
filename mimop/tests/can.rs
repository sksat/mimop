//! RM0390 §30.5, §30.7.1, §30.7.7 and Figure 396.
use mimop::can::*;

fn data(id: u32) -> CanFrame {
    CanFrame::data(id, false, &[0; 8]).unwrap()
}

#[test]
fn wire_formats() {
    assert!(CanFrame::data(2048, false, &[]).is_err());
    assert!(CanFrame::data(1 << 29, true, &[]).is_err());
    assert!(CanFrame::data(1, true, &[0; 9]).is_err());
    let mut fd = data(1);
    fd.brs = true;
    assert!(fd.validate().is_err());
    fd.fd = true;
    fd.data = vec![1; 64];
    fd.dlc = 15;
    assert!(fd.validate().is_ok());
    fd.remote = true;
    assert!(fd.validate().is_err());
    assert!(data(0).bits().len() > 108);
}

#[test]
fn arbitration_and_checkpoint() {
    let mut b = CanBus::default();
    let [a, r, x, m] = [false, false, false, true].map(|silent| b.attach(Timing::new(8), silent));
    b.set_retry(r, true);
    b.set_retry(x, true);
    let mut remote = data(5);
    remote.data.clear();
    remote.remote = true;
    let ext = CanFrame::data(5 << 18, true, &[]).unwrap();
    assert!(b.inject(m, 10, data(0)).is_err());
    for (node, f) in [(x, ext), (r, remote), (a, data(5))] {
        b.inject(node, 10, f).unwrap();
    }
    assert_eq!(b.next_event(), Some(10));
    let start = b.step_one().unwrap();
    assert_eq!(start.transmitters, [a]);
    assert_eq!(start.lost, [r, x]);
    let bytes = postcard::to_allocvec(&b).unwrap();
    let mut other: CanBus = postcard::from_bytes(&bytes).unwrap();
    let mut events = vec![start];
    while let Some(e) = b.step_one() {
        events.push(e)
    }
    assert_eq!(events[1..], other.run_until(5000));
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == Kind::Delivered)
            .map(|e| e.transmitters[0])
            .collect::<Vec<_>>(),
        [a, r, x]
    );
    assert_eq!(b.next_event(), None);
}

#[test]
fn observer_does_not_ack() {
    let mut b = CanBus::default();
    let a = b.attach(Timing::new(4), false);
    b.attach(Timing::new(4), true);
    b.inject(a, 0, data(1)).unwrap();
    assert_eq!(b.run_until(1000)[1].kind, Kind::Error(Fault::Ack));
    b.attach(Timing::new(8), false);
    b.inject(a, 1000, data(1)).unwrap();
    assert_eq!(b.run_until(2000)[1].kind, Kind::Error(Fault::Stuff));
}

#[test]
fn script_and_trace() {
    use mimop::record::input::InputScript;
    let s = InputScript::from_jsonl(r#"{"tick":5,"can":{"send":{"id":2,"dlc":0}}}"#).unwrap();
    assert_eq!(
        s.events,
        InputScript::from_jsonl(&s.to_jsonl().unwrap())
            .unwrap()
            .events
    );
    let mut b = CanBus::default();
    let a = b.attach(Timing::new(4), false);
    b.inject(a, 0, data(2)).unwrap();
    assert!(vcd(&b.run_until(1024)).contains("can_rx"));
}
proptest::proptest! {
    #[test]
    fn stepping_matches_batch(ids in proptest::collection::vec(0u32..2048, 1..30)) {
        let mut b = CanBus::default();
        for id in ids {
            let node = b.attach(Timing::new(8), false);
            b.inject(node, 0, data(id)).unwrap();
            b.set_retry(node, true);
        }
        b.attach(Timing::new(8), false);
        let mut other = b.clone();
        let mut trace = vec![];
        while let Some(e) = b.step_one() {
            trace.push(e);
        }
        proptest::prop_assert_eq!(trace, other.run_until(100_000));
        proptest::prop_assert_eq!(postcard::to_allocvec(&b), postcard::to_allocvec(&other));
    }
}

// RM0390 Fig. 396. Different payloads after identical arbitration fields
// cause a bit error at the first disagreement.
#[test]
fn tied_payload_collision() {
    let mut wire = CanBus::default();
    for v in [0, 128] {
        let n = wire.attach(Timing::new(10), false);
        wire.inject(n, 0, CanFrame::data(10, false, &[v]).unwrap())
            .unwrap();
    }
    let events = wire.run_until(1000);
    assert_eq!(events[1].kind, Kind::Error(Fault::Recessive));
    let bits = events[1].levels();
    assert!(bits.len() < 45);
    assert_eq!(&bits[bits.len() - 14..bits.len() - 8], &[false; 6]);
}
