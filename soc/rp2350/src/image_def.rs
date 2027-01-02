//! RP2350 flash-image metadata (`IMAGE_DEF`) discovery.
//!
//! The boot ROM's flash image boot searches the first 4 KiB of XIP for a
//! closed block loop containing an executable `IMAGE_DEF` for the selected CPU, and
//! takes the initial PC/SP/VTOR from it (datasheet §5.1.12, §5.1.5.2,
//! §5.9.1–5.9.5). The ELF program headers do not describe boot state:
//! pico-sdk's `e_entry` deliberately re-enters through the boot ROM vector
//! table rather than pointing at the application reset handler.

use crate::system::Arch;
use object::LittleEndian;
use object::read::elf::{ElfFile32, FileHeader};

/// Base of the XIP window the boot ROM scans for a block loop.
pub const XIP_BASE: u32 = 0x1000_0000;
/// Flash image boot searches the first 4 KiB (datasheet §5.1.5.2).
pub const SEARCH_WINDOW: usize = 4 * 1024;
/// `PICOBIN_BLOCK_MARKER_START`.
pub const BLOCK_MARKER_START: u32 = 0xFFFF_DED3;
/// `PICOBIN_BLOCK_MARKER_END`.
pub const BLOCK_MARKER_END: u32 = 0xAB12_3579;

/// Boot state derived from an `IMAGE_DEF` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BootTarget {
    /// Initial PC, Thumb bit cleared (the M33 PC stores instruction addresses).
    pub pc: u32,
    /// Initial main stack pointer.
    pub sp: u32,
    /// Optional ENTRY_POINT stack limit (`MSPLIM`).
    pub msplim: Option<u32>,
    /// Vector table address the boot ROM would write to VTOR.
    pub vtor: u32,
    pub arch: Arch,
}

const ITEM_IMAGE_TYPE: u8 = 0x42;
const ITEM_VECTOR_TABLE: u8 = 0x03;
const ITEM_ENTRY_POINT: u8 = 0x44;
const ITEM_PARTITION_TABLE: u8 = 0x0A;
const ITEM_LAST: u8 = 0x7F;
const TWO_BYTE_SIZE: u8 = 0x80;

const IMAGE_TYPE_EXE: u16 = 1;
const EXE_CPU_ARM: u16 = 0;
const EXE_CPU_RISCV: u16 = 1;
const EXE_CHIP_RP2350: u16 = 1;
const IMAGE_TYPE_MASK: u16 = 0x000F;
const EXE_CPU_MASK: u16 = 0x0700;
const EXE_CPU_SHIFT: u32 = 8;
const EXE_CHIP_MASK: u16 = 0x7000;
const EXE_CHIP_SHIFT: u32 = 12;

// IMAGE_DEF blocks are limited to 384 bytes (datasheet §5.9.1).
const MAX_BLOCK_WORDS: usize = 384 / 4;
const MAX_PARTITION_TABLE_WORDS: usize = 640 / 4;
const MAX_ITEMS: usize = 64;

#[derive(Clone, Copy)]
struct Item {
    kind: u8,
    two_byte_size: bool,
    start: usize,
    words: usize,
}

#[derive(Clone, Copy)]
struct EntryPoint {
    pc: u32,
    sp: u32,
    msplim: Option<u32>,
}

#[derive(Clone, Copy, Default)]
struct ImageDefBoot {
    vector: Option<u32>,
    entry: Option<EntryPoint>,
}

fn read_u16(buf: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buf.get(off..off + 2)?.try_into().ok()?))
}

fn read_u32(buf: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(off..off + 4)?.try_into().ok()?))
}

// The vector table may sit anywhere in the image; only the first block of
// the loop is confined to the 4 KiB search window. A table outside XIP
// (e.g. copied to SRAM by a LOAD_MAP) is not followed: the caller then falls
// back to the DirectElf rule.
fn at(addr: u32, base: u32) -> Option<usize> {
    let off = addr.checked_sub(base)? as usize;
    (off & 3 == 0).then_some(off)
}

/// Parse one block. `items` excludes the LAST item; the returned link is the
/// signed byte offset to the next block header (datasheet §5.9.1).
fn parse_block(xip: &[u8], off: usize) -> Option<(Vec<Item>, i32)> {
    parse_block_of(MAX_BLOCK_WORDS, xip, off)
}

