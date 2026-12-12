use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32f446::{
    Stm32f446System as System, sleep::SleepKind, state::STM32F446_STATE_SCHEMA_VERSION,
};

#[path = "../../stm32-mainline/tests/support/glue_state.rs"]
mod stm32_glue;

fn check(system: &System, expected: &str) {
    assert_eq!(STM32F446_STATE_SCHEMA_VERSION, 1);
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
        "7942b8f0c25e9b05d456e036537e9ed78a22b47c7a01686cebf640c5970c2a02",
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
    system.run_until(essiun_core::time::Tick(100));
    check(
        &system,
        "20014051e0a169d01f3e6d12a318e4fbdd47c36004212c4acb452e0b652522bd",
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
    check(
        &system,
        "29152da377bec3269570e66543f88ff3dc066bb21937cab8035aaf721a603317",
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
        "36a199569b774a6ee3e80db761af2bdf3134e2b6b810e4763a7abd7a286a2dc3",
    );
}
