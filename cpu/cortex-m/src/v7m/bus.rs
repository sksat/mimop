//! Bus capabilities required by Mainline execution and polling.
use crate::v7m::V7mChip;
use mimop::{
    bus::{AccessWidth, BusAccessor},
    time::Tick,
};

/// Side-effect-free observations for speculative execution of one polling lap.
pub trait PollBus {
    /// Determines the CPU profile and matching system registers.
    type Chip: V7mChip;

    /// Read up to four little-endian bytes of ordinary memory only. Reject
    /// MMIO and unmapped spans so a probe cannot bypass the deadline check.
    fn peek(&self, address: u32, width: usize) -> Option<u32>;

    /// Repeated word write with no observable effect between identical laps.
    fn repeatable_write(&self, _address: u32, _value: u32) -> bool {
        false
    }

    /// Cheap address/width hint only. Do not read the register or compute
    /// deadlines on the CPU path. The proof may still reject the read.
    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool;

    /// Predict the CPU-visible lane without mutating the bus. Every real
    /// read from `now` up to the exclusive deadline must yield that value,
    /// and repeated reads must leave the same observable state as one read
    /// (a latched USART SR read qualifies, a consuming DR read does not).
    /// Reject uncertain deadlines, including overflow. Include changes such
    /// as timer flags that can occur without a scheduled interrupt.
    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)>;

    /// Earliest bus event that could interrupt a lap or change memory
    /// (including DMA), or None if none is scheduled. Do not service it.
    fn next_event(&self) -> Option<Tick>;
}

/// Raw memory and peripheral transfers below PPB and bit-band translation.
pub trait V7mBus: BusAccessor<()> + PollBus {
    fn exact_cache(&self) -> bool {
        false
    }
    fn cache_access(
        &mut self,
        _scs: &super::scs::Scs<Self::Chip>,
        _a: u32,
        _width: AccessWidth,
        _store: Option<u32>,
        _instruction: bool,
    ) -> Option<u32> {
        None
    }
    fn cache_maintenance(&mut self, _op: u32, _value: u32) {}
    fn trace_access(
        &mut self,
        _a: u32,
        _width: AccessWidth,
        _w: Option<u32>,
        _enabled: bool,
    ) -> Option<u32> {
        None
    }
    fn trace_data(&mut self, _header: u8, _width: AccessWidth, _value: u32) {}
    /// A controller may need the checked CPU path independently of MPU state.
    const TIMED_FLASH: bool = false;
    /// Data driven by a slave despite a precise read error.
    fn ignored_load(&self, _address: u32, _width: AccessWidth) -> u32 {
        0
    }
    fn flash_attention(&self) -> bool {
        false
    }
    /// Exclude controller-only poll addresses from unchecked batches.
    #[inline(always)]
    fn poll_hint<const FLASH: bool>(&self, address: u32, width: AccessWidth) -> bool {
        self.is_poll_register(address, width)
    }
    #[inline(always)]
    fn cpu_load<const FLASH: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, mimop::bus::BusError> {
        match width {
            AccessWidth::Byte => self.read8(&(), address).map(u32::from),
            AccessWidth::HalfWord => self.read16(&(), address).map(u32::from),
            AccessWidth::Word => self.read32(&(), address),
        }
    }
    #[inline(always)]
    fn cpu_store(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), mimop::bus::BusError> {
        match width {
            AccessWidth::Byte => self.write8(&(), address, value as u8),
            AccessWidth::HalfWord => self.write16(&(), address, value as u16),
            AccessWidth::Word => self.write32(&(), address, value),
        }
    }
    #[inline(always)]
    fn cpu_fetch<const FLASH: bool>(&self, a: u32) -> Option<u16> {
        self.fetch16_fast(&(), a)
    }
    /// Primary flash base.
    const FLASH_BASE: u32;
    /// Size of each flash window in bytes.
    const FLASH_SIZE: u32;
    /// Primary SRAM base.
    const SRAM_BASE: u32;
    /// Primary SRAM size in bytes.
    const SRAM_SIZE: u32;
    /// Translate a complete SRAM span, including any chip-specific alias.
    fn sram_offset(address: u32, bytes: u32) -> Option<usize> {
        let offset = address.checked_sub(Self::SRAM_BASE)?;
        (offset < Self::SRAM_SIZE && bytes <= Self::SRAM_SIZE - offset).then_some(offset as usize)
    }
    /// Bank addressed by `sram_offset`.
    const PRIMARY_SRAM_BANK: usize = 0;
    /// Only the checked CPU view searches additional banks for a complete span.
    fn sram_span(address: u32, bytes: u32) -> Option<(usize, usize)> {
        Self::sram_offset(address, bytes).map(|offset| (Self::PRIMARY_SRAM_BANK, offset))
    }
    /// Opt in only where every translated span is ordinary memory and aligned
    /// probes, reads and writes have no effects beyond little-endian byte access.
    fn sram_bank_mut(&mut self, _bank: usize) -> Option<&mut [u8]> {
        None
    }
    /// Whether a flash store can change interrupt state.
    const FLASH_STORE_MMIO: bool;

