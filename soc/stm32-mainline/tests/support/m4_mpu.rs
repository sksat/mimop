use super::{System, new};
use essiun_core::{state::SaveState, time::Tick};

const TYPE: u32 = 0xe000_ed90;
const CTRL: u32 = TYPE + 4;
const RNR: u32 = TYPE + 8;
const RBAR: u32 = TYPE + 12;
const RASR: u32 = TYPE + 16;
const CFSR: u32 = 0xe000_ed28;
const RAM: u32 = 0x2000_0000;
const CODE: u32 = 0x0800_0100;

fn program(words: &[u16]) -> System {
    let mut s = new();
    for (offset, value) in [(0, RAM + 0x1000), (4, CODE + 1), (16, CODE + 0x101)] {
        s.bus_mut().load_flash(offset, &value.to_le_bytes());
    }
    for (i, w) in words.iter().enumerate() {
        s.bus_mut().load_flash(0x100 + i * 2, &w.to_le_bytes());
    }
    s.bus_mut().load_flash(0x200, &0x235au16.to_le_bytes()); // movs r3, #90
    s.reset().unwrap();
    s.cpu_write32(CFSR - 4, 1 << 16).unwrap();
    s
}

fn region(s: &mut System, n: u32, base: u32, attr: u32) {
    s.cpu_write32(RBAR, base | 16 | n).unwrap();
    s.cpu_write32(RASR, attr).unwrap();
}

#[test]
fn eight_unified_regions_survive_restore() {
    let mut s = program(&[0xbf00]);
    assert_eq!(s.cpu_read32(TYPE), Ok(0x800));
    for n in 0..8 {
        region(&mut s, n, RAM + n * 32, 0x0300_0009);
    }
    s.cpu_write32(CTRL, 5).unwrap();
    let mut restored = new();
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(restored.cpu_read32(CTRL), Ok(5));
    assert_eq!(restored.cpu_read32(RNR), Ok(7));
    for n in 0..8 {
        restored.cpu_write32(RNR, n).unwrap();
        assert_eq!(restored.cpu_read32(RBAR), Ok(RAM + n * 32 + n));
        assert_eq!(restored.cpu_read32(RASR), Ok(0x0300_0009));
    }
}

#[test]
fn invalid_selectors_halt_without_aliasing() {
    for (reg, value, reason) in [(RNR, 8, "RNR"), (RBAR, RAM | 31, "RBAR.REGION")] {
        let mut s = program(&[0x6001]); // str r1, [r0]
        s.cpu_write32(RNR, 3).unwrap();
        s.cpu_mut().r[..2].copy_from_slice(&[reg, value]);
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains(reason));
        assert_eq!(s.cpu_read32(RNR), Ok(3));
        assert_eq!(s.cpu_read32(RBAR), Ok(3));
    }
}

#[test]
fn privileged_background_and_memmanage_handler() {
    for user in [false, true] {
        let mut s = program(&[0x6801]); // ldr r1, [r0]
        region(&mut s, 0, CODE, 0x0300_0009);
        region(&mut s, 1, RAM + 0xfe0, 0x0300_0009);
        s.cpu_write32(RAM, 42).unwrap();
        s.cpu_write32(CTRL, 5).unwrap();
        s.cpu_mut().r[0] = RAM;
        s.cpu_mut().set_control(user as u8);
        assert!(s.step_one(), "{:?}", s.halt_reason());
        if user {
            assert_eq!(s.cpu().exception_number, 4);
            assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
            assert_eq!(s.cpu_read32(CFSR + 12), Ok(RAM));
            assert!(s.step_one());
            assert_eq!(s.cpu().r[3], 90);
        } else {
            assert_eq!(s.cpu().r[1], 42);
            assert_eq!(s.cpu_read32(CFSR), Ok(0));
        }
    }
}

