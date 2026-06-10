//! ELF loader for RP-family firmware.
//!
//! Parses ELF32 little-endian binaries and loads PT_LOAD segments into
//! the [`SimpleBus`] memory regions (ROM / XIP / SRAM), then performs the
//! Cortex-M reset sequence: initial SP from vector-table word 0, reset
//! vector from word 1. Region geometry comes from the bus, so the same
//! loader serves RP2040 and RP2350.

use object::LittleEndian;
use object::read::elf::{ElfFile32, FileHeader};

use crate::bus::SimpleBus;
use crate::memory::FlatMemory;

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

fn region_for(bus: &mut SimpleBus, paddr: u32) -> Option<&mut FlatMemory> {
    if bus.rom().contains(paddr) {
        Some(bus.rom_mut())
    } else if bus.xip().contains(paddr) {
        Some(bus.xip_mut())
    } else if bus.sram().contains(paddr) {
        Some(bus.sram_mut())
    } else {
        None
    }
}

/// Load an ELF binary into the bus memory regions and run the Cortex-M
/// reset sequence against the vector table at the lowest loaded address.
pub fn load_elf(bus: &mut SimpleBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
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

        let Some(region) = region_for(bus, paddr) else {
            // Skip segments that don't map to memory we handle.
            continue;
        };
        let end = paddr.wrapping_add(filesz as u32);
        if end > region.base().wrapping_add(region.size() as u32) {
            return Err(ElfError::ParseError(format!(
                "segment at 0x{:08X} (size 0x{:X}) exceeds memory region",
                paddr, filesz
            )));
        }
        region.load(paddr, data);

        segments_loaded += 1;
        bytes_loaded += filesz;
        lowest_paddr = Some(lowest_paddr.map_or(paddr, |prev: u32| prev.min(paddr)));
    }

    if segments_loaded == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    // Cortex-M reset sequence: SP from word 0, reset vector from word 1
    // of the vector table (lowest loaded address).
    let vtor = lowest_paddr.unwrap();
    let read32 = |bus: &mut SimpleBus, addr: u32| {
        region_for(bus, addr)
            .and_then(|r| r.read32(addr))
            .ok_or_else(|| {
                ElfError::ParseError(format!("vector table read at 0x{:08X} failed", addr))
            })
    };
    let initial_sp = read32(bus, vtor)?;
    let reset_vector = read32(bus, vtor + 4)?;

    Ok(ElfLoadResult {
        entry_point: reset_vector & !1,
        initial_sp,
        vtor,
        segments_loaded,
        bytes_loaded,
    })
}