    /// Among ordinary addresses, only stores in this window can affect flash
    /// interrupts. The default covers both flash mappings below SRAM.
    const FLASH_STORE_BASE: u32 = 0;
    const FLASH_STORE_SIZE: u32 = Self::SRAM_BASE;

    /// Translate both ARMv7-M bit-band windows.
    const BIT_BAND: bool = true;
    /// Boot vectors need not be visible at zero.
    const BOOT_VECTOR_BASE: u32 = 0;
    /// Table that serves exceptions while VTOR is zero. A boot block at address
    /// zero can forward them to the application.
    fn zero_vectors(&self) -> u32 {
        0
    }

    /// Size of a second flash window at address zero, if present.
    const BOOT_ALIAS_SIZE: u32 = 0;

    /// Accesses that can skip peripheral time synchronization.
    #[inline]
    fn ordinary_memory(address: u32) -> bool {
        address < Self::BOOT_ALIAS_SIZE
            || (Self::FLASH_BASE..Self::FLASH_BASE + Self::FLASH_SIZE).contains(&address)
            || Self::sram_offset(address, 1).is_some()
            || Self::BIT_BAND
                && (0x2200_0000..0x2200_0000 + Self::SRAM_SIZE * 32).contains(&address)
    }

    /// An unaligned transfer must fit entirely within one Normal memory window.
    #[inline(always)]
    fn normal_memory(address: u32, bytes: u32) -> bool {
        let end = address.saturating_add(bytes);
        end <= Self::BOOT_ALIAS_SIZE
            || (Self::FLASH_BASE..Self::FLASH_BASE + Self::FLASH_SIZE).contains(&address)
                && end <= Self::FLASH_BASE + Self::FLASH_SIZE
            || Self::sram_offset(address, bytes).is_some()
            || Self::BIT_BAND
                && (0x2200_0000..0x2200_0000 + Self::SRAM_SIZE * 32).contains(&address)
                && end <= 0x2200_0000 + Self::SRAM_SIZE * 32
    }

    /// Device-specific peripheral bit-band target, if implemented.
    #[inline(always)]
    fn peripheral_alias(_address: u32) -> Option<(u32, u32)> {
        None
    }

    /// Advance lazy counters to the instruction tick. Inside a batch
    /// `now < batch_end <= next_event`, so no due event may be serviced.
    fn set_now(&mut self, now: Tick);

    /// State needed to detect boundary changes across one non-memory read.
    type ReadMark: Copy;
    /// Sample before synchronizing peripheral time, without side effects.
    fn read_mark(&self) -> Self::ReadMark;
    /// Require a boundary if the read could change interrupt or scheduling
    /// state. The original CPU address may be a bit-band alias. This check
    /// must not repeat the read, even on a failed transfer.
    fn read_needs_boundary(&self, mark: Self::ReadMark, address: u32) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v7m::{
        cpu_bus::CpuBus,
        scs::{CortexM4r0p1Scs, Scs, tests::TestChip},
    };
    use mimop::bus::{BusAccessKind, BusError, CpuAccessMode};

