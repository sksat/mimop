use mimop::time::Tick;
use mimop_stm32h743::{
    Part,
    system::Stm32h743System,
    usart::{UsartId::Usart3, WireEvent},
};
#[test]
fn cube_uart() {
    let Some(elf) = mimop_testkit::firmware::build_h743_cube_uart(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    for part in [Part::H743, Part::H753] {
        let mut s = Stm32h743System::with_part(part, None);
        s.load_elf(&elf).unwrap();
        s.bus_mut().usart_mut(Usart3).observe_wire();
        s.run_until(Tick(100_000));
        assert_eq!(s.halt_reason(), None);
        let frames = s.take_tx(Usart3);
        assert_eq!(frames.iter().map(|f| f.data).collect::<Vec<_>>(), [72, 73]);
        let events = s.bus_mut().usart_mut(Usart3).take_wire_events();
        assert!(events.contains(&WireEvent::De(Tick(frames[1].end.0 + 12), false)));
    }
}
