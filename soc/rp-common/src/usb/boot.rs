//! Host side of the USB boot loader in the mask ROM (RP2040 §2.8.5, RP2350 §5.5).
use mimop::usb::{Status, Transfer, UsbHost};

/// A sector behind the file system tables of the drive. The ROM finds UF2 blocks by their
/// contents, wherever the host writes them.
const FIRST_SECTOR: u32 = 1000;
const ENUMERATION_MS: u32 = 5_000;
/// Covers the erase of a flash block.
const SECTOR_MS: u32 = 5_000;

/// Whether the host sees a device with a drive. The caller knows whether the ROM runs.
pub fn drive_ready(chip: &impl UsbHost) -> bool {
    const INTERFACE: u8 = 4;
    const MASS_STORAGE: u8 = 8;
    matches!(chip.status(), Status::Ready | Status::NoCdc)
        && chip.configurations().iter().any(|configuration| {
            let mut rest = &configuration[..];
            while let [length, kind, ..] = *rest
                && length >= 2
                && let Some((descriptor, next)) = rest.split_at_checked(length.into())
            {
                if kind == INTERFACE && descriptor.get(5) == Some(&MASS_STORAGE) {
                    return true;
                }
                rest = next;
            }
            false
        })
}

/// Copies a UF2 file to the drive. `run_ms` lets the chip run for a millisecond.
pub fn copy_uf2<S: UsbHost>(
    chip: &mut S,
    uf2: &[u8],
    mut run_ms: impl FnMut(&mut S) -> Result<(), String>,
) -> Result<(), String> {
    if !super::uf2::is_uf2(uf2) || !uf2.len().is_multiple_of(512) {
        return Err("the USB drive of the boot ROM takes UF2 files".into());
    }
    chip.set_cable(true);
    let mut left = ENUMERATION_MS;
    while !matches!(chip.status(), Status::Ready | Status::NoCdc) {
        left = left
            .checked_sub(1)
            .ok_or("the boot ROM did not appear as a USB drive")?;
        run_ms(chip)?;
    }
    for (n, block) in uf2.chunks(512).enumerate() {
        chip.submit(Transfer::Sector {
            input: 0x81,
            output: 2,
            lba: FIRST_SECTOR + n as u32,
            write: Some(block.to_vec()),
        })?;
        let mut left = SECTOR_MS;
        loop {
            if let Some(result) = chip.result() {
                result.map_err(|e| format!("the USB drive refused UF2 block {n}: {e:?}"))?;
                break;
            }
            left = left
                .checked_sub(1)
                .ok_or_else(|| format!("the USB drive did not take UF2 block {n}"))?;
            run_ms(chip)?;
        }
    }
    Ok(())
}
