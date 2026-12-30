//! Boot ROM HLE reached through the real M33 fetch/decode path: the SDK's
//! `rom_func_lookup_inline` loads a well-known halfword pointer from ROM and
//! calls it with `(code, mask)` (pico-sdk `pico_bootrom`).

use mimop_rp2350::bootrom;
use mimop_rp2350::system::{CpuCore, Rp2350System};

fn run_lookup(code: u16, mask: u16, entry: bool) -> u32 {
    let mut sys = Rp2350System::new();
    // ldrh from 0x16 (val helper) or 0x18 (entry helper).
    let load_ptr = if entry {
        assert_eq!(bootrom::LOOKUP_ENTRY_ADDR & 1, 1);
        0x8B1B_u16
    } else {
        assert_eq!(bootrom::LOOKUP_VAL_ADDR & 1, 1);
        0x8ADB
    };
    // movs r3,#0 ; ldrh r3,[r3,#well_known] ; ldr r0,[pc,#4] ; movs r1,#mask
    // blx r3 ; bkpt #0 ; .word code
    let stream = [
        0x2300_u16,
        load_ptr,
        0x4801,
        0x2100 | mask,
        0x4798,
        0xBE00,
        code,
        0,
    ];
    let mut bytes = Vec::with_capacity(stream.len() * 2);
    for hw in stream {
        bytes.extend_from_slice(&hw.to_le_bytes());
    }
    sys.bus.sram_mut().load(0x2000_0000, &bytes);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        panic!("ARM core required");
    };
    state.reg.set_pc(0x2000_0000);
    state.reg.set_sp_main(0x2008_0000);

    for _ in 0..500 {
        if !sys.step_one() {
            break;
        }
    }
    assert!(
        sys.is_halted(),
        "lookup did not retire the BKPT: {:?}",
        sys.halt_reason()
    );
    match &sys.core0 {
        CpuCore::Arm(state) => state.reg.r[0],
        CpuCore::RiscV(_) => panic!("ARM core required"),
    }
}

#[test]
fn lookup_sr_returns_a_thumb_pointer_into_rom() {
    let found = run_lookup(0x5253, 4, false);
    assert_eq!(found, bootrom::STATE_RESET_ADDR);
    assert_eq!(found & 1, 1, "SDK does `bx` on the lookup result");
    assert!(
        found < bootrom::ROM_SIZE as u32,
        "pointer must be inside ROM"
    );
}

#[test]
fn lookup_sr_matches_nonsec_request_instead_of_faulting() {
    // TT never reports S=1 in this emulator, so the SDK asks with NONSEC.
    // Silicon has no 'SR' in its NONSEC table; the HLE table advertises both.
    let found = run_lookup(0x5253, 0x10, false);
    assert_eq!(found, bootrom::STATE_RESET_ADDR);
}

#[test]
fn lookup_returns_null_for_unknown_code_and_wrong_flags() {
    assert_eq!(run_lookup(0x9999, 4, false), 0);
    assert_eq!(run_lookup(0x5253, bootrom::RT_FLAG_DATA, false), 0);
    assert_eq!(run_lookup(0, 4, false), 0, "terminator must never match");
}

#[test]
fn lookup_entry_returns_the_value_field_address() {
    let addr = run_lookup(0x5253, 4, true);
    assert_eq!(addr, bootrom::ROM_TABLE_ADDR as u32 + 4);
    assert_eq!(run_lookup(0x9999, 4, true), 0);
}

#[test]
fn unsupported_get_sys_info_flags_halt_with_function_name() {
    let addr = run_lookup(
        u16::from_le_bytes(*b"GS"),
        bootrom::RT_FLAG_FUNC_ARM_NONSEC,
        false,
    );
    assert_ne!(addr, 0);
    let mut sys = Rp2350System::new();
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.set_pc(addr & !1);
    for _ in 0..4 {
        if !sys.step_one() {
            break;
        }
    }
    assert!(sys.halt_reason().unwrap().contains("'GS' (get_sys_info)"));
}

#[test]
fn chip_info_returns_package_and_blank_device_id() {
    let addr = run_lookup(
        u16::from_le_bytes(*b"GS"),
        bootrom::RT_FLAG_FUNC_ARM_SEC,
        false,
    );
    let out = 0x2000_1000;
    for size in [3, 4, 9] {
        let mut sys = Rp2350System::new();
        sys.bus.sram_mut().load(out, &[0xaa; 20]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.set_pc(addr & !1);
        state.reg.set_lr(0x2000_0001);
        state.reg.r[..3].copy_from_slice(&[out, size, 1]);
        for _ in 0..20 {
            assert!(sys.step_one());
            let CpuCore::Arm(state) = &sys.core0 else {
                unreachable!()
            };
            if state.reg.pc() == 0x2000_0000 {
                break;
            }
        }
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(state.reg.pc(), 0x2000_0000);
        let mut expected = [0xaa; 20];
        if size < 4 {
            assert_eq!(state.reg.r[0] as i32, -13);
        } else {
            assert_eq!(state.reg.r[0], 4);
            expected[..16].fill(0);
            expected[0] = 1;
            expected[4] = 1;
        }
        assert_eq!(&sys.bus.sram().as_slice()[0x1000..0x1014], &expected);
    }
}