    struct Bus<const BAND: bool> {
        ram: Vec<u8>,
        fast: bool,
        hits: usize,
    }
    impl<const BAND: bool> Bus<BAND> {
        fn new(fast: bool) -> Self {
            Self {
                ram: vec![0; Self::SRAM_SIZE as usize],
                fast,
                hits: 0,
            }
        }
    }
    impl<const BAND: bool> V7mBus for Bus<BAND> {
        const BOOT_ALIAS_SIZE: u32 = Self::FLASH_SIZE;
        const BIT_BAND: bool = BAND;
        fn peripheral_alias(a: u32) -> Option<(u32, u32)> {
            let off = a.wrapping_sub(0x4200_0000);
            (BAND && off < 0x0200_0000).then_some((0x4000_0000 + (off >> 5), (off >> 2) & 7))
        }
        const FLASH_BASE: u32 = 0x0800_0000;
        const FLASH_SIZE: u32 = 64 * 1024;
        const SRAM_BASE: u32 = 0x2000_0000;
        const SRAM_SIZE: u32 = 20 * 1024;
        const FLASH_STORE_MMIO: bool = true;
        fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
            if !self.fast {
                return None;
            }
            self.hits += 1;
            Some(&mut self.ram)
        }
        type ReadMark = ();
        fn set_now(&mut self, _: Tick) {}
        fn read_mark(&self) {}
        fn read_needs_boundary(&self, _: (), _: u32) -> bool {
            false
        }
    }
    impl<const BAND: bool> PollBus for Bus<BAND> {
        type Chip = TestChip<CortexM4r0p1Scs>;
        fn peek(&self, _: u32, _: usize) -> Option<u32> {
            None
        }
        fn is_poll_register(&self, a: u32, _: AccessWidth) -> bool {
            a == 0x4000_0000
        }
        fn poll_value(&self, a: u32, _: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
            Some((a, now))
        }
        fn next_event(&self) -> Option<Tick> {
            None
        }
    }
    impl<const BAND: bool> BusAccessor<()> for Bus<BAND> {
        fn read8(&mut self, _: &(), _: u32) -> Result<u8, BusError> {
            unreachable!()
        }
        fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
            let i = Self::sram_offset(a, 2).unwrap();
            Ok(u16::from_le_bytes(self.ram[i..i + 2].try_into().unwrap()))
        }
        fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
            if let Some(i) = Self::sram_offset(a, 4) {
                return Ok(u32::from_le_bytes(self.ram[i..i + 4].try_into().unwrap()));
            }
            Ok(a)
        }
        fn write8(&mut self, _: &(), _: u32, _: u8) -> Result<(), BusError> {
            unreachable!()
        }
        fn write16(&mut self, _: &(), _: u32, _: u16) -> Result<(), BusError> {
            unreachable!()
        }
        fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
            if let Some(i) = Self::sram_offset(a, 4) {
                self.ram[i..i + 4].copy_from_slice(&v.to_le_bytes());
                return Ok(());
            }
            Err(BusError::Unmapped { address: a })
        }
        fn probe(&self, _: &(), a: u32, _: AccessWidth, _: BusAccessKind) -> Result<(), BusError> {
            if Self::sram_offset(a, 4).is_some() {
                return Ok(());
            }
            Err(BusError::Unmapped { address: a })
        }
    }

    #[test]
    fn sram_words_match_probed_transfers() {
        type B = Bus<true>;
        let end = B::SRAM_BASE + B::SRAM_SIZE;
        let mut bus = B::new(true);
        let mut scs = Scs::new();
        for mode in [
            CpuAccessMode::Current,
            CpuAccessMode::Unprivileged,
            CpuAccessMode::LazyFp {
                privileged: false,
                negative_priority: true,
            },
            CpuAccessMode::LazyFp {
                privileged: true,
                negative_priority: false,
            },
        ] {
            let mut cpu = CpuBus::new(&mut bus, &mut scs, false);
            cpu.set_access_mode(mode);
            cpu.poll_hint_ends_batch = true;
            cpu.poll_paused = true;
            for n in 1..=16 {
                let a = end - 4 * n;
                let words: Vec<_> = (0..n).map(|i| 0x12345678 ^ i).collect();
                cpu.bus.ram.fill(0);
                cpu.probe_words(&(), a, n, BusAccessKind::Write).unwrap();
                for (i, &v) in words.iter().enumerate() {
                    cpu.write32(&(), a + 4 * i as u32, v).unwrap();
                }
                let expected = cpu.bus.ram.clone();
                let mut out = vec![0; n as usize];
                assert!(cpu.read_words_fast(&(), a, &mut out));
                assert_eq!(out, words);
                cpu.bus.ram.fill(0);
                assert!(cpu.write_words_fast(&(), a, &words));
                assert_eq!(cpu.bus.ram, expected);
                cpu.probe_words(&(), a, n, BusAccessKind::Read).unwrap();
                for (i, &v) in words.iter().enumerate() {
                    assert_eq!(cpu.read32(&(), a + 4 * i as u32), Ok(v));
                }
            }
            let before = cpu.bus.ram.clone();
            for a in [
                end - 4,
                0x2200_0000,
                0x4200_0000,
                B::FLASH_BASE,
                0x1000_0000,
                0xe000_ed00,
                0xffff_fffc,
            ] {
                let mut out = [17; 2];
                assert!(!cpu.read_words_fast(&(), a, &mut out));
                assert_eq!(out, [17; 2]);
                assert!(!cpu.write_words_fast(&(), a, &[5, 6]));
                assert_eq!(cpu.bus.ram, before);
            }
            assert!(
                !cpu.touched_mmio && !cpu.needs_boundary && !cpu.touched_scs && cpu.poll_paused
            );
        }
    }

    #[test]
    fn m4f_register_transfers_match_with_and_without_sram_access() {
        use crate::v7m::{CortexM4F, execute::execute_one, state::CpuState};
        type B = Bus<true>;
        let run = |fast| {
            let mut bus = B::new(fast);
            // PUSH r0-r1, POP r2-r3, STM r4!, LDM r5!, VPUSH s0-s3, VPOP s4-s7.
            let code = [
                0xb403u16, 0xbc0c, 0xc40c, 0xcd03, 0xed2d, 0x0a04, 0xecbd, 0x2a04,
            ];
            for (i, hw) in code.iter().enumerate() {
                bus.ram[2 * i..2 * i + 2].copy_from_slice(&hw.to_le_bytes());
            }
            let mut scs = Scs::new();
            scs.write(0xe000_ed88, 0x00f0_0000).unwrap();
            let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
            let mut state = CpuState::<CortexM4F>::default();
            state.set_pc(B::SRAM_BASE);
            state.set_sp_main(B::SRAM_BASE + B::SRAM_SIZE);
            state.set_control_bits(4);
            state.r[..2].copy_from_slice(&[11, 22]);
            state.r[4..6].fill(B::SRAM_BASE + 128);
            state.s[..4].copy_from_slice(&[1, 2, 3, 4]);
            for _ in 0..6 {
                execute_one(&mut state, &mut cpu, &()).unwrap();
            }
            assert_eq!(bus.hits, if fast { 6 } else { 0 });
            (state, bus.ram)
        };
        assert_eq!(run(false), run(true));
    }

    #[test]
    fn default_windows_match_f103() {
        type B = Bus<true>;
        let windows = [
            0..0x10000,
            0x0800_0000..0x0801_0000,
            0x2000_0000..0x2000_5000,
            0x2200_0000..0x220a_0000,
        ];
        for edge in windows.iter().flat_map(|r| [r.start, r.end]).chain([
            0x2400_0000u32,
            0x4200_0000,
            0x4400_0000,
        ]) {
            for delta in -4..=4 {
                let a = edge.wrapping_add_signed(delta);
                assert_eq!(
                    B::ordinary_memory(a),
                    windows.iter().any(|r| r.contains(&a)),
                    "{a:#x}"
                );
                assert_eq!(
                    a.wrapping_sub(B::FLASH_STORE_BASE) < B::FLASH_STORE_SIZE,
                    a < 0x2000_0000
                );
                for n in [1, 2, 4] {
                    assert_eq!(
                        B::normal_memory(a, n),
                        windows
                            .iter()
                            .any(|r| r.contains(&a) && a.saturating_add(n) <= r.end),
                        "{a:#x} + {n}"
                    );
                }
            }
        }
    }

    #[test]
    fn disabled_bit_band_forwards_original_addresses() {
        type B = Bus<false>;
        let mut bus = Bus::<false>::new(false);
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        for a in [0x2200_0000, 0x23ff_fffc, 0x4200_0000, 0x43ff_fffc] {
            assert!(CpuBus::<Bus<true>>::alias(a).is_some());
            assert_eq!(CpuBus::<B>::alias(a), None);
            assert!(!B::ordinary_memory(a));
            assert!(!B::normal_memory(a, 4));
            assert_eq!(cpu.read32(&(), a), Ok(a));
            assert_eq!(
                cpu.write32(&(), a, 1),
                Err(BusError::Unmapped { address: a })
            );
            assert_eq!(
                cpu.probe(&(), a, AccessWidth::Word, BusAccessKind::Read),
                Err(BusError::Unmapped { address: a })
            );
            assert!(!crate::v7m::poll_ff::is_poll_register(
                cpu.bus,
                a,
                AccessWidth::Word
            ));
            assert_eq!(
                crate::v7m::poll_ff::poll_value(cpu.bus, cpu.scs, a, AccessWidth::Word, Tick(1)),
                Some((a, Tick(1)))
            );
        }
    }
}
