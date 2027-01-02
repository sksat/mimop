//! High-level emulation of the RP2350 boot ROM's public function table.
//!
//! Datasheet §5.4.1 (Table 464) fixes the ROM's well-known pointers at
//! 0x10..0x18; the pico SDK's `rom_func_lookup_inline` loads the helper at
//! 0x16 and calls it with a table code and a `RT_FLAG_*` mask.
//!
//! Deviations from silicon, deliberate:
//!
//! - In the default DirectElf path, words 0x0..0xF stay zero. Firmware is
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

use mimop_rp_common::bus::SimpleBus;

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

/// Official release assets from pico-bootrom-rp2350.
#[derive(Debug, PartialEq, Eq)]
pub struct KnownBootRom {
    pub name: &'static str,
    pub sha256: &'static str,
    pub version: u8,
}

pub const KNOWN_RP2350_ROMS: &[KnownBootRom] = &[
    KnownBootRom {
        name: "RP2350-A2 (pico-bootrom-rp2350 release A2)",
        sha256: "196c503fbb17b2ad21a1f496574786af698f9376af9a5f79e5e75293c9e12191",
        version: 2,
    },
    KnownBootRom {
        name: "RP2350-A3 (pico-bootrom-rp2350 release A3)",
        sha256: "da42e8038df6c4b10c5b399283ff378212eefa9fdaa71238c8692c60ee5e148c",
        version: 3,
    },
    KnownBootRom {
        name: "RP2350-A4 (pico-bootrom-rp2350 release A4)",
        sha256: "c5f9c48c6539f043c423344a53ceaea3774dd1e4c337af49da741a5d259c84bc",
        version: 4,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootRomError {
    WrongSize(usize),
    InvalidHeader,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootRom {
    bytes: Box<[u8]>,
    sha256: [u8; 32],
    sha256_hex: String,
}

impl BootRom {
    pub fn new(bytes: impl AsRef<[u8]>) -> Result<Self, BootRomError> {
        use sha2::{Digest, Sha256};
        let bytes = bytes.as_ref();
        if bytes.len() != ROM_SIZE {
            return Err(BootRomError::WrongSize(bytes.len()));
        }
        let reset = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if reset & 1 == 0
            || reset & !1 >= ROM_SIZE as u32
            || &bytes[0x10..0x12] != b"Mu"
            || bytes[0x12] != 2
            || bytes[0x13] == 0
        {
            return Err(BootRomError::InvalidHeader);
        }
        let sha256: [u8; 32] = Sha256::digest(bytes).into();
        let sha256_hex = sha256.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            bytes: bytes.into(),
            sha256,
            sha256_hex,
        })
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }
    pub fn sha256_hex(&self) -> &str {
        &self.sha256_hex
    }
    pub fn identify(&self) -> Option<&'static KnownBootRom> {
        KNOWN_RP2350_ROMS
            .iter()
            .find(|r| r.sha256 == self.sha256_hex)
    }
    pub fn version(&self) -> u8 {
        self.bytes[0x13]
    }
    pub fn initial_sp_word(&self) -> u32 {
        u32::from_le_bytes(self.bytes[0..4].try_into().unwrap())
    }
    pub fn reset_pc(&self) -> u32 {
        u32::from_le_bytes(self.bytes[4..8].try_into().unwrap()) & !1
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BootMode {
    #[default]
    DirectElf,
    RomFlash(BootRom),
}

/// Where a core waits for the reset that `reboot()` scheduled.
pub(crate) const ARM_PARK: u32 = 0x170;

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

// §5.4.8.17 CHIP_INFO. Use SYSINFO.PACKAGE_SEL and a blank OTP ID.
// Other queries retain the named GS halt. See ASM below for the instructions.
const CHIP_INFO_CODE: &[u16] = &[
    0x2a01, 0xd000, 0xe16a, 0x2904, 0xd308, 0x6002, 0x4b05, 0x681b, 0x6043, 0x2200, 0x6082, 0x60c2,
    0x2004, 0x4770, 0x200d, 0x4240, 0x4770, 0xbf00, 0x0004, 0x4000,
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
    hazard3::install(&mut rom);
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
        let ptr = if u16::from_le_bytes(code) == u16::from_le_bytes(*b"GS") {
            0x141
        } else if index == 0 {
            STATE_RESET_ADDR
        } else {
            (STUB_OFFSET + index * 2) as u32 | 1
        };
        put_u32(&mut rom, off + 4, ptr);
        if index != 0 {
            let insn = 0xbe00 | index as u16;
            put_u16(&mut rom, STUB_OFFSET + index * 2, insn);
        }
        index += 1;
    }

    put_code(&mut rom, LOOKUP_VAL_OFFSET, LOOKUP_VAL_CODE);
    put_code(&mut rom, LOOKUP_ENTRY_OFFSET, LOOKUP_ENTRY_CODE);
    put_code(&mut rom, STATE_RESET_OFFSET, STATE_RESET_CODE);
    put_code(&mut rom, 0x140, CHIP_INFO_CODE);
    put_code(&mut rom, ARM_PARK as usize, &[0xbf30, 0xe7fd]); // 1: wfi; b 1b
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
    install_variant(bus, crate::errata::REGISTRY.default);
}

pub fn install_variant(bus: &mut SimpleBus, variant: mimop_rp_common::errata::ChipVariant) {
    bus.rom_mut().load(0, &ROM_IMAGE);
    bus.rom_mut().load(
        0x13,
        &[crate::errata::Stepping::from(variant).bootrom_version()],
    );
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
        .org 0x140
    get_sys_info:
        cmp r2, #1
        beq chip_info
        b unsupported_gs
    chip_info:
        cmp r1, #4
        blo too_small
        str r2, [r0]
        ldr r3, package_sel
        ldr r3, [r3]
        str r3, [r0, #4]
        movs r2, #0
        str r2, [r0, #8]
        str r2, [r0, #12]
        movs r0, #4
        bx lr
    too_small:
        movs r0, #13
        rsbs r0, r0, #0
        bx lr
        .align 2
    package_sel:
        .word 0x40000004
    "#;

    #[test]
    fn hand_encodings_match_arm_assembler_when_available() {
        let dir = mimop_testkit::scratch::ScratchDir::new("bootrom");
        let src = dir.join("rom.s");
        let obj = dir.join("rom.o");
        let bin = dir.join("rom.bin");
        let mut asm = ASM.to_string();
        asm.push_str("\n.org 0x170\n1: wfi\n b 1b\n");
        asm.push_str("\n.org 0x200\n");
        for (index, &(code, _)) in ARM_FUNCTIONS.iter().enumerate() {
            let ptr = if code == *b"GS" {
                0x141
            } else if index == 0 {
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
        for (index, (code, _)) in ARM_FUNCTIONS.iter().enumerate().skip(1) {
            if code == b"GS" {
                asm.push_str(&format!(
                    ".org {}\nunsupported_gs:\n",
                    STUB_OFFSET + index * 2
                ));
            }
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

#[cfg(test)]
mod identity_tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut bytes = vec![0; ROM_SIZE];
        bytes[..4].copy_from_slice(&0xf000_0000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0xa1u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        bytes
    }

    #[test]
    fn validates_header_without_restricting_initial_sp() {
        assert_eq!(BootRom::new([]), Err(BootRomError::WrongSize(0)));
        let rom = BootRom::new(image()).unwrap();
        assert_eq!(rom.initial_sp_word(), 0xf000_0000);
        assert_eq!(rom.reset_pc(), 0xa0);
        assert_eq!(rom.version(), 4);
        assert_eq!(rom.identify(), None);
        assert_eq!(rom.sha256_hex().len(), 64);
        assert_eq!(
            rom.sha256_hex(),
            rom.sha256()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        for offset in [4, 0x10, 0x12, 0x13] {
            let mut bad = image();
            bad[offset] = 0;
            assert_eq!(BootRom::new(bad), Err(BootRomError::InvalidHeader));
        }
    }

    #[test]
    fn known_releases_have_distinct_hashes() {
        let mut seen = std::collections::HashSet::new();
        assert_eq!(KNOWN_RP2350_ROMS.len(), 3);
        for (index, known) in KNOWN_RP2350_ROMS.iter().enumerate() {
            assert_eq!(known.version, index as u8 + 2);
            assert_eq!(known.sha256.len(), 64);
            assert!(
                known
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert!(seen.insert(known.sha256));
        }
    }

    #[test]
    fn mode_selection_checks_stepping_and_cannot_switch_back() {
        let mut sys = crate::system::Rp2350System::new();
        let mut bad = image();
        bad[0x13] = 2;
        let err = sys
            .set_boot_mode(BootMode::RomFlash(BootRom::new(bad).unwrap()))
            .unwrap_err();
        assert!(err.contains("A2") && err.contains("A4") && err.contains("--revision"));
        sys.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
        assert!(
            sys.set_boot_mode(BootMode::DirectElf)
                .unwrap_err()
                .contains("recreate")
        );
    }

    fn tiny_elf(base: u32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&0x2004_2000u32.to_le_bytes());
        data.extend_from_slice(&(base + 9).to_le_bytes());
        data.extend_from_slice(&0xbf00u16.to_le_bytes());
        let mut elf = Vec::new();
        elf.extend_from_slice(b"\x7fELF\x01\x01\x01\x00");
        elf.extend_from_slice(&[0; 8]);
        elf.extend_from_slice(&2u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&52u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&0u32.to_le_bytes());
        elf.extend_from_slice(&52u16.to_le_bytes());
        elf.extend_from_slice(&32u16.to_le_bytes());
        elf.extend_from_slice(&1u16.to_le_bytes());
        elf.extend_from_slice(&40u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&0u16.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&84u32.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&base.to_le_bytes());
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        elf.extend_from_slice(&5u32.to_le_bytes());
        elf.extend_from_slice(&4u32.to_le_bytes());
        elf.extend_from_slice(&data);
        elf
    }

    #[test]
    fn rom_flash_resets_both_cores_and_loads_flash_without_changing_pc() {
        use crate::system::CpuCore;
        let mut sys = crate::system::Rp2350System::new();
        sys.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
        assert!(sys.core1_is_running());
        assert!(sys.bus.xip().as_slice().iter().all(|&b| b == 0xff));
        assert_eq!(sys.bus.rom().read8(0x10), Some(b'M'));
        for core in [&sys.core0, &sys.core1] {
            let CpuCore::Arm(core) = core else {
                panic!("expected Arm")
            };
            assert_eq!(core.reg.pc(), 0xa0);
            assert_eq!(core.reg.sp_main(), 0xf000_0000);
            assert_eq!(core.reg.msplim, 0);
        }
        assert_eq!(sys.scs0.vtor(), 0);
        assert_eq!(sys.scs1.vtor(), 0);
        sys.load_flash_bytes(0x1000_0100, &[1, 2, 3]).unwrap();
        assert_eq!(sys.bus.xip().read8(0x1000_0101), Some(2));
        assert!(sys.load_flash_bytes(0x0fff_ffff, &[1]).is_err());
        assert!(sys.set_boot_mode(BootMode::DirectElf).is_err());
        sys.load_elf(&tiny_elf(0x1000_0000)).unwrap();
        assert_eq!(sys.bus.xip().read8(0x1000_0000), Some(0));
        let CpuCore::Arm(core) = &sys.core0 else {
            panic!("expected Arm")
        };
        assert_eq!(core.reg.pc(), 0xa0);
        assert!(sys.load_elf(&tiny_elf(0x2000_0000)).is_err());
        sys.debug_reset();
        for core in [&sys.core0, &sys.core1] {
            let CpuCore::Arm(core) = core else {
                panic!("expected Arm")
            };
            assert_eq!(core.reg.pc(), 0xa0);
        }
    }

    #[test]
    fn direct_elf_and_riscv_selection() {
        use crate::system::{Arch, ArchSel, CpuCore};
        let mut direct = crate::system::Rp2350System::new();
        direct.load_elf(&tiny_elf(0x2000_0000)).unwrap();
        let CpuCore::Arm(core) = &direct.core0 else {
            panic!("expected Arm")
        };
        assert_eq!(core.reg.pc(), 0x2000_0008);
        assert!(
            direct
                .set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
                .is_err()
        );
        let mut rv = crate::system::Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        rv.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
    }

    #[test]
    fn power_wake_enters_rom() {
        use crate::system::CpuCore;
        use mimop_rp_common::write_kind::WriteKind;
        let mut s = crate::system::Rp2350System::new();
        s.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
        s.bus.sram_mut().load(0x20000000, &0xbf30u16.to_le_bytes());
        for c in [&mut s.core0, &mut s.core1] {
            let CpuCore::Arm(c) = c else { panic!() };
            c.reg.set_pc(0x20000000);
        }
        let p = &mut s.periph.sysctrl.rom.powman;
        p.write(0x8c, 0x5afe01c1, WriteKind::Normal);
        p.write(0x38, 0x5afe00c0, WriteKind::Normal);
        s.set_external_gpio_input(0);
        assert!(s.step_one());
        assert!(s.is_dormant());
        s.set_external_gpio_input(2);
        assert!(s.step_one());
        for c in [&s.core0, &s.core1] {
            let CpuCore::Arm(c) = c else { panic!() };
            assert_eq!(c.reg.pc(), 0xa0);
        }
    }
    #[test]
    fn watchdog_restart_uses_rom_vectors_and_state_round_trips() {
        use crate::system::CpuCore;
        use mimop::state::SaveState;
        let mut sys = crate::system::Rp2350System::new();
        sys.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
        assert_eq!(
            sys.fork().unwrap().save_state().unwrap(),
            sys.save_state().unwrap()
        );
        if let CpuCore::Arm(core) = &mut sys.core0 {
            core.reg.set_pc(0x1234);
        }
        if let CpuCore::Arm(core) = &mut sys.core1 {
            core.reg.set_pc(0x5678);
        }
        sys.periph.sysctrl.psm.write(
            8,
            (1 << 23) | (1 << 24),
            mimop_rp_common::write_kind::WriteKind::Normal,
        );
        sys.inject_watchdog_reset();
        for core in [&sys.core0, &sys.core1] {
            let CpuCore::Arm(core) = core else {
                panic!("expected Arm")
            };
            assert_eq!(core.reg.pc(), 0xa0);
        }
        assert!(sys.core1_is_running());
        assert!(!sys.is_halted());
    }

    #[test]
    fn supplied_pinned_rom_is_identified() {
        let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
            return;
        };
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        let version = rom.version();
        assert_eq!(rom.identify().unwrap().version, version);

        let stepping = match version {
            2 => "A2",
            3 => "A3",
            4 => "A4",
            _ => panic!("unexpected ROM version"),
        };
        let variant = crate::errata::REGISTRY.variant(stepping, "QFN60").unwrap();
        let mut sys =
            crate::system::Rp2350System::with_errata(crate::errata::ErrataConfig::new(variant))
                .unwrap();
        let reset_pc = rom.reset_pc();
        sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        if let crate::system::CpuCore::Arm(core) = &sys.core0 {
            assert_eq!(core.reg.pc(), reset_pc);
        } else {
            panic!("expected Arm core");
        }
    }
}

pub(crate) mod hazard3 {
    use mimop::bus::BusAccessor;
    use mimop_riscv::hazard3::Hart;

    const DATA: u32 = 0x7d00;
    const FUNCTION: u32 = 0x7d04;
    const RESET: u32 = 0x7d08;
    const INFO: u32 = 0x7d10;
    const REVISION: u32 = 0x7d20;
    const PARTITION: u32 = 0x7d24;
    const STACK: u32 = 0x7d14;
    /// Where a hart waits for the reset that `reboot()` scheduled.
    pub const PARK: u32 = 0x7d30;
    /// One entry for each function that the Arm cores share.
    const SHARED: u32 = 0x7d40;

    /// The functions that only the Arm cores have.
    const ARM_ONLY: [[u8; 2]; 3] = [*b"SC", *b"VB", *b"SP"];

    /// Where the ROM keeps the base and size of the stack of a core.
    fn stack_words(h: &Hart) -> u32 {
        const ALWAYS: u32 = 0xd8;
        const PER_CORE: u32 = 0x114;
        0x400e_0400 - ALWAYS - 12 - PER_CORE * (1 - h.config().mhartid)
    }

    fn shared(pc: u32) -> Option<([u8; 2], &'static str)> {
        let index = pc.checked_sub(SHARED).filter(|n| n & 3 == 0)? / 4;
        let &(code, name) = super::ARM_FUNCTIONS.get(index as usize)?;
        (!ARM_ONLY.contains(&code)).then_some((code, name))
    }

    fn shared_entry(code: [u8; 2]) -> Option<u32> {
        let index = super::ARM_FUNCTIONS.iter().position(|f| f.0 == code)?;
        let pc = SHARED + 4 * index as u32;
        shared(pc).map(|_| pc)
    }

    pub fn name(code: [u8; 2]) -> Option<&'static str> {
        shared(shared_entry(code)?).map(|f| f.1)
    }

    /// The instruction at an entry or in the waiting loop.
    #[inline]
    pub fn fetch(pc: u32) -> Option<u16> {
        // Code runs elsewhere: only the ROM needs the search of the table.
        if pc >= super::ROM_SIZE as u32 {
            return None;
        }
        match pc {
            // 1: wfi; c.j 1b
            PARK => Some(0x0073),
            0x7d32 => Some(0x1050),
            0x7d34 => Some(0xbff5),
            DATA | FUNCTION | RESET | INFO | STACK => Some(0x8082),
            _ => shared(pc).map(|_| 0x8082),
        }
    }

    /// Returns the function that the system has to run.
    pub fn dispatch(
        h: &mut Hart,
        pc: u32,
        bus: &mut impl BusAccessor<()>,
    ) -> Result<Option<[u8; 2]>, String> {
        if let Some((code, _)) = shared(pc) {
            return Ok(Some(code));
        }

        let (a, b, c) = (h.reg(10), h.reg(11), h.reg(12));
        let mut store = |address, value| {
            bus.write32(&(), address, value)
                .map_err(|e| format!("ROM store {address:#x}: {e:?}"))
        };
        match pc {
            DATA | FUNCTION => {
                let code = (a as u16).to_le_bytes();
                let value = match (pc, b, &code) {
                    (DATA, 64, b"GR") => REVISION,
                    (DATA, 64, b"PT") => PARTITION,
                    (FUNCTION, 1, b"SR") => RESET,
                    (FUNCTION, 1, b"GS") => INFO,
                    (FUNCTION, 1, b"SS") => STACK,
                    (FUNCTION, 1, _) => shared_entry(code).unwrap_or(0),
                    // §5.4.1. Zero means that the ROM has no such entry.
                    _ => 0,
                };
                h.set_reg(10, value);
            }
            RESET => {
                if a & 1 != 0 {
                    store(stack_words(h) + 4, 0)?;
                }
                if a & 4 != 0 {
                    for i in 0..8 {
                        store(0x400e080c + 4 * i, 0)?;
                    }
                }
            }
            // §5.4.8.26. Nothing here uses this stack.
            STACK => {
                let current = stack_words(h);
                for offset in [0, 4] {
                    let (ours, theirs) = (current + offset, a.wrapping_add(offset));
                    let swapped = bus.read32(&(), ours).and_then(|old| {
                        let new = bus.read32(&(), theirs)?;
                        bus.write32(&(), ours, new)?;
                        bus.write32(&(), theirs, old)
                    });
                    swapped.map_err(|e| format!("set_bootrom_stack: {e:?}"))?;
                }
                h.set_reg(10, 0);
            }
            INFO if c == 1 => {
                if b < 4 {
                    h.set_reg(10, (-13i32) as u32);
                } else {
                    let package = bus
                        .read32(&(), 0x40000004)
                        .map_err(|e| format!("ROM SYSINFO: {e:?}"))?;
                    for (i, value) in [1, package, 0, 0].into_iter().enumerate() {
                        bus.write32(&(), a.wrapping_add(i as u32 * 4), value)
                            .map_err(|e| format!("ROM CHIP_INFO: {e:?}"))?;
                    }
                    h.set_reg(10, 4);
                }
            }
            INFO => return Err(format!("unsupported ROM get_sys_info flags {c:#x}")),
            _ => {}
        }
        Ok(None)
    }

    pub(super) const fn install(rom: &mut [u8; super::ROM_SIZE]) {
        super::put_u16(rom, 0x7df8, DATA as u16);
        super::put_u16(rom, 0x7dfa, FUNCTION as u16);
        // The synthetic ROM has no git revision or resident partition table.
        super::put_u32(rom, REVISION as usize, 0);
        super::put_u32(rom, PARTITION as usize, 0);
    }
}
