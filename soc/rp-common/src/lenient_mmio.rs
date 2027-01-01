//! RP atomic-alias and sub-word lane handling for lenient MMIO storage.

use mimop::lenient_mmio::{
    LenientMmio, LenientMmioState, LenientPolicy, MmioAccessDirection, MmioWriteKind,
};
use mimop::state::StateError;

/// A decoded peripheral slave shared by RP2040 and RP2350.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeripheralSlave {
    pub name: &'static str,
    pub base: u32,
    pub size: u32,
    pub aliases: bool,
}

impl PeripheralSlave {
    fn register(self, address: u32) -> u32 {
        if self.aliases {
            self.base + ((address - self.base) & 0x3fff)
        } else {
            address
        }
    }
}

/// Lenient policy using the selected SoC's slave address map.
pub struct RpPolicy {
    pub lookup: fn(u32) -> Option<PeripheralSlave>,
    pub exclusive_write_success: bool,
}

impl LenientPolicy for RpPolicy {
    fn exclusive_write_success(&self) -> bool {
        self.exclusive_write_success
    }
    fn claims(&self, address: u32) -> bool {
        (self.lookup)(address).is_some()
    }
    fn read(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
    ) -> Option<u32> {
        let slave = (self.lookup)(address)?;
        let word = word_address(slave.register(address), slave.aliases);
        store.record_access(
            slave.name,
            slave.base,
            word,
            address,
            MmioAccessDirection::Read,
            width,
            tick,
            pc,
        );
        read(store, slave.register(address), width, slave.aliases)
    }
    fn write(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        value: u32,
        tick: u64,
        pc: u32,
    ) -> bool {
        let Some(slave) = (self.lookup)(address) else {
            return false;
        };
        let word = word_address(slave.register(address), slave.aliases);
        store.record_access(
            slave.name,
            slave.base,
            word,
            address,
            MmioAccessDirection::Write,
            width,
            tick,
            pc,
        );
        write(
            store,
            slave.register(address),
            width,
            value,
            slave.aliases,
            address - slave.base,
        )
    }
}

/// Restore saved registers against the selected SoC's slave map.
pub fn from_state(
    state: LenientMmioState,
    reset_values: &'static [(u32, u32)],
    lookup: fn(u32) -> Option<PeripheralSlave>,
) -> Result<LenientMmio, StateError> {
    LenientMmio::from_state(state, reset_values, |address| {
        lookup(address).map(|slave| {
            (
                slave.name,
                slave.base,
                word_address(slave.register(address), slave.aliases),
            )
        })
    })
}

/// Read the addressed lanes, decoding aliases only for register windows that have them.
pub fn read(store: &LenientMmio, address: u32, width: u8, aliases: bool) -> Option<u32> {
    let word = store.read(word_address(address, aliases));
    let shift = match width {
        1 => (address & 3) * 8,
        2 => ((address >> 1) & 1) * 16,
        _ => 0,
    };
    let mask = match width {
        1 => 0xff,
        2 => 0xffff,
        4 => u32::MAX,
        _ => return None,
    };
    Some((word >> shift) & mask)
}

fn write(
    store: &mut LenientMmio,
    address: u32,
    width: u8,
    value: u32,
    aliases: bool,
    offset: u32,
) -> bool {
    if !matches!(width, 1 | 2 | 4) {
        return false;
    }
    let data = crate::write_kind::io_data(offset, value, width.into());
    let kind = if aliases {
        match (address >> 12) & 3 {
            1 => MmioWriteKind::Xor,
            2 => MmioWriteKind::Set,
            3 => MmioWriteKind::Clr,
            _ => MmioWriteKind::Normal,
        }
    } else {
        MmioWriteKind::Normal
    };
    store.write(word_address(address, aliases), data, u32::MAX, kind);
    true
}

/// Return the word that backs an access, including RP atomic-alias selection.
pub fn word_address(address: u32, aliases: bool) -> u32 {
    if aliases {
        address & !0x3003
    } else {
        address & !3
    }
}

/// Resolve a DMA decode miss without turning an absent bus target into storage.
/// DMA has no instruction PC, so its diagnostic PC is zero.
pub fn dma_miss(
    lookup: fn(u32) -> Option<PeripheralSlave>,
    store: Option<&mut LenientMmio>,
    address: u32,
    width: u32,
    write: Option<u32>,
    tick: u64,
) -> Result<u32, Option<String>> {
    let slave = lookup(address).ok_or(None)?;
    let Some(store) = store else {
        return Err(Some(format!(
            "unsupported DMA {} of {} at {address:#010x}",
            if write.is_some() { "write" } else { "read" },
            slave.name
        )));
    };
    let policy = RpPolicy {
        lookup,
        exclusive_write_success: false,
    };
    if let Some(value) = write {
        policy
            .write(store, address, width as u8, value, tick, 0)
            .then_some(0)
            .ok_or(None)
    } else {
        policy
            .read(store, address, width as u8, tick, 0)
            .ok_or(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x4013_0000;

    #[test]
    fn aliased_writes_apply_replicated_data() {
        let mut store = LenientMmio::default();
        assert!(write(&mut store, BASE, 4, 0x1122_3344, true, 0));
        assert!(write(&mut store, BASE + 0x2002, 1, 0xf0, true, 0));

        assert_eq!(read(&store, BASE, 4, true), Some(0xf1f2_f3f4));
        assert_eq!(read(&store, BASE + 0x2000, 4, true), Some(0xf1f2_f3f4));
    }

    #[test]
    fn non_aliased_writes_keep_alias_shaped_offsets_distinct() {
        let mut store = LenientMmio::default();
        assert!(write(&mut store, BASE, 4, 0x1122_3344, false, 0));
        assert!(write(&mut store, BASE + 0x2001, 1, 0xa5, false, 0));

        assert_eq!(read(&store, BASE, 4, false), Some(0x1122_3344));
        assert_eq!(read(&store, BASE + 0x2000, 4, false), Some(0xa5a5_a5a5));
        assert_eq!(read(&store, BASE + 0x2001, 1, false), Some(0xa5));
    }

    #[test]
    fn invalid_widths_do_not_access_storage() {
        let mut store = LenientMmio::default();
        assert_eq!(read(&store, BASE, 3, true), None);
        assert!(!write(&mut store, BASE, 3, 0xffff_ffff, true, 0));
        assert_eq!(read(&store, BASE, 4, true), Some(0));
    }
}
