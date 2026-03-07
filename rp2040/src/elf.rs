/// ELF loader for RP2040 firmware.
///
/// Parses ELF32 little-endian ARM binaries and loads LOAD segments
/// into the bus memory. Supports skip-boot mode (directly sets PC
/// from entry point).

use crate::bus::SimpleBus;

#[derive(Debug)]
pub enum ElfError {
    ParseError(String),
    NoLoadSegments,
}

/// Result of loading an ELF file.
#[derive(Debug)]
pub struct ElfLoadResult {
    /// Entry point address (Thumb bit cleared).
    pub entry_point: u32,
    /// Number of segments loaded.
    pub segments_loaded: usize,
    /// Total bytes loaded.
    pub bytes_loaded: usize,
}

/// Load an ELF binary into the SimpleBus memory regions.
///
/// Segments are loaded at their physical addresses (p_addr).
/// Returns the entry point and load statistics.
pub fn load_elf(bus: &mut SimpleBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    use object::read::elf::{ElfFile32, FileHeader};
    use object::LittleEndian;

    let elf = ElfFile32::<LittleEndian>::parse(elf_data)
        .map_err(|e| ElfError::ParseError(format!("ELF parse error: {}", e)))?;

    let header = elf.elf_header();
    let entry = header.e_entry.get(LittleEndian);

    let endian = LittleEndian;
    let segments = header
        .program_headers(endian, elf_data)
        .map_err(|e| ElfError::ParseError(format!("program headers: {}", e)))?;

    let mut segments_loaded = 0;
    let mut bytes_loaded = 0;

    for phdr in segments {
        // Only load PT_LOAD segments
        if phdr.p_type.get(endian) != object::elf::PT_LOAD {
            continue;
        }

        let paddr = phdr.p_paddr.get(endian);
        let filesz = phdr.p_filesz.get(endian) as usize;
        let offset = phdr.p_offset.get(endian) as usize;

        if filesz == 0 {
            continue;
        }

        if offset + filesz > elf_data.len() {
            return Err(ElfError::ParseError(format!(
                "segment at offset 0x{:X} extends past end of file",
                offset
            )));
        }

        let data = &elf_data[offset..offset + filesz];

        // Determine which memory region to load into, validating end address
        let end_addr = paddr.wrapping_add(filesz as u32);
        if paddr < 0x00004000 {
            if end_addr > 0x00004000 {
                return Err(ElfError::ParseError(format!(
                    "segment at 0x{:08X} (size 0x{:X}) exceeds ROM region", paddr, filesz
                )));
            }
            bus.rom_mut().load(paddr, data);
        } else if paddr >= 0x10000000 && paddr < 0x10200000 {
            if end_addr > 0x10200000 {
                return Err(ElfError::ParseError(format!(
                    "segment at 0x{:08X} (size 0x{:X}) exceeds XIP region", paddr, filesz
                )));
            }
            bus.xip_mut().load(paddr, data);
        } else if paddr >= 0x20000000 && paddr < 0x20042000 {
            if end_addr > 0x20042000 {
                return Err(ElfError::ParseError(format!(
                    "segment at 0x{:08X} (size 0x{:X}) exceeds SRAM region", paddr, filesz
                )));
            }
            bus.sram_mut().load(paddr, data);
        } else {
            // Skip segments that don't map to memory we handle
            continue;
        }

        segments_loaded += 1;
        bytes_loaded += filesz;
    }

    if segments_loaded == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    Ok(ElfLoadResult {
        entry_point: entry & !1, // Clear Thumb bit
        segments_loaded,
        bytes_loaded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Create a minimal valid ELF32 binary with one LOAD segment.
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

    #[test]
    fn load_to_sram() {
        let mut bus = SimpleBus::new();
        let code = [0x2A, 0x20]; // MOVS R0, #42 (little-endian)
        let elf_data = make_minimal_elf(0x20000001, 0x20000000, &code);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        assert_eq!(result.entry_point, 0x20000000); // Thumb bit cleared
        assert_eq!(result.segments_loaded, 1);
        assert_eq!(result.bytes_loaded, 2);

        // Verify data loaded
        assert_eq!(bus.sram().read16(0x20000000), Some(0x202A));
    }

    #[test]
    fn load_to_xip() {
        let mut bus = SimpleBus::new();
        let code = [0x00, 0xBF]; // NOP
        let elf_data = make_minimal_elf(0x10000001, 0x10000000, &code);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        assert_eq!(result.entry_point, 0x10000000);
        assert_eq!(bus.xip().read16(0x10000000), Some(0xBF00));
    }

    #[test]
    fn entry_point_clears_thumb_bit() {
        let mut bus = SimpleBus::new();
        let code = [0x00, 0xBF];
        let elf_data = make_minimal_elf(0x20000001, 0x20000000, &code);
        let result = load_elf(&mut bus, &elf_data).unwrap();
        assert_eq!(result.entry_point, 0x20000000);
    }

    #[test]
    fn invalid_elf_returns_error() {
        let mut bus = SimpleBus::new();
        let result = load_elf(&mut bus, &[0; 16]);
        assert!(matches!(result, Err(ElfError::ParseError(_))));
    }
}
