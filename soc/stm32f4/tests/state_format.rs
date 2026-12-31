use mimop::board::OpLimitPolicy;
use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_stm32f4::system::Stm32f411System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_stm32f4::state::STM32F411_STATE_SCHEMA_VERSION, 15);
    let bytes = Stm32f411System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "a4470b6ab6ee2aa685eba620f39d7d88cd19306bd99f37362eb54d5a04d7e1fe",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_stm32f4::state::STM32F411_STATE_SCHEMA_VERSION, 15);
    let mut system = Stm32f411System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.run_until(mimop::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "892ee9c3a8f1f1589fc0a4839ed72e50685c5cc0af46477318fad87bc86a373e",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(mimop_stm32f4::state::STM32F411_STATE_SCHEMA_VERSION, 15);
    let mut system = Stm32f411System::new(None);
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&(0x0800_0040u32 + 1).to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x6008u16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
    system.cpu_mut().r[0] = 0x1234_5678;
    system.cpu_mut().r[1] = 0x4000_3400;
    assert!(system.step_one());
    system.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    system.cpu_mut().set_pc(0x0800_0040);
    system.cpu_mut().r[1] = 0x4000_3404;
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
        hash, "9805443eedb0c6c86b8d74fb8ad8eb72b842c05c442a323951fcb8ec828623d7",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[path = "../../stm32-common/tests/support/glue_state.rs"]
mod stm32_glue;
use mimop_stm32f4::sleep::SleepKind;
type System = Stm32f411System;

#[test]
fn glue_payload_hash() {
    assert_eq!(mimop_stm32f4::state::STM32F411_STATE_SCHEMA_VERSION, 15);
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
        hash, "bc8d70b59d024998ee26338b8a8a3910535fd4f78ceb389f309686dba97b77c6",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn operating_limit_policy_and_warnings_round_trip() {
    let mut system = Stm32f411System::new(None);
    system
        .bus_mut()
        .load_flash(0, &0x2002_0000u32.to_le_bytes());
    system
        .bus_mut()
        .load_flash(4, &0x0800_0041u32.to_le_bytes());
    system.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
    system.reset().unwrap();
    system.set_op_limit_policy(OpLimitPolicy::Warn);
    system
        .cpu_write32(0x4002_3804, 8 | (96 << 6) | (1 << 16))
        .unwrap();
    system.cpu_write32(0x4002_3800, 1 | (1 << 24)).unwrap();
    system.cpu_write32(0x4002_3808, 2).unwrap();
    assert!(system.step_one());
    assert_eq!(system.op_limit_warnings().len(), 1);
    let bytes = system.save_state().unwrap();
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.op_limit_policy(), OpLimitPolicy::Warn);
    restored.cpu_write32(0x4002_3808, 2).unwrap();
    assert!(restored.step_one());
    assert_eq!(restored.op_limit_warnings(), system.op_limit_warnings());
}
