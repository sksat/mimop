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
        hash, "4e58be25bb3477b0a7b7bec3c42017a3e9820af0f991be0991b2875dda6aa044",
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
        hash, "0471a2d07628790f199e05ba3ec50ba559ead2d06079c4f88c9175362abe633a",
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
    system.cpu_mut().r[1] = 0x4000_5400;
    assert!(system.step_one());
    system.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    system.cpu_mut().set_pc(0x0800_0040);
    system.cpu_mut().r[1] = 0x4000_5404;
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
        hash, "ffa6df3ed49394fe44eb78af9f9476827e0d1cecbabd2936181c7a054bcd5076",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F411_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
