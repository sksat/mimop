use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32l476::system::Stm32l476System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32l476::state::STM32L476_STATE_SCHEMA_VERSION, 4);
    let bytes = Stm32l476System::new(true).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "01995b00d32f30fc05ea06df20b06e3fa390b10dc76165d76b6763c5bbacd332",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32L476_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn rejected_restore_is_atomic() {
    let mut s = Stm32l476System::new(false);
    let before = s.save_state().unwrap();
    assert!(s.restore_state(&before[..before.len() - 1]).is_err());
    assert!(before == s.save_state().unwrap());
}

#[test]
fn active_timer_and_both_selectors_round_trip() {
    use essiun_core::time::Tick;
    use essiun_stm32l476::memory_map::*;
    let mut s = Stm32l476System::new(false);
    s.bus_mut().load_flash(0, &[0xfe, 0xe7]);
    for (a, v) in [
        (RCC_BASE + 0x48, 3),
        (DMA1_BASE + 0xa8, 0x1234567),
        (DMA2_BASE + 0xa8, 0x7654321),
        (RCC_BASE + 0x58, 1),
        (TIM2_BASE + 44, 100),
        (TIM2_BASE + 12, 1),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(77));
    let mut b = Stm32l476System::new(true);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(b.bus().next_event(), Some(Tick(101)));
    assert_eq!(b.cpu_read32(DMA1_BASE + 0xa8), Ok(0x1234567));
    assert_eq!(b.cpu_read32(DMA2_BASE + 0xa8), Ok(0x7654321));
    b.run_until(Tick(101));
    s.run_until(Tick(101));
    assert!(b.save_state().unwrap() == s.save_state().unwrap());
}