fn parse_block_of(max_words: usize, xip: &[u8], off: usize) -> Option<(Vec<Item>, i32)> {
    if read_u32(xip, off)? != BLOCK_MARKER_START {
        return None;
    }
    let mut items = Vec::new();
    let mut pos = off + 4;
    let mut item_words = 0usize;
    for _ in 0..MAX_ITEMS {
        let flags = *xip.get(pos)?;
        if flags & !TWO_BYTE_SIZE == ITEM_LAST {
            if flags != ITEM_LAST | TWO_BYTE_SIZE || xip.get(pos + 3) != Some(&0) {
                return None;
            }
            let total = read_u16(xip, pos + 1)? as usize;
            if total != item_words || total + 4 > max_words {
                return None;
            }
            let link = read_u32(xip, pos + 4)? as i32;
            if read_u32(xip, pos + 8)? != BLOCK_MARKER_END {
                return None;
            }
            return Some((items, link));
        }
        let two_byte_size = flags & TWO_BYTE_SIZE != 0;
        let words = if two_byte_size {
            read_u16(xip, pos + 1)? as usize
        } else {
            usize::from(*xip.get(pos + 1)?)
        };
        if words == 0 || item_words.saturating_add(words) > max_words {
            return None;
        }
        let end = pos.checked_add(words.checked_mul(4)?)?;
        if end > xip.len() {
            return None;
        }
        items.push(Item {
            kind: flags & !TWO_BYTE_SIZE,
            two_byte_size,
            start: pos,
            words,
        });
        item_words += words;
        pos = end;
    }
    None
}

fn item_u16(xip: &[u8], item: Item) -> Option<u16> {
    let payload = item.start + if item.two_byte_size { 4 } else { 2 };
    read_u16(xip, payload)
}

fn item_u32(xip: &[u8], item: Item) -> Option<u32> {
    // All word-payload items use a 4-byte header, regardless of size_flag.
    read_u32(xip, item.start + 4)
}

fn rp2350_exe(xip: &[u8], item: Item, cpu: u16) -> bool {
    let Some(flags) = item_u16(xip, item) else {
        return false;
    };
    flags & IMAGE_TYPE_MASK == IMAGE_TYPE_EXE
        && (flags & EXE_CPU_MASK) >> EXE_CPU_SHIFT == cpu
        && (flags & EXE_CHIP_MASK) >> EXE_CHIP_SHIFT == EXE_CHIP_RP2350
}

// Direct boot must not fall back to the ELF entry after a ROM failure.
fn loop_defect(
    xip: &[u8],
    first: usize,
    cpu: u16,
    set: crate::errata::ErrataSet,
) -> Option<&'static str> {
    use crate::errata::{RP2350_E13, RP2350_E22};
    let mut cursor = first;
    let mut seen = Vec::new();
    let mut invalid = false;
    let mut failed = false;
    for _ in 0..=MAX_ITEMS {
        if seen.contains(&cursor) {
            if cursor != first {
                return set
                    .has(RP2350_E22)
                    .then_some("RP2350-E22: boot ROM hangs in a lollipop block loop");
            }
            return (failed && set.has(RP2350_E13))
                .then_some("RP2350-E13: RP2040 IMAGE_DEF precedes a valid RP2350 image");
        }
        if cursor & 3 != 0 || cursor >= xip.len() {
            return None;
        }
        seen.push(cursor);
        let (items, link) = parse_block(xip, cursor)?;
        for item in items.into_iter().filter(|i| i.kind == ITEM_IMAGE_TYPE) {
            let flags = item_u16(xip, item)?;
            if flags & IMAGE_TYPE_MASK == IMAGE_TYPE_EXE && flags & EXE_CHIP_MASK == 0 {
                invalid = true;
            }
            if invalid && rp2350_exe(xip, item, cpu) {
                failed = true;
            }
        }
        cursor = cursor.checked_add_signed(link as isize)?;
    }
    None
}

pub(crate) fn check_direct_boot(
    elf: &[u8],
    size: usize,
    riscv: bool,
    set: crate::errata::ErrataSet,
) -> Result<(), mimop_rp_common::elf::ElfError> {
    if (set.has(crate::errata::RP2350_E13) || set.has(crate::errata::RP2350_E22))
        && let Some(bytes) = image_bytes(elf, XIP_BASE, size)
        && let Some(reason) = direct_boot_defect(&bytes, riscv, set)
    {
        return Err(mimop_rp_common::elf::ElfError::ParseError(reason.into()));
    }
    Ok(())
}

