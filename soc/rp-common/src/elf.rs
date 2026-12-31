//! ELF loader for RP-family firmware.
//!
//! Parses ELF32 little-endian binaries and loads PT_LOAD segments into
//! the [`SimpleBus`] memory regions (ROM / XIP / SRAM), then performs the
//! Cortex-M reset sequence: initial SP from vector-table word 0, reset
//! vector from word 1. Region geometry comes from the bus, so the same
//! loader serves RP2040 and RP2350.
//!
//! The RISC-V path loads memory without a Cortex-M reset sequence.

use object::LittleEndian;
use object::read::elf::{ElfFile32, FileHeader};

use crate::bus::SimpleBus;
use crate::memory::FlatMemory;

#[derive(Debug)]
pub enum ElfError {
    ParseError(String),
    NoLoadSegments,
    UnsupportedMachine { e_machine: u16 },
}

impl std::fmt::Display for ElfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ElfError::ParseError(msg) => write!(f, "ELF parse error: {}", msg),
            ElfError::NoLoadSegments => write!(f, "ELF contains no LOAD segments"),
            ElfError::UnsupportedMachine { e_machine } => write!(
                f,
                "unsupported ELF machine type {e_machine}{}",
                if *e_machine == object::elf::EM_RISCV.0 {
                    " (RISC-V requires RP2350 DirectElf)"
                } else {
                    ""
                }
            ),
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
    load(bus, elf_data, object::elf::EM_ARM)
}

/// Load RISC-V firmware at its physical addresses. The SoC supplies the
/// optional boot metadata. The default PC is the lowest loaded address.
pub fn load_riscv_segments(
    bus: &mut SimpleBus,
    elf_data: &[u8],
) -> Result<ElfLoadResult, ElfError> {
    load(bus, elf_data, object::elf::EM_RISCV)
}

fn load(
    bus: &mut SimpleBus,
    elf_data: &[u8],
    machine: object::elf::Machine,
) -> Result<ElfLoadResult, ElfError> {
    let elf = ElfFile32::<LittleEndian>::parse(elf_data)
        .map_err(|e| ElfError::ParseError(format!("ELF parse error: {}", e)))?;
    let header = elf.elf_header();
    let endian = LittleEndian;
    let e_machine = header.e_machine.get(endian);
    if e_machine != machine {
        return Err(ElfError::UnsupportedMachine {
            e_machine: e_machine.0,
        });
    }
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
        if offset
            .checked_add(filesz)
            .is_none_or(|end| end > elf_data.len())
        {
            return Err(ElfError::ParseError(format!(
                "segment at offset 0x{:X} extends past end of file",
                offset
            )));
        }
        let data = &elf_data[offset..offset + filesz];

        if machine == object::elf::EM_RISCV && bus.rom().contains(paddr) {
            return Err(ElfError::ParseError(
                "RISC-V ROM boot is unsupported".into(),
            ));
        }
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

    if machine == object::elf::EM_RISCV {
        return Ok(ElfLoadResult {
            entry_point: lowest_paddr.unwrap(),
            initial_sp: 0,
            vtor: 0,
            segments_loaded,
            bytes_loaded,
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::MemoryMap;

    const TEST_MAP: MemoryMap = MemoryMap {
        rom_base: 0x0000_0000,
        rom_size: 16 * 1024,
        xip_base: 0x1000_0000,
        xip_size: 2 * 1024 * 1024,
        sram_base: 0x2000_0000,
        sram_size: 264 * 1024,
    };

    /// Minimal ELF32 with one LOAD segment and a parameterized e_machine.
    fn make_minimal_elf(e_machine: u16, paddr: u32, data: &[u8]) -> Vec<u8> {
        let mut elf = Vec::new();
        elf.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 1, 1, 0]);
        elf.extend_from_slice(&[0; 8]);
        elf.extend_from_slice(&2u16.to_le_bytes()); // e_type: ET_EXEC
        elf.extend_from_slice(&e_machine.to_le_bytes());
        elf.extend_from_slice(&1u32.to_le_bytes()); // e_version
        elf.extend_from_slice(&paddr.to_le_bytes()); // e_entry
        elf.extend_from_slice(&52u32.to_le_bytes()); // e_phoff
        elf.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
        elf.extend_from_slice(&0u32.to_le_bytes()); // e_flags
        elf.extend_from_slice(&52u16.to_le_bytes()); // e_ehsize
        elf.extend_from_slice(&32u16.to_le_bytes()); // e_phentsize
        elf.extend_from_slice(&1u16.to_le_bytes()); // e_phnum
        elf.extend_from_slice(&40u16.to_le_bytes()); // e_shentsize
        elf.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
        elf.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx
        // one PT_LOAD phdr
        elf.extend_from_slice(&1u32.to_le_bytes()); // p_type
        elf.extend_from_slice(&84u32.to_le_bytes()); // p_offset (52+32)
        elf.extend_from_slice(&paddr.to_le_bytes()); // p_vaddr
        elf.extend_from_slice(&paddr.to_le_bytes()); // p_paddr
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_filesz
        elf.extend_from_slice(&(data.len() as u32).to_le_bytes()); // p_memsz
        elf.extend_from_slice(&5u32.to_le_bytes()); // p_flags
        elf.extend_from_slice(&4u32.to_le_bytes()); // p_align
        elf.extend_from_slice(data);
        elf
    }

    /// Vector table (SP, reset) + a NOP-ish body at SRAM base.
    fn arm_firmware_bytes() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&0x2004_2000u32.to_le_bytes()); // SP
        data.extend_from_slice(&0x2000_0009u32.to_le_bytes()); // reset (Thumb)
        data.extend_from_slice(&0xBF00u16.to_le_bytes()); // NOP
        data
    }

    #[test]
    fn arm_elf_loads_and_runs_reset_sequence() {
        let elf = make_minimal_elf(object::elf::EM_ARM.0, 0x2000_0000, &arm_firmware_bytes());
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        let result = load_elf(&mut bus, &elf).expect("EM_ARM must load");
        assert_eq!(result.initial_sp, 0x2004_2000);
        assert_eq!(result.entry_point, 0x2000_0008, "Thumb bit cleared");
    }

    #[test]
    fn riscv_elf_is_rejected_with_clear_error() {
        let elf = make_minimal_elf(object::elf::EM_RISCV.0, 0x2000_0000, &arm_firmware_bytes());
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        let err = load_elf(&mut bus, &elf).expect_err("EM_RISCV must be rejected");
        assert!(matches!(
            err,
            ElfError::UnsupportedMachine { e_machine } if e_machine == object::elf::EM_RISCV.0
        ));
        let msg = err.to_string();
        assert!(msg.contains("RISC-V"), "message must name RISC-V: {msg}");
        assert!(
            msg.contains("DirectElf"),
            "message must identify the supported loader: {msg}"
        );
    }

    #[test]
    fn other_machines_also_rejected() {
        // e.g. EM_AVR (83) — wrong board entirely.
        let elf = make_minimal_elf(83, 0x2000_0000, &arm_firmware_bytes());
        let mut bus = SimpleBus::with_map(&TEST_MAP);
        assert!(matches!(
            load_elf(&mut bus, &elf),
            Err(ElfError::UnsupportedMachine { e_machine: 83 })
        ));
    }
}
