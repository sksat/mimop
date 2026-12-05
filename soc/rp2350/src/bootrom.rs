//! High-level emulation of the RP2350 boot ROM's public function table.
//!
//! Datasheet §5.4.1 (Table 464) fixes the ROM's well-known pointers at
//! 0x10..0x18; the pico SDK's `rom_func_lookup_inline` loads the helper at
//! 0x16 and calls it with a table code and a `RT_FLAG_*` mask.
//!
//! Deviations from silicon, deliberate:
//!
//! - Words 0x0..0xF stay zero. We never execute the boot ROM: firmware is
//!   entered with PC/SP/VTOR already set up, and existing fault tests rely
//!   on an unvectored fault locking up when VTOR = 0.
//! - `bootrom_state_reset` executes Thumb stores to release BOOTRAM locks
//!   for `STATE_RESET_GLOBAL_STATE`. Other ROM state is not modelled.
//! - TrustZone is not modelled, so TT never reports S=1 and the SDK looks
//!   functions up with `RT_FLAG_FUNC_ARM_NONSEC`. On silicon the Non-secure
//!   table has no `bootrom_state_reset`; the HLE table advertises ARM_SEC |
//!   ARM_NONSEC on that entry so runtime init can proceed. This is an
//!   explicit leniency, not a claim about the real table.
//!
//! Unimplemented Arm functions resolve to distinct BKPT stubs for diagnostics.

use essiun_rp_common::bus::SimpleBus;

/// Size of the RP2350 boot ROM window (datasheet §10.9).
pub const ROM_SIZE: usize = 32 * 1024;
/// Address of the ROM function table.
pub const ROM_TABLE_ADDR: u16 = 0x0200;
const STUB_OFFSET: usize = 0x0400;

// SDK bootrom_constants.h function codes; datasheet §5.4.6 Arm availability.
const ARM_FUNCTIONS: &[([u8; 2], &str)] = &[
    (*b"SR", "bootrom_state_reset"),
    (*b"CX", "flash_enter_cmd_xip"),
    (*b"EX", "flash_exit_xip"),
    (*b"FC", "flash_flush_cache"),
    (*b"IF", "connect_internal_flash"),
    (*b"RE", "flash_range_erase"),
    (*b"RP", "flash_range_program"),
    (*b"AB", "pick_ab_partition"),
    (*b"CI", "chain_image"),
    (*b"EB", "explicit_buy"),
    (*b"FA", "flash_runtime_to_storage_addr"),
    (*b"FO", "flash_op"),
    (*b"GB", "get_b_partition"),
    (*b"GP", "get_partition_table_info"),
    (*b"GS", "get_sys_info"),
    (*b"GU", "get_uf2_target_partition"),
    (*b"LP", "load_partition_table"),
    (*b"OA", "otp_access"),
    (*b"RA", "flash_reset_address_trans"),
    (*b"RB", "reboot"),
    (*b"RC", "set_rom_callback"),
    (*b"SC", "secure_call"),
    (*b"SP", "set_ns_api_permission"),
    (*b"XM", "flash_select_xip_read_mode"),
    (*b"VB", "validate_ns_buffer"),
];

/// Identify a ROM BKPT stub by its fetch address.
pub fn unimplemented_function_at(pc: u32) -> Option<([u8; 2], &'static str)> {
    ARM_FUNCTIONS
        .iter()
        .enumerate()
        .find_map(|(index, &(code, name))| {
            (index != 0 && pc == (STUB_OFFSET + index * 2) as u32).then_some((code, name))
        })
}
/// Thumb pointer stored at 0x16 for `rom_table_lookup_val`.
pub const LOOKUP_VAL_ADDR: u16 = 0x0081;
/// Thumb pointer stored at 0x18 for `rom_table_lookup_entry`.
pub const LOOKUP_ENTRY_ADDR: u16 = 0x00C1;
/// Thumb address of `bootrom_state_reset` (the table's value field).
pub const STATE_RESET_ADDR: u32 = 0x0101;
/// `RT_FLAG_FUNC_ARM_SEC` (`bootrom_constants.h`).
pub const RT_FLAG_FUNC_ARM_SEC: u16 = 0x0004;
/// `RT_FLAG_FUNC_ARM_NONSEC` (`bootrom_constants.h`).
pub const RT_FLAG_FUNC_ARM_NONSEC: u16 = 0x0010;
/// `RT_FLAG_DATA` (`bootrom_constants.h`).
pub const RT_FLAG_DATA: u16 = 0x0040;
/// `ROM_FUNC_BOOTROM_STATE_RESET` = `ROM_TABLE_CODE('S', 'R')`.
pub const ROM_FUNC_BOOTROM_STATE_RESET: u16 = 0x5253;