/// A defect of the boot ROM that this flash image triggers.
pub(crate) fn direct_boot_defect(
    bytes: &[u8],
    riscv: bool,
    set: crate::errata::ErrataSet,
) -> Option<&'static str> {
    if !set.has(crate::errata::RP2350_E13) && !set.has(crate::errata::RP2350_E22) {
        return None;
    }
    let first = (0..bytes.len().min(SEARCH_WINDOW))
        .step_by(4)
        .find(|&off| {
            read_u32(bytes, off) == Some(BLOCK_MARKER_START) && parse_block(bytes, off).is_some()
        })?;
    loop_defect(bytes, first, u16::from(riscv), set)
}

pub(crate) fn has_partition_table(flash: &[u8]) -> bool {
    let block = |off| parse_block_of(MAX_PARTITION_TABLE_WORDS, flash, off);
    let window = flash.len().min(SEARCH_WINDOW);
    let first = (0..window).step_by(4).find(|&off| block(off).is_some());
    let mut cursor = first;
    for _ in 0..MAX_ITEMS {
        let Some((at, (items, link))) = cursor.and_then(|at| Some((at, block(at)?))) else {
            return false;
        };
        if items.iter().any(|i| i.kind == ITEM_PARTITION_TABLE) {
            return true;
        }
        cursor = at
            .checked_add_signed(link as isize)
            .filter(|&next| Some(next) != first);
    }
    false
}

/// Walk a closed block loop starting at `first`, returning the last
/// bootable IMAGE_DEF's boot state. A loop that does not return to `first`
/// is discarded in full (datasheet §5.1.5.2).
fn image_from_loop(xip: &[u8], first: usize, cpu: u16) -> Option<ImageDefBoot> {
    let mut cursor = first;
    let mut seen = Vec::new();
    let mut image: Option<ImageDefBoot> = None;
    let mut closed = false;
    for _ in 0..MAX_ITEMS {
        if cursor == first && !seen.is_empty() {
            closed = true;
            break;
        }
        if seen.contains(&cursor)
            || cursor & 3 != 0
            || cursor.checked_add(12).is_none_or(|end| end > xip.len())
        {
            return None;
        }
        seen.push(cursor);
        let (items, link) = parse_block(xip, cursor)?;
        if items
            .iter()
            .any(|item| item.kind == ITEM_IMAGE_TYPE && rp2350_exe(xip, *item, cpu))
        {
            let vector = items
                .iter()
                .find(|item| item.kind == ITEM_VECTOR_TABLE && item.words >= 2)
                .and_then(|item| item_u32(xip, *item));
            let entry = items
                .iter()
                .find(|item| item.kind == ITEM_ENTRY_POINT && item.words >= 3)
                .and_then(|item| {
                    Some(EntryPoint {
                        pc: read_u32(xip, item.start + 4)?,
                        sp: read_u32(xip, item.start + 8)?,
                        msplim: (item.words >= 4)
                            .then(|| read_u32(xip, item.start + 12))
                            .flatten(),
                    })
                });
            image = Some(ImageDefBoot { vector, entry });
        }
        // A link that leaves the image (including below its start) is a
        // broken loop, not an address to wrap around to.
        cursor = usize::try_from(i64::try_from(cursor).ok()? + i64::from(link)).ok()?;
    }
    // The last permitted block's link may be the one that closes the loop.
    if !closed && cursor != first {
        return None;
    }
    image
}

fn boot_target_from_loop(xip: &[u8], first: usize, base: u32) -> Option<BootTarget> {
    let image = image_from_loop(xip, first, EXE_CPU_ARM)?;
    let vtor = image.vector.unwrap_or(base);
    if let Some(entry) = image.entry {
        return Some(BootTarget {
            pc: entry.pc & !1,
            sp: entry.sp,
            msplim: entry.msplim,
            vtor,
            arch: Arch::Arm,
        });
    }
    let off = at(vtor, base)?;
    Some(BootTarget {
        pc: read_u32(xip, off + 4)? & !1,
        sp: read_u32(xip, off)?,
        msplim: None,
        vtor,
        arch: Arch::Arm,
    })
}