#[test]
fn enabling_xn_ends_batch_before_next_fetch() {
    let mut s = program(&[0x6001, 0x2201]);
    region(&mut s, 7, CODE, 0x1300_0009);
    s.cpu_mut().r[..2].copy_from_slice(&[CTRL, 5]);
    let mut batch = new();
    batch.restore_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..3 {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    batch.run_until(Tick(3));
    assert_eq!(s.cpu_read32(CFSR), Ok(1));
    assert_eq!(s.cpu().exception_number, 4);
    assert_eq!(s.cpu().r[2], 0);
    assert_eq!(s.cpu().r[3], 90);
    assert!(s.save_state().unwrap() == batch.save_state().unwrap());
}

#[test]
fn checked_batch_tracks_faultmask_and_hfnmiena() {
    // CPSID F, LDR, CPSIE F, LDR must use different execution priorities.
    let mut s = program(&[0xbf00, 0xb671, 0x6801, 0xb661, 0x6802]);
    s.cpu_write32(RAM, 42).unwrap();
    region(&mut s, 2, RAM, 9);
    s.cpu_write32(CTRL, 5).unwrap();
    s.cpu_mut().r[0] = RAM;
    let mut batch = new();
    batch.restore_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..5 {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    batch.run_until(Tick(5));
    assert_eq!(s.cpu().r[1], 42);
    assert_eq!(s.cpu().r[2], 0);
    assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
    assert!(batch.batched_ticks() >= 2);
    assert!(s.save_state().unwrap() == batch.save_state().unwrap());

    let mut s = program(&[0x6801]);
    region(&mut s, 2, RAM, 9);
    s.cpu_write32(CTRL, 7).unwrap();
    s.cpu_mut().faultmask = true;
    s.cpu_mut().r[0] = RAM;
    s.step_one();
    assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
}

#[test]
fn exception_frame_permissions() {
    for returning in [false, true] {
        let mut s = program(&[0xdf00]);
        s.bus_mut().load_flash(44, &(CODE + 0x121).to_le_bytes());
        s.bus_mut().load_flash(0x220, &0x4770u16.to_le_bytes()); // bx lr
        s.cpu_mut().set_sp_process(RAM + 32);
        s.cpu_mut().set_control(2);
        s.cpu_write32(CTRL, 5).unwrap();
        if returning {
            assert!(s.step_one());
            assert_eq!(s.cpu().exception_number, 11);
        }
        region(&mut s, 1, RAM, 9);
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.cpu_read32(CFSR), Ok(if returning { 8 } else { 16 }));
    }
}

#[test]
fn executable_bus_hole_is_an_instruction_bus_fault() {
    let mut s = program(&[0xbf00]);
    s.bus_mut().load_flash(12, &(CODE + 0x101).to_le_bytes());
    region(&mut s, 1, 0xb000_0000, 0x0300_0009);
    s.cpu_write32(CTRL, 5).unwrap();
    s.cpu_mut().set_pc(0xb000_0000);
    assert!(s.step_one(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu_read32(CFSR), Ok(1 << 8));
}

#[test]
fn systick_poll_proof_requires_disabled_mpu() {
    for enabled in [false, true] {
        let mut s = program(&[0x6808, 0xe7fd]);
        s.cpu_mut().r[1] = 0xe000_e010;
        s.cpu_write32(0xe000_e014, 0xffff).unwrap();
        s.cpu_write32(0xe000_e010, 5).unwrap();
        if enabled {
            s.cpu_write32(CTRL, 5).unwrap();
        }
        s.run_until(Tick(512));
        assert!(s.halt_reason().is_none());
        if enabled {
            assert_eq!(s.poll_proof_attempts(), 0);
            assert_eq!(s.poll_ff_ticks(), 0);
        } else {
            assert!(s.poll_ff_ticks() > 0);
        }
    }
}

#[test]
fn previous_schema_is_rejected_before_reading_payload() {
    use essiun_core::state::{StateError, StateMeta, encode_state, peek_state_header};
    let mut s = new();
    let header = peek_state_header(&s.save_state().unwrap()).unwrap();
    let expected = header.schema_version;
    let actual = expected - 1;
    let bytes = encode_state(
        StateMeta {
            id: &header.id,
            variant: &header.variant,
            schema_version: actual,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(
        matches!(s.restore_state(&bytes), Err(StateError::SchemaMismatch {expected: e, actual: a}) if e == expected && a == actual)
    );
}

#[test]
fn guest_mpu_toggle_selects_stack_permissions_at_svc() {
    for enabled in [false, true] {
        // Enable privileged background access, then write CTRL again before SVC.
        let mut s = program(&[0x6001, 0x6002, 0xdf00]);
        s.bus_mut().load_flash(44, &(CODE + 0x121).to_le_bytes());
        s.cpu_mut().set_sp_process(RAM + 32);
        s.cpu_mut().set_control(2);
        region(&mut s, 1, RAM, 9);
        s.cpu_mut().r[..3].copy_from_slice(&[CTRL, 5, if enabled { 5 } else { 0 }]);
        let mut batch = new();
        batch.restore_state(&s.save_state().unwrap()).unwrap();
        for _ in 0..3 {
            assert!(s.step_one(), "{:?}", s.halt_reason());
        }
        batch.run_until(Tick(3));
        assert_eq!(s.cpu_read32(CFSR), Ok(if enabled { 16 } else { 0 }));
        if !enabled {
            assert_eq!(s.cpu().exception_number, 11);
        }
        assert!(s.save_state().unwrap() == batch.save_state().unwrap());
    }
}
include!("mpu_limits.rs");
use super::FLASH_SIZE;
include!("mpu_windows.rs");
use super::UNMODELLED;