const TABLE_OFFSET: usize = ROM_TABLE_ADDR as usize;
const LOOKUP_VAL_OFFSET: usize = (LOOKUP_VAL_ADDR & !1) as usize;
const LOOKUP_ENTRY_OFFSET: usize = (LOOKUP_ENTRY_ADDR & !1) as usize;
const STATE_RESET_OFFSET: usize = (STATE_RESET_ADDR & !1) as usize;

// Hand-assembled Thumb code. Each line is one instruction (mnemonic on the
// right); the assembler-equivalence unit test checks these encodings against
// `arm-none-eabi-as`. `r0` = code, `r1` = RT_FLAG mask. The literal at +4 is
// the table address (LDR reads align(PC+4), so offset 4 is word 0).
const LOOKUP_VAL_CODE: &[u16] = &[
    0x4A00, // ldr  r2, [pc, #0]      ; r2 = table
    0xE006, // b.n  check
    0x0200, // table address (low half)
    0x0000, // table address (high half)
    0x6850, // ldr  r0, [r2, #4]      ; found: value
    0x4770, // bx   lr
    0x2000, // movs r0, #0            ; not found: NULL
    0x4770, // bx   lr
    0x3208, // adds r2, #8            ; next entry
    0x8813, // ldrh r3, [r2, #0]      ; check: code
    0x2B00, // cmp  r3, #0            ; terminator
    0xD0F9, // beq.n not_found
    0x4283, // cmp  r3, r0
    0xD1F9, // bne.n next
    0x8853, // ldrh r3, [r2, #2]      ; flags
    0x400B, // ands r3, r1
    0x2B00, // cmp  r3, #0
    0xD0F3, // beq.n not_found
    0xE7F0, // b.n  found
];

const LOOKUP_ENTRY_CODE: &[u16] = &[
    0x4A00, // ldr  r2, [pc, #0]      ; r2 = table
    0xE006, // b.n  check
    0x0200, // table address (low half)
    0x0000, // table address (high half)
    0x1D10, // adds r0, r2, #4        ; found: &entry.value
    0x4770, // bx   lr
    0x2000, // movs r0, #0            ; not found: NULL
    0x4770, // bx   lr
    0x3208, // adds r2, #8            ; next entry
    0x8813, // ldrh r3, [r2, #0]      ; check: code
    0x2B00, // cmp  r3, #0            ; terminator
    0xD0F9, // beq.n not_found
    0x4283, // cmp  r3, r0
    0xD1F9, // bne.n next
    0x8853, // ldrh r3, [r2, #2]      ; flags
    0x400B, // ands r3, r1
    0x2B00, // cmp  r3, #0
    0xD0F3, // beq.n not_found
    0xE7F0, // b.n  found
];

// The ROM routine releases each BOOTLOCK through the same MMIO path used by
// firmware. Only bit 2 of `r0` (STATE_RESET_GLOBAL_STATE) has modelled state.
const STATE_RESET_CODE: &[u16] = &[
    0x2104, // movs r1, #4
    0x4208, // tst  r0, r1
    0xD009, // beq  done
    0x4A05, // ldr  r2, bootram_addr
    0x2300, // movs r3, #0
    0x6013, // str  r3, [r2, #0]
    0x6053, // str  r3, [r2, #4]
    0x6093, // str  r3, [r2, #8]
    0x60D3, // str  r3, [r2, #12]
    0x6113, // str  r3, [r2, #16]
    0x6153, // str  r3, [r2, #20]
    0x6193, // str  r3, [r2, #24]
    0x61D3, // str  r3, [r2, #28]
    0x4770, // done: bx lr
    0x080C, // bootram_addr: .word 0x400e080c
    0x400E,
];

const fn put_u16(rom: &mut [u8; ROM_SIZE], off: usize, value: u16) {
    rom[off] = value as u8;
    rom[off + 1] = (value >> 8) as u8;
}

const fn put_u32(rom: &mut [u8; ROM_SIZE], off: usize, value: u32) {
    put_u16(rom, off, value as u16);
    put_u16(rom, off + 2, (value >> 16) as u16);
}

const fn put_code(rom: &mut [u8; ROM_SIZE], off: usize, code: &[u16]) {
    let mut i = 0;
    while i < code.len() {
        put_u16(rom, off + i * 2, code[i]);
        i += 1;
    }
}

