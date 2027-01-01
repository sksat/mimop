//! ELF32 little-endian ARM loader; PT_LOAD physical addresses are load addresses.
use crate::v7m::bus::V7mBus;
use object::{
    LittleEndian,
    read::elf::{ElfFile32, FileHeader},
};

/// Image installation bypasses guest flash programming and bus side effects.
pub trait ElfTarget: V7mBus {
    fn load_segment(&mut self, addr: u32, end: u32, content: &[u8]) -> Result<(), ElfError>
    where
        Self: Sized,
    {
        load_default_segment(self, addr, end, content)
    }
    fn flash_offset(addr: u32, end: u32) -> Option<usize> {
        (addr >= Self::FLASH_BASE && end <= Self::FLASH_BASE + Self::FLASH_SIZE)
            .then(|| (addr - Self::FLASH_BASE) as usize)
    }
    fn load_flash(&mut self, offset: usize, bytes: &[u8]);
    fn load_sram(&mut self, offset: usize, bytes: &[u8]);
}

#[derive(Debug)]
/// ELF load or boot failure.
pub enum ElfError {
    /// ELF header or structure is invalid.
    Parse(String),
    /// ELF targets another machine.
    Machine(u16),
    /// Load segment cannot fit its declared memory range.
    Segment(String),
    /// ELF has no nonempty loadable segments.
    NoSegments,
    /// Boot vectors cannot start Thumb execution.
    Reset(String),
}
impl std::fmt::Display for ElfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "invalid ELF: {message}"),
            Self::Machine(machine) => write!(f, "unsupported ELF machine {machine}; expected ARM"),
            Self::Segment(message) => write!(f, "invalid load segment: {message}"),
            Self::NoSegments => write!(f, "ELF has no loadable segments"),
            Self::Reset(message) => write!(f, "invalid reset vector: {message}"),
        }
    }
}
impl std::error::Error for ElfError {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Loaded image boot vectors and segment counts.
pub struct ElfLoadResult {
    /// Thumb reset entry address.
    pub entry: u32,
    /// Initial main stack pointer.
    pub initial_sp: u32,
    /// Number of loaded PT_LOAD segments.
    pub segments_loaded: usize,
    /// Number of loaded file bytes.
    pub bytes_loaded: usize,
    /// Flash address used for the initial stack and reset vectors.
    pub vector_base: u32,
}
/// Load ARM ELF segments and inspect boot vectors.
pub fn load_elf<B: ElfTarget>(bus: &mut B, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    load_elf_with_vector_fallback(bus, data, None)
}

/// Load ARM ELF segments, selecting a fallback vector table only when its image starts there.
pub fn load_elf_with_vector_fallback<B: ElfTarget>(
    bus: &mut B,
    data: &[u8],
    fallback: Option<u32>,
) -> Result<ElfLoadResult, ElfError> {
    if data.get(4..6) != Some(&[1, 1][..]) {
        return Err(ElfError::Parse("expected ELFCLASS32 little-endian".into()));
    }
    let elf = ElfFile32::<LittleEndian>::parse(data).map_err(|e| ElfError::Parse(e.to_string()))?;
    let header = elf.elf_header();
    let endian = LittleEndian;
    if header.e_machine.get(endian) != object::elf::EM_ARM {
        return Err(ElfError::Machine(header.e_machine.get(endian).0));
    }
    let segments = header
        .program_headers(endian, data)
        .map_err(|e| ElfError::Parse(e.to_string()))?;
    let (mut count, mut bytes) = (0, 0);
    let (mut lowest_flash, mut loaded_at_zero) = (None, false);
    for ph in segments {
        if ph.p_type.get(endian) != object::elf::PT_LOAD {
            continue;
        }
        let (addr, memsz, filesz, offset) = (
            ph.p_paddr.get(endian),
            ph.p_memsz.get(endian),
            ph.p_filesz.get(endian),
            ph.p_offset.get(endian) as usize,
        );
        // NOLOAD PT_LOAD entries reserve VMA memory; startup code initializes it.
        if filesz == 0 {
            continue;
        }
        if memsz == 0 {
            continue;
        }
        let end = addr
            .checked_add(memsz)
            .ok_or_else(|| ElfError::Segment(format!("range overflow at {addr:#x}")))?;
        let file_end = offset
            .checked_add(filesz as usize)
            .ok_or_else(|| ElfError::Segment("file range overflow".into()))?;
        let content = data.get(offset..file_end).ok_or_else(|| {
            ElfError::Segment(format!("truncated segment {addr:#010x}..{end:#010x}"))
        })?;
        if filesz > memsz {
            return Err(ElfError::Segment(format!(
                "filesz exceeds memsz in {addr:#010x}..{end:#010x}"
            )));
        }
        if B::flash_offset(addr, end).is_some() {
            lowest_flash = Some(lowest_flash.map_or(addr, |lowest: u32| lowest.min(addr)));
            loaded_at_zero |= addr == 0;
        }
        bus.load_segment(addr, end, content)?;
        count += 1;
        bytes += filesz as usize;
    }
    if count == 0 {
        return Err(ElfError::NoSegments);
    }
    let vector_base = match fallback {
        Some(base) if !loaded_at_zero && lowest_flash == Some(base) => base,
        _ => B::BOOT_VECTOR_BASE,
    };
    let sp = bus
        .peek(vector_base, 4)
        .ok_or_else(|| ElfError::Reset("initial SP vector unavailable".into()))?;
    let reset = bus
        .peek(vector_base + 4, 4)
        .ok_or_else(|| ElfError::Reset("reset vector unavailable".into()))?;
    if reset & 1 == 0 {
        return Err(ElfError::Reset(format!(
            "reset vector {reset:#010x} lacks Thumb bit"
        )));
    }
    Ok(ElfLoadResult {
        entry: reset & !1,
        initial_sp: sp,
        segments_loaded: count,
        bytes_loaded: bytes,
        vector_base,
    })
}

fn load_default_segment<B: ElfTarget>(
    bus: &mut B,
    addr: u32,
    end: u32,
    content: &[u8],
) -> Result<(), ElfError> {
    let memsz = end - addr;
    let filesz = content.len() as u32;
    if let Some(offset) = B::flash_offset(addr, end) {
        if filesz != memsz {
            return Err(ElfError::Segment(format!(
                "flash segment {addr:#010x}..{end:#010x} has uninitialized tail"
            )));
        }
        bus.load_flash(offset, content);
    } else if let Some(off) = B::sram_offset(addr, memsz) {
        bus.load_sram(off, content);
        if memsz > filesz {
            bus.load_sram(off + filesz as usize, &vec![0; (memsz - filesz) as usize]);
        }
    } else {
        return Err(ElfError::Segment(format!(
            "segment {addr:#010x}..{end:#010x} outside memory"
        )));
    }
    Ok(())
}
