//! ELF loader for RP2040 firmware — thin shim over the RP-family loader.
//!
//! The actual segment placement + Cortex-M reset sequence lives in
//! `essiun_rp_common::elf` (region geometry comes from the bus, shared
//! with RP2350). This module keeps the rp2040-facing signature over
//! `ArbitratedBus` and re-exports the result/error types at the old
//! paths.

use crate::bus::ArbitratedBus;

pub use essiun_rp_common::elf::{ElfError, ElfLoadResult};

/// Load an ELF binary into the bus memory regions and perform the
/// Cortex-M reset sequence (SP from vector-table word 0, reset vector
/// from word 1, Thumb bit cleared).
pub fn load_elf(bus: &mut ArbitratedBus, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    essiun_rp_common::elf::load_elf(bus.memory_mut(), elf_data)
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