const fn build_rom() -> [u8; ROM_SIZE] {
    let mut rom = [0u8; ROM_SIZE];
    // Table 464 well-known pointers. Words 0x0..0xF are left zero.
    rom[0x10] = b'M';
    rom[0x11] = b'u';
    rom[0x12] = 0x02;
    rom[0x13] = 4; // Appendix C.3 identifies A4 by this byte.
    put_u16(&mut rom, 0x14, ROM_TABLE_ADDR);
    put_u16(&mut rom, 0x16, LOOKUP_VAL_ADDR);
    put_u16(&mut rom, 0x18, LOOKUP_ENTRY_ADDR);

    let mut index = 0;
    while index < ARM_FUNCTIONS.len() {
        let code = ARM_FUNCTIONS[index].0;
        let off = TABLE_OFFSET + index * 8;
        put_u16(&mut rom, off, u16::from_le_bytes(code));
        put_u16(
            &mut rom,
            off + 2,
            RT_FLAG_FUNC_ARM_SEC | RT_FLAG_FUNC_ARM_NONSEC,
        );
        let ptr = if index == 0 {
            STATE_RESET_ADDR
        } else {
            (STUB_OFFSET + index * 2) as u32 | 1
        };
        put_u32(&mut rom, off + 4, ptr);
        if index != 0 {
            put_u16(&mut rom, STUB_OFFSET + index * 2, 0xbe00 | index as u16);
        }
        index += 1;
    }

    put_code(&mut rom, LOOKUP_VAL_OFFSET, LOOKUP_VAL_CODE);
    put_code(&mut rom, LOOKUP_ENTRY_OFFSET, LOOKUP_ENTRY_CODE);
    put_code(&mut rom, STATE_RESET_OFFSET, STATE_RESET_CODE);
    rom
}

/// The 32 KiB boot ROM image installed into the ROM region at construction.
// A const (not a static) keeps one image definition for both installation
// and the assembler-equivalence test; the 32 KiB copy only happens once.
#[allow(clippy::large_const_arrays)]
pub const ROM_IMAGE: [u8; ROM_SIZE] = build_rom();

/// Install the HLE image. The region is read-only to the CPU; loading at
/// construction time keeps every ELF load path unchanged.
pub fn install(bus: &mut SimpleBus) {
    install_variant(bus, essiun_rp_common::errata::ChipVariant::rp2350_default());
}