/// Find a bootable `IMAGE_DEF` in the first 4 KiB of the XIP image.
///
/// Only the loop's first block must start inside the window; the loop
/// itself links on through the whole image (pico-sdk places its end block
/// after `.text`, well past 4 KiB).
pub fn boot_target(xip: &[u8]) -> Option<BootTarget> {
    arm_target(xip, XIP_BASE, SEARCH_WINDOW)
}

fn arm_target(image: &[u8], base: u32, window: usize) -> Option<BootTarget> {
    for off in (0..image.len().min(window)).step_by(4) {
        if read_u32(image, off) == Some(BLOCK_MARKER_START)
            && let Some(target) = boot_target_from_loop(image, off, base)
        {
            return Some(target);
        }
    }
    None
}

fn riscv_target(image: &[u8], base: u32, window: usize) -> Option<BootTarget> {
    let found = (0..image.len().min(window))
        .step_by(4)
        .find_map(|off| image_from_loop(image, off, EXE_CPU_RISCV))?;
    // §5.9.5: without an ENTRY_POINT the image starts at its lowest address.
    let (pc, sp) = found.entry.map_or((base, 0), |e| (e.pc, e.sp));
    Some(BootTarget {
        pc,
        sp,
        msplim: None,
        vtor: 0,
        arch: Arch::RiscV,
    })
}

/// What the boot ROM starts from flash at `XIP_BASE`, or from the whole of a RAM window elsewhere
/// (§5.1.5.2). It prefers an image for the architecture that it runs on.
pub(crate) fn bootable(image: &[u8], base: u32, riscv: bool) -> Option<BootTarget> {
    let window = if base == XIP_BASE {
        SEARCH_WINDOW
    } else {
        image.len()
    };
    let arm = || arm_target(image, base, window);
    let hazard3 = || riscv_target(image, base, window);
    if riscv {
        hazard3().or_else(arm)
    } else {
        arm().or_else(hazard3)
    }
}

/// Boot target of the flash bytes this ELF supplies, ignoring whatever an
/// earlier load left in XIP: the shared loader does not clear flash, and a
/// stale IMAGE_DEF must not hijack a later RAM-only or shorter image.
pub fn boot_target_in_elf(elf_data: &[u8], xip_size: usize) -> Option<BootTarget> {
    boot_target(&image_bytes(elf_data, XIP_BASE, xip_size)?)
}

pub(crate) fn riscv_entry(elf_data: &[u8], base: u32, size: usize) -> Option<(u32, u32)> {
    let bytes = image_bytes(elf_data, base, size)?;
    let image = (0..bytes.len().min(SEARCH_WINDOW))
        .step_by(4)
        .find_map(|off| image_from_loop(&bytes, off, EXE_CPU_RISCV))?;
    image.entry.map(|e| (e.pc, e.sp))
}

