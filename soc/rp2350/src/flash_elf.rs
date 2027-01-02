//! Flash-only ELF loading for execution through the RP2350 mask ROM.

use mimop_rp_common::bus::SimpleBus;
use mimop_rp_common::elf::{ElfError, ElfLoadResult};
use object::LittleEndian;
use object::elf::{FileHeader32, PT_LOAD};
use object::read::elf::{FileHeader, ProgramHeader};

pub fn load_flash_elf(bus: &mut SimpleBus, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    let header = FileHeader32::<LittleEndian>::parse(data)
        .map_err(|e| ElfError::ParseError(format!("ELF header: {e}")))?;
    if !matches!(
        header.e_machine(LittleEndian),
        object::elf::EM_ARM | object::elf::EM_RISCV
    ) {
        return Err(ElfError::UnsupportedMachine {
            e_machine: header.e_machine(LittleEndian).0,
        });
    }
    let headers = header
        .program_headers(LittleEndian, data)
        .map_err(|e| ElfError::ParseError(format!("program headers: {e}")))?;
    let mut loads = Vec::new();
    for phdr in headers {
        if phdr.p_type(LittleEndian) != PT_LOAD || phdr.p_filesz(LittleEndian) == 0 {
            continue;
        }
        let address = phdr.p_paddr(LittleEndian);
        let size = phdr.p_filesz(LittleEndian) as usize;
        let offset = phdr.p_offset(LittleEndian) as usize;
        let end = address
            .checked_add(size as u32)
            .ok_or_else(|| ElfError::ParseError("flash segment address overflow".into()))?;
        if address < 0x1000_0000 || end > 0x1000_0000 + bus.xip().size() as u32 {
            return Err(ElfError::ParseError(format!(
                "rom-flash requires flash-range PT_LOAD segments; segment at 0x{address:08x}"
            )));
        }
        let bytes = data
            .get(offset..offset.saturating_add(size))
            .ok_or_else(|| ElfError::ParseError("segment exceeds ELF file".into()))?;
        loads.push((address, bytes));
    }
    if loads.is_empty() {
        return Err(ElfError::ParseError(
            "rom-flash requires a flash-range payload".into(),
        ));
    }
    let bytes_loaded = loads.iter().map(|(_, bytes)| bytes.len()).sum();
    let segments_loaded = loads.len();
    for (address, bytes) in loads {
        bus.xip_mut().load(address, bytes);
    }
    Ok(ElfLoadResult {
        entry_point: 0,
        initial_sp: 0,
        vtor: 0,
        segments_loaded,
        bytes_loaded,
    })
}