pub fn install_variant(bus: &mut SimpleBus, variant: essiun_rp_common::errata::ChipVariant) {
    bus.rom_mut().load(0, &ROM_IMAGE);
    bus.rom_mut().load(0x13, &[variant.bootrom_version()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(rom: &[u8], off: usize) -> u16 {
        u16::from_le_bytes(rom[off..off + 2].try_into().unwrap())
    }

    #[test]
    fn well_known_pointers_and_zero_vectors() {
        assert_eq!(&ROM_IMAGE[0..16], &[0; 16]);
        assert_eq!(&ROM_IMAGE[0x10..0x14], b"Mu\x02\x04");
        assert_eq!(u16_at(&ROM_IMAGE, 0x14), ROM_TABLE_ADDR);
        assert_eq!(u16_at(&ROM_IMAGE, 0x16), LOOKUP_VAL_ADDR);
        assert_eq!(u16_at(&ROM_IMAGE, 0x18), LOOKUP_ENTRY_ADDR);
        assert_eq!(u16_at(&ROM_IMAGE, 0x16) & 1, 1, "SDK does `bx` on it");
        assert_eq!(u16_at(&ROM_IMAGE, 0x18) & 1, 1);
        assert_eq!(u16_at(&ROM_IMAGE, STATE_RESET_OFFSET), 0x2104);
    }

    #[test]
    fn table_has_arm_functions_and_a_terminator() {
        assert_eq!(
            u16_at(&ROM_IMAGE, TABLE_OFFSET),
            ROM_FUNC_BOOTROM_STATE_RESET
        );
        assert_eq!(
            u16_at(&ROM_IMAGE, TABLE_OFFSET + 2),
            RT_FLAG_FUNC_ARM_SEC | RT_FLAG_FUNC_ARM_NONSEC
        );
        assert_eq!(
            u32::from_le_bytes(
                ROM_IMAGE[TABLE_OFFSET + 4..TABLE_OFFSET + 8]
                    .try_into()
                    .unwrap()
            ),
            STATE_RESET_ADDR
        );
        let expected = [
            "CX", "EX", "FC", "IF", "RE", "RP", "AB", "CI", "EB", "FA", "FO", "GB", "GP", "GS",
            "GU", "LP", "OA", "RA", "RB", "RC", "SC", "SP", "SR", "XM", "VB",
        ];
        let mut found = Vec::new();
        for off in (TABLE_OFFSET..).step_by(8) {
            let code = u16_at(&ROM_IMAGE, off);
            if code == 0 {
                break;
            }
            found.push(String::from_utf8(code.to_le_bytes().to_vec()).unwrap());
            assert_eq!(
                u16_at(&ROM_IMAGE, off + 2),
                RT_FLAG_FUNC_ARM_SEC | RT_FLAG_FUNC_ARM_NONSEC
            );
            let ptr = u32::from_le_bytes(ROM_IMAGE[off + 4..off + 8].try_into().unwrap());
            assert_eq!(ptr & 1, 1);
            assert!((ptr as usize) < ROM_SIZE);
        }
        found.sort();
        let mut expected = expected.to_vec();
        expected.sort();
        assert_eq!(found, expected);
        for data_code in ["GR", "FD", "PT", "XF"] {
            let code = u16::from_le_bytes(data_code.as_bytes().try_into().unwrap());
            assert!(
                !(TABLE_OFFSET..TABLE_OFFSET + found.len() * 8)
                    .step_by(8)
                    .any(|off| u16_at(&ROM_IMAGE, off) == code)
            );
        }
    }

    const ASM: &str = r#"
        .syntax unified
        .cpu cortex-m33
        .thumb
        .section .text
        .org 0x10
        .byte 'M', 'u', 0x02, 0x04
        .short 0x0200
        .short 0x0081
        .short 0x00c1
        .org 0x80
    lookup_val:
        ldr  r2, [pc, #0]
        b    check_val
        .word 0x0200
    found_val:
        ldr  r0, [r2, #4]
        bx   lr
    notfound_val:
        movs r0, #0
        bx   lr
    next_val:
        adds r2, #8
    check_val:
        ldrh r3, [r2, #0]
        cmp  r3, #0
        beq  notfound_val
        cmp  r3, r0
        bne  next_val
        ldrh r3, [r2, #2]
        ands r3, r1
        cmp  r3, #0
        beq  notfound_val
        b    found_val
        .org 0xc0
    lookup_entry:
        ldr  r2, [pc, #0]
        b    check_entry
        .word 0x0200
    found_entry:
        adds r0, r2, #4
        bx   lr
    notfound_entry:
        movs r0, #0
        bx   lr
    next_entry:
        adds r2, #8
    check_entry:
        ldrh r3, [r2, #0]
        cmp  r3, #0
        beq  notfound_entry
        cmp  r3, r0
        bne  next_entry
        ldrh r3, [r2, #2]
        ands r3, r1
        cmp  r3, #0
        beq  notfound_entry
        b    found_entry
        .org 0x100
    state_reset:
        movs r1, #4
        tst  r0, r1
        beq  done
        ldr  r2, bootram_addr
        movs r3, #0
        str  r3, [r2, #0]
        str  r3, [r2, #4]
        str  r3, [r2, #8]
        str  r3, [r2, #12]
        str  r3, [r2, #16]
        str  r3, [r2, #20]
        str  r3, [r2, #24]
        str  r3, [r2, #28]
    done:
        bx lr
        .align 2
    bootram_addr:
        .word 0x400e080c
    "#;

    #[test]
    fn hand_encodings_match_arm_assembler_when_available() {
        let dir = essiun_testkit::scratch::ScratchDir::new("bootrom");
        let src = dir.join("rom.s");
        let obj = dir.join("rom.o");
        let bin = dir.join("rom.bin");
        let mut asm = ASM.to_string();
        asm.push_str("\n.org 0x200\n");
        for (index, &(code, _)) in ARM_FUNCTIONS.iter().enumerate() {
            let ptr = if index == 0 {
                STATE_RESET_ADDR
            } else {
                (STUB_OFFSET + index * 2) as u32 | 1
            };
            asm.push_str(&format!(
                ".short {}\n.short 0x14\n.word {ptr}\n",
                u16::from_le_bytes(code)
            ));
        }
        asm.push_str(".org 0x400\n");
        for index in 1..ARM_FUNCTIONS.len() {
            asm.push_str(&format!(
                ".org {}\nbkpt #{index}\n",
                STUB_OFFSET + index * 2
            ));
        }
        if let Err(e) = std::fs::write(&src, asm) {
            panic!("write asm: {e}");
        }
        let run = |program: &str, args: &[&str]| -> Result<bool, std::io::Error> {
            let status = std::process::Command::new(program).args(args).status()?;
            Ok(status.success())
        };
        let src = src.to_str().unwrap();
        let obj = obj.to_str().unwrap();
        let bin = bin.to_str().unwrap();
        for (program, args) in [
            ("arm-none-eabi-as", &["-o", obj, src][..]),
            (
                "arm-none-eabi-objcopy",
                &["-O", "binary", "--only-section=.text", obj, bin][..],
            ),
        ] {
            match run(program, args) {
                Ok(true) => {}
                Ok(false) => panic!("{program} failed"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(e) => panic!("{program}: {e}"),
            }
        }
        let bytes = std::fs::read(bin).expect("assembled binary");
        let end = STUB_OFFSET + ARM_FUNCTIONS.len() * 2;
        assert_eq!(&ROM_IMAGE[..end], &bytes[..end]);
    }
}
