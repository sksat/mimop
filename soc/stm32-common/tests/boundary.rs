use mimop::time::Tick;
use mimop_stm32_common::boundary::{Deadlines, sample_lines};

#[test]
fn replacing_one_of_two_simultaneous_events_preserves_the_other() {
    let events = Deadlines::<3>::default();
    events.refresh(|i| Some(Tick([4, 8, 4][i])));
    assert_eq!(events.next(), Some(Tick(4)));
    events.invalidate(1);
    events.refresh(|i| {
        assert_eq!(i, 0);
        Some(Tick(12))
    });
    assert_eq!(events.next(), Some(Tick(4)));
    events.update(2, None);
    assert_eq!(events.next(), Some(Tick(8)));
    events.update(1, None);
    assert_eq!(events.next(), Some(Tick(12)));
    events.update(0, None);
    assert_eq!(events.next(), None);
    assert!(!events.refresh(|_| panic!("clean instance queried")));
}

#[test]
fn held_lines_are_reasserted_without_querying_clean_sources() {
    let mut sampled = Vec::new();
    let active = sample_lines(
        &[11, 12, 13, 14],
        0b0110,
        0b0011,
        |i| match i {
            1 => false,
            2 => true,
            _ => panic!("clean instance queried"),
        },
        |irq, high| sampled.push((irq, high)),
    );
    assert_eq!(sampled, [(11, true), (12, false), (13, true)]);
    assert_eq!(active, 0b0101);
}
