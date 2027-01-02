//! What the USB drive of the boot ROM takes from a UF2 file (RP2040 §2.8.4.2, RP2350 §5.5.2).
use std::{collections::BTreeSet, ops::Range};

pub const PAGE: usize = 256;
const BLOCK: usize = 512;
const MAGIC: [u32; 3] = [0x0a32_4655, 0x9e5d_5157, 0x0ab1_6f30];
const NOT_MAIN_FLASH: u32 = 1;
const HAS_FAMILY: u32 = 0x2000;
const HAS_EXTENSION: u32 = 0x8000;
/// Marks the block that picotool adds as the workaround of RP2350-E10.
const IGNORE_BLOCK: u32 = 0x9957_e304;

pub fn is_uf2(file: &[u8]) -> bool {
    file.starts_with(b"UF2\n")
}

/// A UF2 file with these pages.
pub fn write(family: u32, pages: &[(u32, &[u8; PAGE])]) -> Vec<u8> {
    let mut file = Vec::with_capacity(pages.len() * BLOCK);
    for (number, (address, page)) in pages.iter().enumerate() {
        let mut block = [0; BLOCK];
        for (at, word) in [
            (0, MAGIC[0]),
            (4, MAGIC[1]),
            (8, HAS_FAMILY),
            (12, *address),
            (16, PAGE as u32),
            (20, number as u32),
            (24, pages.len() as u32),
            (28, family),
            (BLOCK - 4, MAGIC[2]),
        ] {
            block[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        block[32..][..PAGE].copy_from_slice(*page);
        file.extend(block);
    }
    file
}

/// What a chip takes.
pub struct Rules {
    pub chip: &'static str,
    pub families: &'static [u32],
    /// Blocks in flash are aligned, and wrap at the end of the flash.
    pub flash: Range<u32>,
    pub ram: Range<u32>,
    /// Whether the chip knows the extension that marks a block to ignore.
    pub skips_marked: bool,
}

/// A complete binary. It goes either to flash or to RAM.
#[derive(Debug, PartialEq, Eq)]
pub struct Binary<'a> {
    pub ram: bool,
    pub family: u32,
    /// Address and contents, in the order of the file.
    pub pages: Vec<(u32, &'a [u8; PAGE])>,
}
impl Binary<'_> {
    pub fn start(&self) -> u32 {
        self.pages.iter().map(|p| p.0).min().unwrap_or(0)
    }
    pub fn size(&self) -> usize {
        self.pages.len() * PAGE
    }
    /// The address after the last page.
    pub fn end(&self) -> u32 {
        let last = self.pages.iter().map(|p| p.0).max().unwrap_or(0);
        last + PAGE as u32
    }
    /// Erases and programs the sectors of a flash binary. `update` takes an offset in the flash, a
    /// length, and the data, or `None` to erase.
    pub fn program(
        &self,
        base: u32,
        flash_size: usize,
        mut update: impl FnMut(usize, usize, Option<&[u8]>) -> Option<()>,
    ) -> Option<()> {
        const SECTOR: usize = 4096;
        let mut erased = BTreeSet::new();
        for (address, page) in &self.pages {
            let offset = (address - base) as usize % flash_size;
            if erased.insert(offset / SECTOR) {
                update(offset / SECTOR * SECTOR, SECTOR, None)?;
            }
            update(offset, PAGE, Some(page.as_slice()))?;
        }
        Some(())
    }
}

/// Reads the blocks the way the drive receives them. Unlike the drive, which ignores a file that
/// it cannot use, this says why.
pub fn read<'a>(file: &'a [u8], rules: &Rules) -> Result<Binary<'a>, String> {
    if !is_uf2(file) {
        return Err("not a UF2 file".into());
    }
    let mut foreign = None;
    let mut transfer = None;
    let mut seen = BTreeSet::new();
    let mut pages = vec![];
    for block in file.as_chunks::<BLOCK>().0 {
        let word = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().unwrap());
        let [address, size, number, count, family] = [12, 16, 20, 24, 28].map(word);
        let flags = word(8);
        if [word(0), word(4), word(BLOCK - 4)] != MAGIC || flags & NOT_MAIN_FLASH != 0 {
            continue;
        }
        if rules.skips_marked && flags & HAS_EXTENSION != 0 && word(32 + PAGE) == IGNORE_BLOCK {
            continue;
        }
        if flags & HAS_FAMILY == 0 || !rules.families.contains(&family) {
            foreign = Some((flags & HAS_FAMILY != 0).then_some(family));
            continue;
        }
        let fits = |range: &Range<u32>| {
            range.contains(&address) && range.end - address >= PAGE as u32 && size == PAGE as u32
        };
        let ram = fits(&rules.ram);
        if number >= count || !ram && (!fits(&rules.flash) || address % PAGE as u32 != 0) {
            return Err(format!(
                "a block of the UF2 file does not fit the {}: block {number} of {count}, {size} bytes at 0x{address:08x}",
                rules.chip
            ));
        }
        if transfer != Some((count, family, ram)) {
            // The drive has already written the pages of the transfer that it gives up.
            if ram || transfer.is_some_and(|t| t.2) {
                pages.clear();
            }
            transfer = Some((count, family, ram));
            seen.clear();
        }
        if seen.insert(number) {
            pages.push((address, block[32..].first_chunk().unwrap()));
        }
        if seen.len() == count as usize {
            return Ok(Binary { ram, family, pages });
        }
    }
    Err(match (transfer, foreign) {
        (Some((count, ..)), _) => {
            format!("the UF2 file has only {} of its {count} blocks", seen.len())
        }
        (None, Some(Some(family))) => format!(
            "the UF2 file is for another chip, not for the {}: its family ID is 0x{family:08x}",
            rules.chip
        ),
        (None, Some(None)) => "the UF2 file has no family ID".into(),
        (None, None) => "the UF2 file has no data".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules = Rules {
        chip: "test chip",
        families: &[7, 8],
        flash: 0x1000_0000..0x1100_0000,
        ram: 0x2000_0000..0x2000_1000,
        skips_marked: true,
    };
    struct Block {
        family: Option<u32>,
        address: u32,
        number: u32,
        count: u32,
        flags: u32,
    }
    const FIRST: Block = Block {
        family: Some(7),
        address: 0x1000_0000,
        number: 0,
        count: 1,
        flags: 0,
    };
    fn file(blocks: &[Block]) -> Vec<u8> {
        let mut file = vec![];
        for (i, b) in blocks.iter().enumerate() {
            let mut block = write(b.family.unwrap_or(0), &[(b.address, &[i as u8; PAGE])]);
            let flags = b.flags | b.family.map_or(0, |_| HAS_FAMILY);
            for (at, word) in [(8, flags), (20, b.number), (24, b.count)] {
                block[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
            }
            file.extend(block);
        }
        file
    }
    fn addresses(blocks: &[Block]) -> Result<Vec<(u32, u8)>, String> {
        read(&file(blocks), &RULES).map(|b| b.pages.iter().map(|p| (p.0, p.1[0])).collect())
    }

    #[test]
    fn a_binary_is_complete_when_every_block_was_seen() {
        let block = |number, address| Block {
            number,
            address,
            count: 2,
            ..FIRST
        };
        // Repeated blocks count once, and nothing follows a complete binary.
        let blocks = [
            block(1, 0x1000_0100),
            block(1, 0x1000_0100),
            block(0, 0x1000_0000),
            FIRST,
        ];
        assert_eq!(
            addresses(&blocks).unwrap(),
            [(0x1000_0100, 0), (0x1000_0000, 2)]
        );
        let error = addresses(&blocks[..2]).unwrap_err();
        assert_eq!(error, "the UF2 file has only 1 of its 2 blocks");
    }

    #[test]
    fn a_new_transfer_replaces_the_old_one() {
        // pico-sdk puts such a block first as its workaround for RP2350-E10.
        let first = Block {
            family: Some(8),
            address: 0x10ff_ff00,
            count: 2,
            ..FIRST
        };
        let sdk = file(&[first, FIRST]);
        let addresses = |binary: Binary| {
            binary
                .pages
                .iter()
                .map(|p| (p.0, p.1[0]))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            addresses(read(&sdk, &RULES).unwrap()),
            [(0x10ff_ff00, 0), (0x1000_0000, 1)]
        );
        // picotool marks it, so that a chip without the erratum keeps the last sector.
        let mut marked = sdk;
        marked[9] |= 0x80;
        marked[32 + PAGE..][..4].copy_from_slice(&IGNORE_BLOCK.to_le_bytes());
        let pages = |skips_marked| {
            let rules = Rules {
                skips_marked,
                ..RULES
            };
            read(&marked, &rules).unwrap().pages.len()
        };
        assert_eq!([pages(true), pages(false)], [1, 2]);
        let ram = Block {
            address: 0x2000_0001,
            ..FIRST
        };
        let half = Block { count: 2, ..FIRST };
        let binary = file(&[half, ram]);
        let binary = read(&binary, &RULES).unwrap();
        assert!(binary.ram);
        assert_eq!((binary.start(), binary.end()), (0x2000_0001, 0x2000_0101));
    }

    #[test]
    fn errors() {
        for (block, message) in [
            (
                Block {
                    family: Some(9),
                    ..FIRST
                },
                "the UF2 file is for another chip, not for the test chip: its family ID is 0x00000009",
            ),
            (
                Block {
                    family: None,
                    ..FIRST
                },
                "the UF2 file has no family ID",
            ),
            (
                Block {
                    flags: NOT_MAIN_FLASH,
                    ..FIRST
                },
                "the UF2 file has no data",
            ),
            (
                Block {
                    address: 0x2000_0f01,
                    ..FIRST
                },
                "a block of the UF2 file does not fit the test chip: block 0 of 1, 256 bytes at 0x20000f01",
            ),
            (
                Block {
                    address: 0x1000_0080,
                    ..FIRST
                },
                "a block of the UF2 file does not fit the test chip: block 0 of 1, 256 bytes at 0x10000080",
            ),
        ] {
            assert_eq!(addresses(&[block]).unwrap_err(), message);
        }
        assert_eq!(read(b"\x7fELF", &RULES).unwrap_err(), "not a UF2 file");
    }

    #[test]
    fn programming_erases_each_sector_once_and_wraps() {
        let block = |number, address| Block {
            number,
            address,
            count: 3,
            ..FIRST
        };
        let binary = file(&[
            block(0, 0x1000_2000),
            block(1, 0x1000_2100),
            block(2, 0x1000_5000),
        ]);
        let mut calls = vec![];
        read(&binary, &RULES)
            .unwrap()
            .program(0x1000_0000, 0x4000, |offset, len, data| {
                calls.push((offset, len, data.map(|d| d[0])));
                Some(())
            })
            .unwrap();
        assert_eq!(
            calls,
            [
                (0x2000, 4096, None),
                (0x2000, 256, Some(0)),
                (0x2100, 256, Some(1)),
                (0x1000, 4096, None),
                (0x1000, 256, Some(2)),
            ]
        );
    }
}
