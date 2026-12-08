//! DWARF address ranges and source lines.
use addr2line::gimli::{self, EndianSlice, LittleEndian, SectionId};
use object::{Object, ObjectSection};

/// A source line covering a half-open byte-address range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineRow {
    /// First address.
    pub start: u32,
    /// Address after the row.
    pub end: u32,
    /// DWARF source path.
    pub file: String,
    /// One-based source line.
    pub line: u32,
}

/// Sorted source line ranges.
#[derive(Clone, Debug, Default)]
pub struct LineTable {
    /// All executable source rows.
    pub rows: Vec<LineRow>,
}

impl LineTable {
    /// Load DWARF from an ELF and enumerate rows within executable sections.
    pub fn from_object(file: &object::File<'_>, executable: &[(u64, u64)]) -> Result<Self, String> {
        let dwarf = gimli::Dwarf::load(
            |id: SectionId| -> Result<EndianSlice<'_, LittleEndian>, String> {
                let data = file
                    .section_by_name(id.name())
                    .map(|s| s.data().map_err(|e| e.to_string()))
                    .transpose()?
                    .unwrap_or(&[]);
                Ok(EndianSlice::new(data, LittleEndian))
            },
        )?;
        let ctx = addr2line::Context::from_dwarf(dwarf).map_err(|e| e.to_string())?;
        let mut rows = Vec::new();
        for &(start, len) in executable {
            let iter = ctx
                .find_location_range(start, start.saturating_add(len))
                .map_err(|e| e.to_string())?;
            for (addr, size, loc) in iter {
                if let (Some(file), Some(line)) = (loc.file, loc.line) {
                    if line == 0 {
                        continue;
                    }
                    let Ok(start) = u32::try_from(addr) else {
                        continue;
                    };
                    let Ok(end) = u32::try_from(addr.saturating_add(size)) else {
                        continue;
                    };
                    rows.push(LineRow {
                        start,
                        end,
                        file: file.into(),
                        line,
                    });
                }
            }
        }
        rows.sort_by(|a, b| {
            (a.start, a.end, &a.file, a.line).cmp(&(b.start, b.end, &b.file, b.line))
        });
        rows.dedup();
        Ok(Self { rows })
    }
    /// Look up an address in the line rows.
    pub fn line_of(&self, addr: u32) -> Option<&LineRow> {
        let i = self
            .rows
            .partition_point(|r| r.start <= addr)
            .checked_sub(1)?;
        let r = &self.rows[i];
        (addr < r.end).then_some(r)
    }
}
