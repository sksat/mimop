//! Firmware ELF parsing and code bytes.
use crate::{lines::LineTable, symbols::Symbols};
use object::{Object, ObjectSection, SectionFlags};

/// Supported instruction sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Isa {
    /// ARM Thumb instructions.
    Thumb,
    /// AVR instructions.
    Avr,
}

impl Isa {
    /// Stable JSON spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Thumb => "thumb",
            Self::Avr => "avr",
        }
    }
}

/// File-backed allocated sections, addressed by virtual byte address.
#[derive(Clone, Debug, Default)]
pub struct CodeImage {
    /// Section start and bytes in ascending address order.
    pub sections: Vec<(u32, Vec<u8>)>,
}

impl CodeImage {
    /// A single section, useful for synthetic execution tests.
    pub fn from_bytes(addr: u32, bytes: Vec<u8>) -> Self {
        Self {
            sections: vec![(addr, bytes)],
        }
    }
    /// Reads a little-endian halfword only if both bytes are file-backed.
    pub fn read_u16(&self, addr: u32) -> Option<u16> {
        let i = self
            .sections
            .partition_point(|(start, _)| *start <= addr)
            .checked_sub(1)?;
        let (start, bytes) = &self.sections[i];
        let off = usize::try_from(addr - *start).ok()?;
        Some(u16::from_le_bytes([*bytes.get(off)?, *bytes.get(off + 1)?]))
    }
}

/// Parsed firmware metadata owned independently of the input bytes.
#[derive(Clone, Debug)]
pub struct FirmwareInfo {
    /// Instruction set.
    pub isa: Isa,
    /// Allocated, file-backed code and data sections.
    pub image: CodeImage,
    /// File-backed executable address ranges, in ascending order.
    pub executable_sections: Vec<(u32, u32)>,
    /// Function and fallback labels.
    pub symbols: Symbols,
    /// DWARF line rows, when present.
    pub lines: Option<LineTable>,
    /// Reason the line table is unavailable, if applicable.
    pub lines_error: Option<String>,
}

impl FirmwareInfo {
    /// Parses an ARM or AVR ELF. Unsupported machine types are rejected.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let file = object::File::parse(bytes).map_err(|e| e.to_string())?;
        let isa = match file.architecture() {
            object::Architecture::Arm => Isa::Thumb,
            object::Architecture::Avr => Isa::Avr,
            other => return Err(format!("unsupported ELF architecture: {other:?}")),
        };
        let mut image = CodeImage::default();
        let mut executable = Vec::new();
        let mut executable_sections = Vec::new();
        for section in file.sections() {
            if let SectionFlags::Elf { sh_flags } = section.flags() {
                if sh_flags & u64::from(object::elf::SHF_ALLOC) == 0 {
                    continue;
                }
                if sh_flags & u64::from(object::elf::SHF_EXECINSTR) != 0 {
                    executable.push((section.address(), section.size()));
                }
                if section.file_range().is_some()
                    && !section.data().map_err(|e| e.to_string())?.is_empty()
                {
                    let addr = u32::try_from(section.address())
                        .map_err(|_| "section address exceeds u32")?;
                    let data = section.data().map_err(|e| e.to_string())?;
                    if sh_flags & u64::from(object::elf::SHF_EXECINSTR) != 0 {
                        let end = addr
                            .checked_add(
                                u32::try_from(data.len()).map_err(|_| "section too large")?,
                            )
                            .ok_or("section end exceeds u32")?;
                        executable_sections.push((addr, end));
                    }
                    image.sections.push((addr, data.to_vec()));
                }
            }
        }
        image.sections.sort_by_key(|x| x.0);
        executable_sections.sort_by_key(|x| x.0);
        let symbols = Symbols::from_object(&file, isa, &executable);
        let (lines, lines_error) = match LineTable::from_object(&file, &executable) {
            Ok(table) if !table.rows.is_empty() => (Some(table), None),
            Ok(_) => (None, Some("no executable DWARF line rows".into())),
            Err(reason) => (None, Some(reason)),
        };
        Ok(Self {
            isa,
            image,
            executable_sections,
            symbols,
            lines,
            lines_error,
        })
    }
}
