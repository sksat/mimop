//! Validated RP2040 mask ROM image metadata.

use sha2::{Digest, Sha256};

/// RP2040 mask ROM image length in bytes.
pub const ROM_SIZE: usize = 16 * 1024;

/// Verified hashes belong here; unknown valid images remain usable.
pub const KNOWN_RP2040_ROMS: &[(&str, &str)] = &[];

#[derive(Clone, Debug, PartialEq, Eq)]
/// Reasons an image cannot serve as the RP2040 reset ROM.
pub enum BootRomError {
    /// Supplied image length differs from the mask ROM length.
    WrongSize(usize),
    /// Reset vectors or ROM signature are implausible.
    InvalidHeader,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Validated ROM bytes with a stable content identity.
pub struct BootRom {
    bytes: Box<[u8]>,
    sha256_hex: String,
}

impl BootRom {
    /// Validate reset vectors and signature, then hash the image.
    pub fn new(bytes: impl AsRef<[u8]>) -> Result<Self, BootRomError> {
        let bytes = bytes.as_ref();
        if bytes.len() != ROM_SIZE {
            return Err(BootRomError::WrongSize(bytes.len()));
        }
        let sp = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let reset = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if !(0x2000_0000..=0x2004_2000).contains(&sp)
            || sp & 3 != 0
            || reset & 1 == 0
            || reset & !1 >= ROM_SIZE as u32
            || &bytes[0x10..0x12] != b"Mu"
            || bytes[0x12] == 0
        {
            return Err(BootRomError::InvalidHeader);
        }
        let digest = Sha256::digest(bytes);
        let sha256_hex = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(Self {
            bytes: bytes.into(),
            sha256_hex,
        })
    }

    /// Validated bytes mapped at address zero.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// Lowercase SHA-256 identity for snapshots and diagnostics.
    pub fn sha256_hex(&self) -> &str {
        &self.sha256_hex
    }
    /// Known image name, when its hash is catalogued.
    pub fn identify(&self) -> Option<&'static str> {
        KNOWN_RP2040_ROMS
            .iter()
            .find_map(|&(name, hash)| (hash == self.sha256_hex).then_some(name))
    }
    /// Initial main stack pointer from the vector table.
    pub fn initial_sp(&self) -> u32 {
        u32::from_le_bytes(self.bytes[0..4].try_into().unwrap())
    }
    /// Aligned reset instruction address from the vector table.
    pub fn reset_pc(&self) -> u32 {
        u32::from_le_bytes(self.bytes[4..8].try_into().unwrap()) & !1
    }
}

/// Core 0 uses the supplied mask ROM in RomFlash. Core 1 still uses the
/// existing HLE wait loop, whose reply timing differs from the mask ROM.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BootMode {
    #[default]
    /// Load an ELF directly and start at its selected vector table.
    DirectElf,
    /// Start at the supplied mask ROM with erased external flash.
    RomFlash(BootRom),
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image() -> Vec<u8> {
        let mut bytes = vec![0; ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x13].copy_from_slice(b"Mu\x01");
        bytes
    }
    #[test]
    fn rejects_wrong_size_and_invalid_header() {
        assert_eq!(BootRom::new([]), Err(BootRomError::WrongSize(0)));
        let mut bytes = image();
        bytes[0x10] = 0;
        assert_eq!(BootRom::new(bytes), Err(BootRomError::InvalidHeader));
        let mut bytes = image();
        bytes[4] = 0;
        assert_eq!(BootRom::new(bytes), Err(BootRomError::InvalidHeader));
    }
    #[test]
    fn accepts_plausible_unknown_rom_and_hashes_it() {
        let rom = BootRom::new(image()).unwrap();
        assert_eq!(rom.initial_sp(), 0x2004_2000);
        assert_eq!(rom.reset_pc(), 0x100);
        assert_eq!(rom.sha256_hex().len(), 64);
        assert_eq!(rom.identify(), None);
    }
    #[test]
    fn rom_flash_starts_and_debug_resets_at_rom_vector() {
        use essiun_core::debug::DebugTarget;
        let mut sys = crate::system::Rp2040System::new();
        sys.set_boot_mode(BootMode::RomFlash(BootRom::new(image()).unwrap()))
            .unwrap();
        assert_eq!(sys.core0.cpu.pc, 0x100);
        assert_eq!(sys.core0.cpu.sp_main, 0x2004_2000);
        assert_eq!(sys.core0.scs.read(0xe000_ed08, 0), Some(0));
        assert_eq!(sys.bus.rom().read8(0x10), Some(b'M'));
        sys.core0.cpu.pc = 0x1234;
        DebugTarget::reset(&mut sys);
        assert_eq!(sys.core0.cpu.pc, 0x100);
    }
}
