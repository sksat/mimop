mod common;
use common::*;
use essiun_core::time::Tick;
use essiun_stm32h743::usart::UsartId::{self, Usart3};
#[test]
fn deadlines_follow_frame_changes_and_reset() {
    let mut s = program(&[0xe7fe]);
    serial(&mut s, 13);
    for tick in 0..3500 {
        match tick {
            1 => s.cpu_write32(U + 40, 65).unwrap(),
            10 => assert!(s.bus_mut().usart_mut(Usart3).push_rx(42, Tick(15))),
            500 => s.cpu_write32(R + 24, 8).unwrap(),
            1500 => s.cpu_write32(R + 24, 0).unwrap(),
            _ => (),
        }
        let fresh = UsartId::ALL
            .into_iter()
            .filter_map(|id| s.bus().usart(id).next_event())
            .min();
        assert_eq!(s.bus().next_event(), fresh);
        assert!(s.step_one());
    }
    s.cpu_write32(U + 40, 66).unwrap();
    let due = s.bus().next_event().unwrap();
    assert_eq!(s.fork().unwrap().bus().next_event(), Some(due));
    s.reset().unwrap();
    assert_eq!(s.bus().next_event(), None);
    assert_eq!(s.bus_mut().usart_mut(Usart3).take_tx().len(), 1);
}
