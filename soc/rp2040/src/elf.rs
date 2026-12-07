//! ELF loader for RP2040 firmware.
//!
//! The RP-family loader places segments and reads the lowest segment's reset
//! words. RP2040 then recognizes a CRC-valid boot2 and selects the standard
//! application table at XIP base + 256. Other images retain the lowest
//! segment convention; every selected table is validated before boot.

use object::LittleEndian;
use object::elf::{FileHeader32, PT_LOAD};
use object::read::elf::{FileHeader, ProgramHeader};

use crate::bus::ArbitratedBus;

pub use essiun_rp_common::elf::{ElfError, ElfLoadResult};

/// Load an ELF and select its RP2040 Cortex-M reset vector table.
pub fn load_elf(bus: &mut ArbitratedBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    let mut result = essiun_rp_common::elf::load_elf(bus.memory_mut(), elf_data)?;
    let table =
        crate::boot2::select_vector_table(bus, supplies_boot2_region(elf_data), &[result.vtor])
            .map_err(ElfError::ParseError)?;
    result.vtor = table.vtor;
    result.entry_point = table.entry_point;
    result.initial_sp = table.initial_sp;
    Ok(result)
}

/// Flash boot leaves SRAM initialization to boot2 and the application's crt0.
pub fn load_flash_elf(bus: &mut ArbitratedBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    let header = FileHeader32::<LittleEndian>::parse(elf_data)
        .map_err(|e| ElfError::ParseError(format!("ELF header: {e}")))?;
    if header.e_machine(LittleEndian) != object::elf::EM_ARM {
        return Err(ElfError::UnsupportedMachine {
            e_machine: header.e_machine(LittleEndian),
        });
    }
    let segments = header
        .program_headers(LittleEndian, elf_data)
        .map_err(|e| ElfError::ParseError(format!("program headers: {e}")))?;
    let mut count = 0;
    let mut bytes_loaded = 0;
    for phdr in segments {
        if phdr.p_type(LittleEndian) != PT_LOAD || phdr.p_filesz(LittleEndian) == 0 {
            continue;
        }
        let address = phdr.p_paddr(LittleEndian);
        let size = phdr.p_filesz(LittleEndian) as usize;
        let offset = phdr.p_offset(LittleEndian) as usize;
        let flash = bus.flash();
        if !flash.contains(address) {
            continue;
        }
        let end = address.checked_add(size as u32).ok_or_else(|| {
            ElfError::ParseError(format!("flash segment at 0x{address:08X} address overflow"))
        })?;
        if end > flash.base() + flash.size() as u32 {
            return Err(ElfError::ParseError(format!(
                "flash segment at 0x{address:08X} (size 0x{size:X}) exceeds flash array"
            )));
        }
        let data = elf_data
            .get(offset..offset.saturating_add(size))
            .ok_or_else(|| ElfError::ParseError("segment exceeds ELF file".into()))?;
        bus.flash_mut().load(address, data);
        count += 1;
        bytes_loaded += size;
    }
    if count == 0 {
        return Err(ElfError::ParseError(
            "rom-flash requires a flash-range payload".into(),
        ));
    }
    Ok(ElfLoadResult {
        entry_point: 0,
        initial_sp: 0,
        vtor: 0,
        segments_loaded: count,
        bytes_loaded,
    })
}