fn image_bytes(elf_data: &[u8], base: u32, xip_size: usize) -> Option<Vec<u8>> {
    let elf = ElfFile32::<LittleEndian>::parse(elf_data).ok()?;
    let segments = elf
        .elf_header()
        .program_headers(LittleEndian, elf_data)
        .ok()?;
    let mut xip_segments = Vec::new();
    let mut max_end = 0;

    for phdr in segments {
        if phdr.p_type.get(LittleEndian) != object::elf::PT_LOAD {
            continue;
        }
        let filesz = phdr.p_filesz.get(LittleEndian) as usize;
        let paddr = phdr.p_paddr.get(LittleEndian);
        let Some(start) = paddr.checked_sub(base).map(|offset| offset as usize) else {
            continue;
        };
        let Some(end) = start.checked_add(filesz) else {
            continue;
        };
        if filesz == 0 || end > xip_size {
            continue;
        }
        let offset = phdr.p_offset.get(LittleEndian) as usize;
        let data = elf_data.get(offset..offset.checked_add(filesz)?)?;
        xip_segments.push((start, data));
        max_end = max_end.max(end);
    }

    let mut xip = vec![0; max_end];
    for (start, data) in xip_segments {
        xip[start..start + data.len()].copy_from_slice(data);
    }
    Some(xip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        vec![0; SEARCH_WINDOW]
    }

    fn put32(img: &mut [u8], off: usize, val: u32) {
        img[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn block(img: &mut [u8], off: usize, items: &[&[u8]], link: i32) {
        put32(img, off, BLOCK_MARKER_START);
        let mut pos = off + 4;
        let mut words = 0u16;
        for item in items {
            img[pos..pos + item.len()].copy_from_slice(item);
            pos += item.len();
            words += (item.len() / 4) as u16;
        }
        img[pos] = 0xFF;
        img[pos + 1..pos + 3].copy_from_slice(&words.to_le_bytes());
        pos += 4;
        put32(img, pos, link as u32);
        pos += 4;
        put32(img, pos, BLOCK_MARKER_END);
    }

    fn image_type(flags: u16) -> [u8; 4] {
        [0x42, 1, flags as u8, (flags >> 8) as u8]
    }

    const ARM_RP2350_EXE: u16 = 0x1001;
    const RISCV_RP2350_EXE: u16 = 0x1101;
    const ARM_RP2040_EXE: u16 = 0x0001;

    fn vector_table(addr: u32) -> [u8; 8] {
        let mut item = [0, 2, 0, 0, 0, 0, 0, 0];
        item[0] = 0x03;
        item[4..].copy_from_slice(&addr.to_le_bytes());
        item
    }

    fn entry_point(pc: u32, sp: u32, limit: Option<u32>) -> Vec<u8> {
        let words = if limit.is_some() { 4 } else { 3 };
        let mut item = vec![0x44, words, 0, 0];
        item.extend_from_slice(&pc.to_le_bytes());
        item.extend_from_slice(&sp.to_le_bytes());
        if let Some(limit) = limit {
            item.extend_from_slice(&limit.to_le_bytes());
        }
        item
    }

    fn minimal_vectors(img: &mut [u8], off: usize, sp: u32, reset: u32) {
        put32(img, off, sp);
        put32(img, off + 4, reset);
    }

    // RP2350 D.2.2 and D.2.9. A2 fails before a usable image or hangs in the loop.
    #[test]
    fn a2_block_loop_defects() {
        use crate::errata::*;
        for (revision, action, affected) in [
            ("A2", None, true),
            ("A3", None, false),
            ("A2", Some(Override::ForceOff), false),
            ("A4", Some(Override::ForceOn), true),
        ] {
            let mut config = ErrataConfig::new(REGISTRY.variant(revision, "QFN60").unwrap());
            if let Some(a) = action {
                for id in ["RP2350-E13", "RP2350-E22"] {
                    config = config.with_override(id, a);
                }
            }
            let set = REGISTRY.resolve(&config).unwrap();
            let mut img = image();
            block(&mut img, 0x40, &[&image_type(ARM_RP2040_EXE)], 0x40);
            block(&mut img, 0x80, &[&image_type(ARM_RP2350_EXE)], -0x40);
            assert_eq!(
                loop_defect(&img, 0x40, EXE_CPU_ARM, set).is_some(),
                affected
            );
            block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0x40);
            assert!(loop_defect(&img, 0x40, EXE_CPU_ARM, set).is_none());
            block(&mut img, 0x80, &[&image_type(ARM_RP2350_EXE)], 0);
            assert_eq!(
                loop_defect(&img, 0x40, EXE_CPU_ARM, set).is_some(),
                affected
            );
        }
    }

    #[test]
    fn minimal_image_def_boots_from_the_image_start() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0);
        assert_eq!(
            boot_target(&img),
            Some(BootTarget {
                pc: 0x1000_015A,
                sp: 0x2008_2000,
                msplim: None,
                vtor: XIP_BASE,
                arch: Arch::Arm,
            })
        );
    }

    #[test]
    fn vector_table_item_relocates_the_vector_table() {
        let mut img = image();
        let vtor = XIP_BASE + 0x800;
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        minimal_vectors(&mut img, 0x800, 0x2008_4000, 0x1000_0911);
        block(
            &mut img,
            0x40,
            &[&image_type(ARM_RP2350_EXE), &vector_table(vtor)],
            0,
        );
        assert_eq!(
            boot_target(&img),
            Some(BootTarget {
                pc: 0x1000_0910,
                sp: 0x2008_4000,
                msplim: None,
                vtor,
                arch: Arch::Arm,
            })
        );
    }

    #[test]
    fn entry_point_overrides_vectors_but_vtor_still_comes_from_vector_table() {
        let mut img = image();
        let vtor = XIP_BASE + 0x800;
        minimal_vectors(&mut img, 0x800, 0x2008_4000, 0x1000_0911);
        let entry = entry_point(0x1000_0A01, 0x2008_3000, Some(0x2008_1000));
        block(
            &mut img,
            0x40,
            &[&image_type(ARM_RP2350_EXE), &vector_table(vtor), &entry],
            0,
        );
        assert_eq!(
            boot_target(&img),
            Some(BootTarget {
                pc: 0x1000_0A00,
                sp: 0x2008_3000,
                msplim: Some(0x2008_1000),
                vtor,
                arch: Arch::Arm,
            })
        );
    }

    #[test]
    fn entry_point_without_sp_limit_has_no_msplim() {
        let mut img = image();
        let entry = entry_point(0x1000_0A01, 0x2008_3000, None);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE), &entry], 0);
        let target = boot_target(&img).expect("boot target");
        assert_eq!(target.msplim, None);
        assert_eq!(target.pc, 0x1000_0A00);
        assert_eq!(target.vtor, XIP_BASE);
    }

    #[test]
    fn closed_multi_block_loop_is_followed() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        // The first block is not an image definition; the linked one is.
        block(&mut img, 0x40, &[&[0xFE, 1, 0, 0]], 0x100);
        block(&mut img, 0x140, &[&image_type(ARM_RP2350_EXE)], -(0x100));
        assert_eq!(boot_target(&img).map(|t| t.pc), Some(0x1000_015A));
    }

    #[test]
    fn loop_may_link_past_the_search_window() {
        // pico-sdk's end block follows `.text`, beyond the first 4 KiB.
        let mut img = vec![0; 2 * SEARCH_WINDOW];
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        let end = 0x16F0;
        block(&mut img, 0x138, &[&image_type(ARM_RP2350_EXE)], end - 0x138);
        block(&mut img, end as usize, &[&[0xFE, 1, 0, 0]], 0x138 - end);
        assert_eq!(boot_target(&img).map(|t| t.pc), Some(0x1000_015A));
    }

    #[test]
    fn link_before_the_image_start_is_rejected_without_panicking() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], -0x44);
        assert_eq!(boot_target(&img), None);
    }

    #[test]
    fn chain_that_never_returns_to_the_first_block_is_rejected() {
        // Each block links forward to the next, never back: the walk runs
        // out of its block budget without closing the loop.
        let mut img = vec![0; 2 * SEARCH_WINDOW + 0x100 * MAX_ITEMS];
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0x40);
        for i in 1..=MAX_ITEMS {
            block(&mut img, 0x40 + 0x40 * i, &[&[0xFE, 1, 0, 0]], 0x40);
        }
        assert_eq!(boot_target(&img), None);
    }

    #[test]
    fn loop_closing_on_the_last_permitted_block_is_accepted() {
        let mut img = vec![0; 2 * SEARCH_WINDOW + 0x40 * MAX_ITEMS];
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0x40);
        for i in 1..MAX_ITEMS {
            let link = if i + 1 == MAX_ITEMS {
                -(0x40 * i as i32)
            } else {
                0x40
            };
            block(&mut img, 0x40 + 0x40 * i, &[&[0xFE, 1, 0, 0]], link);
        }
        assert_eq!(boot_target(&img).map(|t| t.pc), Some(0x1000_015A));
    }

    #[test]
    fn broken_loop_is_rejected() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        // The IMAGE_DEF links to a self-contained block loop that does not
        // return to it, so the whole chain must be ignored.
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0x100);
        block(&mut img, 0x140, &[&[0xFE, 1, 0, 0]], 0);
        assert_eq!(boot_target(&img), None);
    }

    #[test]
    fn bad_end_marker_is_rejected() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        block(&mut img, 0x40, &[&image_type(ARM_RP2350_EXE)], 0);
        put32(&mut img, 0x40 + 16, 0xDEAD_BEEF);
        assert_eq!(boot_target(&img), None);
    }

    #[test]
    fn non_arm_or_non_rp2350_image_type_is_rejected() {
        for flags in [RISCV_RP2350_EXE, ARM_RP2040_EXE, 0x0] {
            let mut img = image();
            minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
            block(&mut img, 0x40, &[&image_type(flags)], 0);
            assert_eq!(boot_target(&img), None, "flags {flags:#06x}");
        }
    }

    #[test]
    fn unaligned_marker_is_not_a_block() {
        let mut img = image();
        minimal_vectors(&mut img, 0, 0x2008_2000, 0x1000_015B);
        img[0x45..0x49].copy_from_slice(&BLOCK_MARKER_START.to_le_bytes());
        assert_eq!(boot_target(&img), None);
    }
}
