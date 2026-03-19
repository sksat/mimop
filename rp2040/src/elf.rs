/// ELF loader for RP2040 firmware.
///
/// Parses ELF32 little-endian ARM binaries and loads LOAD segments
/// into the bus memory. Supports skip-boot mode (directly sets PC
/// from entry point).
use crate::bus::ArbitratedBus;

/// Read a 32-bit word from the bus memory regions (ROM, XIP, SRAM).
fn read_word_from_bus(bus: &ArbitratedBus, addr: u32) -> Option<u32> {
    if addr < 0x00004000 {
        bus.rom().read32(addr)
    } else if (0x10000000..0x10200000).contains(&addr) {
        bus.xip().read32(addr)
    } else if (0x20000000..0x20042000).contains(&addr) {
        bus.sram().read32(addr)
    } else {
        None
    }
}

#[derive(Debug)]
pub enum ElfError {
    ParseError(String),
    NoLoadSegments,
}

impl std::fmt::Display for ElfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ElfError::ParseError(msg) => write!(f, "ELF parse error: {}", msg),
            ElfError::NoLoadSegments => write!(f, "ELF contains no LOAD segments"),
        }
    }
}

impl std::error::Error for ElfError {}

/// Result of loading an ELF file.
#[derive(Debug)]
pub struct ElfLoadResult {
    /// Entry point address (reset vector, Thumb bit cleared).
    pub entry_point: u32,
    /// Initial stack pointer (from vector table word 0).
    pub initial_sp: u32,
    /// Vector table offset (VTOR) — lowest loaded segment address.
    pub vtor: u32,
    /// Number of segments loaded.
    pub segments_loaded: usize,
    /// Total bytes loaded.
    pub bytes_loaded: usize,
}

/// Load an ELF binary into the ArbitratedBus memory regions.
///
/// Segments are loaded at their physical addresses (p_addr).
/// After loading, performs Cortex-M reset sequence: reads initial SP from
/// `[entry_point]` and reset vector from `[entry_point+4]` (the vector table).
/// Returns the reset vector as entry_point and initial SP.
pub fn load_elf(bus: &mut ArbitratedBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    use object::LittleEndian;
    use object::read::elf::{ElfFile32, FileHeader};

    let elf = ElfFile32::<LittleEndian>::parse(elf_data)
        .map_err(|e| ElfError::ParseError(format!("ELF parse error: {}", e)))?;

    let header = elf.elf_header();

    let endian = LittleEndian;
    let segments = header
        .program_headers(endian, elf_data)
        .map_err(|e| ElfError::ParseError(format!("program headers: {}", e)))?;

    let mut segments_loaded = 0;
    let mut bytes_loaded = 0;
    let mut lowest_paddr: Option<u32> = None;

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
                    "segment at 0x{:08X} (size 0x{:X}) exceeds ROM region",
                    paddr, filesz
                )));
            }
            bus.rom_mut().load(paddr, data);
        } else if (0x10000000..0x10200000).contains(&paddr) {
            if end_addr > 0x10200000 {
                return Err(ElfError::ParseError(format!(
                    "segment at 0x{:08X} (size 0x{:X}) exceeds XIP region",
                    paddr, filesz
                )));
            }
            bus.xip_mut().load(paddr, data);
        } else if (0x20000000..0x20042000).contains(&paddr) {
            if end_addr > 0x20042000 {
                return Err(ElfError::ParseError(format!(
                    "segment at 0x{:08X} (size 0x{:X}) exceeds SRAM region",
                    paddr, filesz
                )));
            }
            bus.sram_mut().load(paddr, data);
        } else {
            // Skip segments that don't map to memory we handle
            continue;
        }

        segments_loaded += 1;
        bytes_loaded += filesz;
        lowest_paddr = Some(match lowest_paddr {
            None => paddr,
            Some(prev) => prev.min(paddr),
        });
    }

    if segments_loaded == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    // Cortex-M reset sequence: read SP and reset vector from the vector table.
    //
    // The vector table is at the lowest loaded segment address (typically 0x20000000
    // or 0x10000000). The ELF entry point may be either:
    // - The vector table base (our assembly firmware, linker default)
    // - The reset handler directly (cortex-m-rt sets entry = reset handler)
    //
    // We always read the vector table from the lowest segment to get initial SP
    // and reset vector, regardless of the ELF entry point.
    let vtor = lowest_paddr.ok_or(ElfError::NoLoadSegments)?;
    let initial_sp = read_word_from_bus(bus, vtor).ok_or_else(|| {
        ElfError::ParseError(format!(
            "cannot read initial SP from vector table at 0x{:08X}",
            vtor
        ))
    })?;
    let reset_vector = read_word_from_bus(bus, vtor + 4).ok_or_else(|| {
        ElfError::ParseError(format!(
            "cannot read reset vector from vector table at 0x{:08X}",
            vtor + 4
        ))
    })?;

    Ok(ElfLoadResult {
        entry_point: reset_vector & !1, // Clear Thumb bit
        initial_sp,
        vtor,
        segments_loaded,
        bytes_loaded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