/// Whether one loaded segment of the ELF covers the whole 256-byte boot2 slot
/// at the XIP base. The loader has already validated the headers.
fn supplies_boot2_region(elf_data: &[u8]) -> bool {
    const SLOT: std::ops::Range<u32> = 0x1000_0000..0x1000_0100;
    let Ok(header) = FileHeader32::<LittleEndian>::parse(elf_data) else {
        return false;
    };
    let Ok(segments) = header.program_headers(LittleEndian, elf_data) else {
        return false;
    };
    segments.iter().any(|phdr| {
        let start = phdr.p_paddr(LittleEndian);
        let end = start.saturating_add(phdr.p_filesz(LittleEndian));
        phdr.p_type(LittleEndian) == PT_LOAD && start <= SLOT.start && end >= SLOT.end
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::boot2::boot2_crc32;

    fn make_two_segment_elf(
        first_addr: u32,
        first: &[u8],
        second_addr: u32,
        second: &[u8],
    ) -> Vec<u8> {
        let mut elf = make_minimal_elf(first_addr, first_addr, first);
        elf[44..46].copy_from_slice(&2u16.to_le_bytes());
        let first_offset = 52 + 64;
        elf[56..60].copy_from_slice(&(first_offset as u32).to_le_bytes());
        let second_offset = first_offset + first.len();
        let mut header = Vec::new();
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&(second_offset as u32).to_le_bytes());
        header.extend_from_slice(&second_addr.to_le_bytes());
        header.extend_from_slice(&second_addr.to_le_bytes());
        header.extend_from_slice(&(second.len() as u32).to_le_bytes());
        header.extend_from_slice(&(second.len() as u32).to_le_bytes());
        header.extend_from_slice(&5u32.to_le_bytes());
        header.extend_from_slice(&4u32.to_le_bytes());
        elf.splice(84..84, header);
        elf.extend_from_slice(second);
        elf
    }

    fn boot2_with_fallback_table() -> [u8; 256] {
        let mut boot2 = [0x55; 256];
        boot2[0..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        boot2[4..8].copy_from_slice(&0x1000_0021u32.to_le_bytes());
        let crc = boot2_crc32(&boot2[..252]);
        boot2[252..].copy_from_slice(&crc.to_le_bytes());
        boot2
    }

    fn app_table() -> [u8; 8] {
        let mut table = [0; 8];
        table[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        table[4..].copy_from_slice(&0x1000_01c1u32.to_le_bytes());
        table
    }

    #[test]
    fn loaded_elf_blocks_later_rom_flash_selection() {
        let mut table = [0u8; 8];
        table[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        table[4..].copy_from_slice(&0x1000_0009u32.to_le_bytes());
        let elf = make_minimal_elf(0x1000_0008, 0x1000_0000, &table);
        let mut sys = crate::system::Rp2040System::new();
        sys.load_elf(&elf).unwrap();
        let before = sys.bus.flash().as_slice()[..8].to_vec();
        let mut rom_bytes = vec![0; crate::bootrom::ROM_SIZE];
        rom_bytes[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        rom_bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        rom_bytes[16..20].copy_from_slice(b"Mu\x01\x03");
        let rom = crate::bootrom::BootRom::new(rom_bytes).unwrap();
        assert!(
            sys.set_boot_mode(crate::bootrom::BootMode::RomFlash(rom))
                .is_err()
        );
        assert_eq!(&sys.bus.flash().as_slice()[..8], before.as_slice());
    }

    #[test]
    fn valid_boot2_selects_application_table() {
        let elf = make_two_segment_elf(
            0x1000_0000,
            &boot2_with_fallback_table(),
            0x1000_0100,
            &app_table(),
        );
        let result = load_elf(&mut ArbitratedBus::new(), &elf).unwrap();
        assert_eq!(
            (result.vtor, result.entry_point, result.initial_sp),
            (0x1000_0100, 0x1000_01c0, 0x2004_0000)
        );
    }

    #[test]
    fn boot2_accepts_non_striped_sram_stack_pointer() {
        let mut table = app_table();
        table[..4].copy_from_slice(&0x2100_0000u32.to_le_bytes());
        let elf = make_two_segment_elf(
            0x1000_0000,
            &boot2_with_fallback_table(),
            0x1000_0100,
            &table,
        );
        let result = load_elf(&mut ArbitratedBus::new(), &elf).unwrap();
        assert_eq!(result.initial_sp, 0x2100_0000);
    }

    #[test]
    fn boot2_left_in_xip_by_an_earlier_load_is_ignored() {
        let mut bus = ArbitratedBus::new();
        let xip = make_two_segment_elf(
            0x1000_0000,
            &boot2_with_fallback_table(),
            0x1000_0100,
            &app_table(),
        );
        assert_eq!(load_elf(&mut bus, &xip).unwrap().vtor, 0x1000_0100);
        let mut sram_table = [0; 8];
        sram_table[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        sram_table[4..].copy_from_slice(&0x2000_0041u32.to_le_bytes());
        let sram = make_minimal_elf(0x2000_0000, 0x2000_0000, &sram_table);
        let result = load_elf(&mut bus, &sram).unwrap();
        assert_eq!(
            (result.vtor, result.entry_point),
            (0x2000_0000, 0x2000_0040)
        );
    }

    #[test]
    fn corrupt_boot2_keeps_lowest_segment_table() {
        let mut boot2 = boot2_with_fallback_table();
        boot2[32] ^= 1;
        let elf = make_two_segment_elf(0x1000_0000, &boot2, 0x1000_0100, &app_table());
        let result = load_elf(&mut ArbitratedBus::new(), &elf).unwrap();
        assert_eq!(
            (result.vtor, result.entry_point),
            (0x1000_0000, 0x1000_0020)
        );
    }

    #[test]
    fn no_boot2_ignores_nonzero_words_at_plus_256() {
        let mut image = [0x55; 264];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x1000_0021u32.to_le_bytes());
        image[256..].copy_from_slice(&app_table());
        let elf = make_minimal_elf(0x1000_0000, 0x1000_0000, &image);
        let result = load_elf(&mut ArbitratedBus::new(), &elf).unwrap();
        assert_eq!(result.vtor, 0x1000_0000);
    }

    #[test]
    fn invalid_vector_table_is_an_error() {
        for (sp, reset) in [(0x2004_2004u32, 0x3000_0021u32), (0x2004_2000, 0x1000_0020)] {
            let mut image = [0; 8];
            image[..4].copy_from_slice(&sp.to_le_bytes());
            image[4..].copy_from_slice(&reset.to_le_bytes());
            let elf = make_minimal_elf(0x1000_0000, 0x1000_0000, &image);
            assert!(load_elf(&mut ArbitratedBus::new(), &elf).is_err());
        }
    }

    #[test]
    fn rom_flash_rejects_ram_only_elf_without_flash_content() {
        let image = make_minimal_elf(0x2000_0001, 0x2000_0000, &[1, 2, 3, 4]);
        let error = load_flash_elf(&mut ArbitratedBus::new(), &image).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("rom-flash requires a flash-range payload")
        );
    }

    #[test]
    fn rom_flash_rejects_segment_crossing_flash_end() {
        let image = make_minimal_elf(0x101f_fffe, 0x101f_fffe, &[1, 2, 3, 4]);
        let error = load_flash_elf(&mut ArbitratedBus::new(), &image).unwrap_err();
        assert!(
            matches!(error, ElfError::ParseError(message) if message.contains("exceeds flash array"))
        );
    }

    #[test]
    fn rom_flash_rejects_segment_wholly_past_flash_end() {
        let image = make_minimal_elf(0x1020_0000, 0x1020_0000, &[1, 2, 3, 4]);
        let error = load_flash_elf(&mut ArbitratedBus::new(), &image).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("rom-flash requires a flash-range payload")
        );
    }

    #[test]
    fn rom_flash_alias_segment_is_not_flash_payload() {
        let image = make_minimal_elf(0x1100_0000, 0x1100_0000, &[1, 2, 3, 4]);
        let error = load_flash_elf(&mut ArbitratedBus::new(), &image).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("rom-flash requires a flash-range payload")
        );
    }

    #[test]
    fn rom_flash_elf_with_no_load_segments_has_payload_error() {
        let mut image = make_minimal_elf(0x1000_0000, 0x1000_0000, &[1, 2, 3, 4]);
        image[52..56].copy_from_slice(&0u32.to_le_bytes());
        let error = load_flash_elf(&mut ArbitratedBus::new(), &image).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("rom-flash requires a flash-range payload")
        );
    }

    /// Create a minimal valid ELF32 binary with one LOAD segment.
    /// `entry` is the ELF entry point (vector table base).
    /// `data` must start with a valid vector table (SP at word 0, reset vector at word 4).
    fn make_minimal_elf(entry: u32, paddr: u32, data: &[u8]) -> Vec<u8> {
        let mut elf = Vec::new();

        // ELF header (52 bytes for ELF32)
        // e_ident
        elf.extend_from_slice(&[0x7F, b'E', b'L', b'F']); // magic
        elf.push(1); // EI_CLASS: ELFCLASS32
        elf.push(1); // EI_DATA: ELFDATA2LSB
        elf.push(1); // EI_VERSION
        elf.push(0); // EI_OSABI
        elf.extend_from_slice(&[0; 8]); // padding

        elf.extend_from_slice(&2u16.to_le_bytes()); // e_type: ET_EXEC
        elf.extend_from_slice(&40u16.to_le_bytes()); // e_machine: EM_ARM
        elf.extend_from_slice(&1u32.to_le_bytes()); // e_version
        elf.extend_from_slice(&entry.to_le_bytes()); // e_entry
        elf.extend_from_slice(&52u32.to_le_bytes()); // e_phoff (right after header)
        elf.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
        elf.extend_from_slice(&0u32.to_le_bytes()); // e_flags
        elf.extend_from_slice(&52u16.to_le_bytes()); // e_ehsize
        elf.extend_from_slice(&32u16.to_le_bytes()); // e_phentsize
        elf.extend_from_slice(&1u16.to_le_bytes()); // e_phnum
        elf.extend_from_slice(&40u16.to_le_bytes()); // e_shentsize
        elf.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
        elf.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx

        // Program header (32 bytes for ELF32)
        let data_offset = 52 + 32; // after header + phdr
        elf.extend_from_slice(&1u32.to_le_bytes()); // p_type: PT_LOAD
        elf.extend_from_slice(&(data_offset as u32).to_le_bytes()); // p_offset
        elf.extend_from_slice(&paddr.to_le_bytes()); // p_vaddr
        elf.extend_from_slice(&paddr.to_le_bytes()); // p_paddr
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_filesz
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_memsz
        elf.extend_from_slice(&5u32.to_le_bytes()); // p_flags: PF_R|PF_X
        elf.extend_from_slice(&4u32.to_le_bytes()); // p_align

        // Data
        elf.extend_from_slice(data);

        elf
    }

    /// Build a vector table + code segment for SRAM.
    /// Returns (entry_for_elf, paddr, data) where data starts with vector table.
    fn make_sram_firmware(sp: u32, handler_offset: u32, code: &[u8]) -> Vec<u8> {
        let base = 0x20000000u32;
        let reset_vector = base + 8 + handler_offset; // after 2-word vector table
        let mut data = Vec::new();
        data.extend_from_slice(&sp.to_le_bytes()); // word 0: initial SP
        data.extend_from_slice(&(reset_vector | 1).to_le_bytes()); // word 1: reset vector (Thumb)
        data.extend_from_slice(code);
        data
    }

    #[test]
    fn load_to_sram() {
        let mut bus = ArbitratedBus::new();
        let code = [0x2A, 0x20]; // MOVS R0, #42 (little-endian)
        let data = make_sram_firmware(0x20042000, 0, &code);
        let elf_data = make_minimal_elf(0x20000000, 0x20000000, &data);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        assert_eq!(result.entry_point, 0x20000008); // reset vector (after vector table)
        assert_eq!(result.initial_sp, 0x20042000);
        assert_eq!(result.segments_loaded, 1);

        // Verify code loaded at expected offset
        assert_eq!(bus.sram().read16(0x20000008), Some(0x202A));
    }

    #[test]
    fn load_to_xip() {
        let mut bus = ArbitratedBus::new();
        // XIP vector table
        let mut data = Vec::new();
        data.extend_from_slice(&0x20042000u32.to_le_bytes()); // SP
        data.extend_from_slice(&0x10000009u32.to_le_bytes()); // reset vector (Thumb)
        data.extend_from_slice(&[0x00, 0xBF]); // NOP
        let elf_data = make_minimal_elf(0x10000000, 0x10000000, &data);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        assert_eq!(result.entry_point, 0x10000008);
        assert_eq!(result.initial_sp, 0x20042000);
        assert_eq!(bus.xip().read16(0x10000008), Some(0xBF00));
    }

    #[test]
    fn entry_point_clears_thumb_bit() {
        let mut bus = ArbitratedBus::new();
        let data = make_sram_firmware(0x20042000, 0, &[0x00, 0xBF]);
        let elf_data = make_minimal_elf(0x20000000, 0x20000000, &data);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        // Reset vector had Thumb bit set, entry_point should have it cleared
        assert_eq!(result.entry_point & 1, 0);
    }

    #[test]
    fn invalid_elf_returns_error() {
        let mut bus = ArbitratedBus::new();
        let result = load_elf(&mut bus, &[0; 16]);
        assert!(matches!(result, Err(ElfError::ParseError(_))));
    }
}
