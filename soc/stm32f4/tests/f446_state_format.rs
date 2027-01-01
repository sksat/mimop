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
        "934206f26466da723b7613c6fa4c29960b33c454e98255388243d69d925639ed",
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
        "1963a9f19a3252c201735fc82e8d1df12e41f1f65af41f7e4772c87e021dbcba",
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
    system.cpu_mut().r[1] = 0x4000_6000;
    assert!(system.step_one());
    system.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    system.cpu_mut().set_pc(0x0800_0040);
    system.cpu_mut().r[1] = 0x4000_6004;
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
        "9c6602386147fde7ed15508f4405fab97fd17bfa061cc9ed778cd9081e688313",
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
        "c5e1406ee510290f85ed6969f9874c0cc8b67e682272a73ef5933bd7ea385406",
    );
}
