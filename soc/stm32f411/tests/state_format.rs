use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32f411::system::Stm32f411System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32f411::state::STM32F411_STATE_SCHEMA_VERSION, 3);
    let bytes = Stm32f411System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "162cec9ae535e5ed4e3267c50801eee64857a1ac3c4d89c49ada9a9b1e8d1afd",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_stm32f411::state::STM32F411_STATE_SCHEMA_VERSION, 3);
    let mut system = Stm32f411System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.run_until(essiun_core::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "813beb1b0fbd18e27ecf6b65cc2c081105ea3dc0fe01f54b25982e29573a5920",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(essiun_stm32f411::state::STM32F411_STATE_SCHEMA_VERSION, 3);
    let mut system = Stm32f411System::new(None);
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&(0x0800_0040u32 + 1).to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x6008u16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.set_mmio_policy(essiun_core::board::MmioPolicy::Lenient);
    system.cpu_mut().r[0] = 0x1234_5678;
    system.cpu_mut().r[1] = 0x4000_2800;
    assert!(system.step_one());
    system.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    system.cpu_mut().set_pc(0x0800_0040);
    system.cpu_mut().r[1] = 0x4000_2804;
    assert!(system.step_one());
    let warnings = system.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("first access: write"))
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("first access: read"))
    );
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c81873970b5433c46a75d8e42acb1487f7aea7e9bdecbd62c11519e101eb1f16",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[path = "../../stm32-mainline/tests/support/glue_state.rs"]
mod stm32_glue;
use essiun_stm32f411::sleep::SleepKind;
type System = Stm32f411System;

#[test]
fn glue_payload_hash() {
    assert_eq!(essiun_stm32f411::state::STM32F411_STATE_SCHEMA_VERSION, 3);
    let mut system = Stm32f411System::new(None);
    stm32_glue::enter_hardfault(&mut system);
    for (address, value) in [
        (0xe000_ed88, 0x00f0_0000),
        (0xe000_ef34, 0x8000_0100),
        (0xe000_ef38, 0x2000_3210),
        (0xe000_ef3c, 0x0340_0000),
        (0xe000_e108, (1 << 7) | (1 << 8)),
        (0xe000_e208, 1 << 7),
        (0xe000_e444, 0xb000_0000),
    ] {
        system.cpu_write32(address, value).unwrap();
    }
    stm32_glue::sleep_in_nmi(&mut system);
    let scs = system.snapshot().scs;
    assert_eq!(scs.cpacr, 0x00f0_0000);
    assert_eq!(scs.fpccr, 0x8000_0100);
    assert_eq!(scs.fpcar, 0x2000_3210);
    assert_eq!(scs.fpdscr, 0x0340_0000);
    assert_eq!(scs.nvic_enabled[2], 0x180);
    assert_eq!(scs.nvic_pending[2], 1 << 7);
    assert_eq!(scs.nvic_priority[71], 0xb0);
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "3a1a7677394df20d7592401488aa66bad84373c6f9222985e20fd37eefee65c7",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
