use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_stm32f4::{
    f446::Stm32f446System as System, f446::state::STM32F446_STATE_SCHEMA_VERSION, sleep::SleepKind,
};

#[path = "../../stm32-common/tests/support/glue_state.rs"]
mod stm32_glue;

fn check(system: &System, expected: &str) {
    assert_eq!(STM32F446_STATE_SCHEMA_VERSION, 18);
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, expected,
        "review schema version before changing the payload hash"
    );
}

#[test]
fn default_payload_hash() {
    check(
        &System::new(None),
        "4e6d98954472d64eff0826248858609a3f79a7458126e2bce3598e5a485d72ab",
    );
}

#[test]
fn exercised_payload_hash() {
    let mut system = System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.run_until(mimop::time::Tick(100));
    check(
        &system,
        "9bae0599652ac33e31b7b607258b0b998a5aed2ea7c55e279bc7301adefddca1",
    );
}

#[test]
fn lenient_payload_hash() {
    let mut system = System::new(None);
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&(0x0800_0040u32 + 1).to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x6008u16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
    system.cpu_mut().r[0] = 0x1234_5678;
    system.cpu_mut().r[1] = 0x4000_4000;
    assert!(system.step_one());
    system.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    system.cpu_mut().set_pc(0x0800_0040);
    system.cpu_mut().r[1] = 0x4000_4004;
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
    check(
        &system,
        "569ff1fd6c9beef0650c2daff90a4a91a464370086960ef9b69ccdccecac2158",
    );
}

#[test]
fn glue_payload_hash() {
    let mut system = System::new(None);
    stm32_glue::enter_hardfault(&mut system);
    for (address, value) in [
        (0xe000_ed88, 0x00f0_0000),
        (0xe000_ef34, 0x8000_0100),
        (0xe000_ef38, 0x2000_3210),
        (0xe000_ef3c, 0x0340_0000),
        (0xe000_e108, (1 << 7) | (1 << 8)),
        (0xe000_e208, 1 << 7),
        (0x4002_3894, 1 << 29),
        (0xe000_e10c, 1),
        (0xe000_e20c, 1),
        (0xe000_e460, 0xd0),
        (0xe000_e444, 0xb000_0000),
    ] {
        system.cpu_write32(address, value).unwrap();
    }
    stm32_glue::sleep_in_nmi(&mut system);
    assert_eq!(system.cpu_read32(0x4002_3894), Ok(1 << 29));
    let scs = system.snapshot().scs;
    assert_eq!(scs.nvic_enabled[3], 1);
    assert_eq!(scs.nvic_pending[3], 1);
    assert_eq!(scs.nvic_priority[96], 0xd0);
    assert_eq!(scs.cpacr, 0x00f0_0000);
    assert_eq!(scs.fpccr, 0x8000_0100);
    assert_eq!(scs.fpcar, 0x2000_3210);
    assert_eq!(scs.fpdscr, 0x0340_0000);
    assert_eq!(scs.nvic_enabled[2], 0x180);
    assert_eq!(scs.nvic_pending[2], 1 << 7);
    assert_eq!(scs.nvic_priority[71], 0xb0);
    check(
        &system,
        "40833bd158908a876a6bd7153494dc36ce5da69a009ee5a9e001378d8229f5b2",
    );
}
