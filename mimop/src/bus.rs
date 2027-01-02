/// Width of a bus access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AccessWidth {
    Byte,     // 8-bit
    HalfWord, // 16-bit
    Word,     // 32-bit
}

/// Error from a bus access.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BusError {
    Unmapped {
        address: u32,
    },
    Alignment {
        address: u32,
        width: AccessWidth,
    },
    ReadOnly {
        address: u32,
    },
    /// Refused by a CPU-side memory-protection policy before reaching the
    /// bus (an MPU region's permissions, the default memory map's
    /// execute-never regions). Never produced by a bus slave; an Arm core
    /// reports it as a MemManage fault.
    AccessViolation {
        address: u32,
    },
    /// Refused because an unprivileged access targeted a privileged-only
    /// register (e.g. the RP2350 MPU registers). Never produced by a bus
    /// slave; an Arm core reports it as a precise BusFault.
    PrivilegeViolation {
        address: u32,
    },
    /// Refused because Non-secure code addressed Secure memory. Never produced by
    /// a bus slave; an Arm core reports it as a SecureFault.
    SecurityViolation {
        address: u32,
    },
    /// Answered with a bus error: access control in front of a slave, or a slave
    /// that is in reset or has no clock. An Arm core reports it as a precise
    /// BusFault.
    Refused {
        address: u32,
    },
}

/// Privilege override for the data accesses that follow
/// ([`BusAccessor::set_access_mode`]), honoured by CPU-side
/// access-policy decorators (the RP2350 MPU). Buses without an access
/// policy ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CpuAccessMode {
    /// The privilege of the executing context (the decorator's default).
    #[default]
    Current,
    /// Checked as an unprivileged access (LDRT / STRT family).
    Unprivileged,
    /// A lazy FP state save: checked with the privilege and the
    /// negative-priority state recorded when the FP frame was reserved
    /// (Arm FPCCR.USER and FPCCR.HFRDY == 0), not the executing context's.
    LazyFp {
        privileged: bool,
        negative_priority: bool,
    },
    /// Vector-table read during exception entry: always uses the default
    /// memory map (never checked against MPU regions).
    VectorTable,
}

/// Context captured by a Secure lazy FP store for fault delivery.
#[derive(Clone, Copy, Debug)]
pub struct LazyFpOwner {
    pub privileged: bool,
    pub thread: bool,
    pub primask: bool,
    pub basepri: u8,
    pub faultmask: bool,
}

/// Core bus access abstraction, generic over access context.
/// `Ctx` is SoC-specific (e.g., RP2040 provides MasterId).
pub trait BusAccessor<Ctx> {
    /// Optional Secure TT attribution supplied by an SoC. Called only by TT.
    fn tt_attribution(
        &self,
        _ctx: &Ctx,
        _address: u32,
        _alt: bool,
        _unpriv: bool,
        _privileged: bool,
    ) -> Option<u32> {
        None
    }
    /// Whether the instruction at `address` is in Non-secure memory. Called only
    /// by SG in Non-secure state.
    fn is_non_secure_instruction(&self, _ctx: &Ctx, _address: u32) -> bool {
        false
    }
    /// The Security Extension's rules for an access by the core, which come
    /// before those of its MPU. `Ok(false)` means that the MPU of the current
    /// state does not apply.
    fn check_security(
        &self,
        _ctx: &Ctx,
        _address: u32,
        _bytes: u32,
        _fetch: bool,
    ) -> Result<bool, BusError> {
        Ok(true)
    }
    /// The access control of the bus fabric, which comes after the MPU.
    fn check_fabric(
        &self,
        _ctx: &Ctx,
        _address: u32,
        _privileged: bool,
        _write: bool,
    ) -> Result<(), BusError> {
        Ok(())
    }
    /// The core entered a security state, or changed registers of the state it
    /// is not in.
    fn security_changed(&mut self, _ctx: &Ctx) {}
    /// Whether the core is in Non-secure state. Called only by TT.
    fn is_non_secure(&self, _ctx: &Ctx) -> bool {
        false
    }
    /// Sample only on dispatch so untimed cores need no clock in the instruction loop.
    fn coprocessor_tick(&self) -> Option<u64> {
        None
    }
    /// Executing core for side-band coprocessor state, when the bus has one.
    fn core_id(&self, _ctx: &Ctx) -> Option<usize> {
        None
    }
    /// Called before an instruction moves `words` words from or to `address` on. After an
    /// error it has changed nothing, so it can be executed again.
    fn before_transfer(&mut self, _ctx: &Ctx, _address: u32, _words: u32) -> Result<(), BusError> {
        Ok(())
    }
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError>;
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError>;
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError>;

    /// Executor-internal read of a side-effect-free System Control Block
    /// register (CCR, CPACR, FPCCR, FPCAR, or FPDSCR). Implementations may
    /// bypass the privilege check for architectural reads and skip MMIO bookkeeping.
    fn read_sysreg32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        self.read32(ctx, address)
    }

    /// Record VLSTM through the core-local exception controller.
    fn activate_lazy_fp(
        &mut self,
        _ctx: &Ctx,
        address: u32,
        _owner: LazyFpOwner,
    ) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }

    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError>;
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError>;
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError>;

    /// Side-effect-free check of whether a `kind` access of `width` at
    /// `address` would succeed (alignment, mapping, writability), returning
    /// the error the real access would report. Executors use it to validate
    /// every access of a multi-access instruction (LDM/STM, exception
    /// stacking, split unaligned accesses) before performing any of them,
    /// so a precise fault never leaves a partial memory update or a
    /// consumed read side effect behind.
    ///
    /// The default reports success, i.e. *no* preflight guarantee: the
    /// real access can still fail. Buses that back fault-precise cores
    /// (RP2350 `SystemBus`, `SimpleBus`, [`MockBus`]) override it.
    fn probe(
        &self,
        _ctx: &Ctx,
        _address: u32,
        _width: AccessWidth,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Ok(())
    }

    /// Preflight a whole unaligned transfer before the executor splits it
    /// into bytes (each of which it also probes). ARMv7-M / ARMv8-M support
    /// unaligned access only to Normal memory, so a bus with Device regions
    /// overrides this to fault there before any byte has a side effect.
    fn probe_unaligned(
        &self,
        _ctx: &Ctx,
        _address: u32,
        _width: AccessWidth,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Ok(())
    }

    /// Callers guarantee a word-aligned address and 1..=16 words.
    /// Return true only after the entire transfer has exactly the effects of
    /// a successful `probe_words(addr, n, kind)` followed by n successful
    /// ascending `read32` or `write32` calls, including access policy and MPU
    /// checks, write side effects and monitor clearing. Never access MMIO.
    /// Return false with no observable effects (including changes to the
    /// output buffer) otherwise. Declining is always correct.
    fn read_words_fast(&mut self, _ctx: &Ctx, addr: u32, out: &mut [u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
        false
    }

    /// Store under the same all-or-nothing contract as [`Self::read_words_fast`].
    fn write_words_fast(&mut self, _ctx: &Ctx, addr: u32, words: &[u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
        false
    }

    fn probe_words(
        &self,
        ctx: &Ctx,
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        for i in 0..count {
            self.probe(
                ctx,
                addr.wrapping_add(i.wrapping_mul(4)),
                AccessWidth::Word,
                kind,
            )?;
        }
        Ok(())
    }

    /// Instruction fetch of the halfword at `address`. An access-policy
    /// decorator checks execute permission here (an `AccessViolation`
    /// is an instruction access violation); the default is a plain
    /// [`Self::read16`].
    fn fetch16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.read16(ctx, address)
    }

    /// Return a side-effect-free instruction halfword only when the bus can
    /// prove that the ordinary fetch succeeds and the architecture's default
    /// execute-never map permits the address. Policy decorators may impose
    /// further restrictions. `None` uses the full fetch path, including its
    /// exact fault and address.
    #[inline]
    fn fetch16_fast(&self, _ctx: &Ctx, _address: u32) -> Option<u16> {
        None
    }

    /// True for a CPU-side access-policy decorator that checks
    /// [`Self::fetch16`] itself (execute permission). Executors apply
    /// their architecture's default execute-never map only when this is
    /// false, so a bare bus keeps the default-map behaviour.
    fn has_access_policy(&self) -> bool {
        false
    }

    /// Select the privilege the following data accesses are checked
    /// with, returning the previous mode so the caller can restore it.
    /// Buses without an access policy ignore it (the default returns
    /// [`CpuAccessMode::Current`]).
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        let _ = mode;
        CpuAccessMode::Current
    }

    /// Exclusive read (AHB5 `HEXCL` read: LDREX / LDAEX family). Returns
    /// the loaded value zero-extended to 32 bits. A bus fabric with a
    /// global exclusive monitor overrides it to also record the issuing
    /// manager's reservation. The default is a plain read (no global
    /// monitor: exclusivity is decided by the CPU's local monitor alone).
    fn read_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        Ok(match width {
            AccessWidth::Byte => self.read8(ctx, address)? as u32,
            AccessWidth::HalfWord => self.read16(ctx, address)? as u32,
            AccessWidth::Word => self.read32(ctx, address)?,
        })
    }

    /// Exclusive read with the global monitor's success status (`HEXOKAY`).
    /// Hazard3 uses the status to distinguish a refused reservation from a
    /// successful read. Existing buses have no global monitor or exclusive
    /// refusal region, so `true` preserves their local-monitor contract. An SoC
    /// bus with regions that refuse exclusives (for example RP2350 SystemBus
    /// with Hazard3) must override this method;
    /// otherwise AMOs in those regions succeed instead of raising mcause 7.
    fn read_exclusive_status(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<(u32, bool), BusError> {
        Ok((self.read_exclusive(ctx, address, width)?, true))
    }

    /// Exclusive write (AHB5 `HEXCL` write: STREX / STLEX family), issued
    /// only after the CPU's local monitor passed. Returns `Ok(true)` when
    /// the fabric reports exclusive success (`HEXOKAY`), `Ok(false)` when
    /// it reports failure — whether or not the data was committed is up to
    /// the fabric. The default always writes and succeeds.
    fn write_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<bool, BusError> {
        match width {
            AccessWidth::Byte => self.write8(ctx, address, value as u8)?,
            AccessWidth::HalfWord => self.write16(ctx, address, value as u16)?,
            AccessWidth::Word => self.write32(ctx, address, value)?,
        }
        Ok(true)
    }
}

/// Byte size of an access width.
pub const fn width_bytes(width: AccessWidth) -> u32 {
    match width {
        AccessWidth::Byte => 1,
        AccessWidth::HalfWord => 2,
        AccessWidth::Word => 4,
    }
}

/// Record of a single bus access (for test assertions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusAccess {
    pub kind: BusAccessKind,
    pub address: u32,
    pub width: AccessWidth,
    pub value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessKind {
    Read,
    Write,
}

/// Simple mock bus for testing. Backed by a flat `Vec<u8>` with a base address.
/// Context type is generic — MockBus accepts any context.
pub struct MockBus {
    memory: Vec<u8>,
    base_address: u32,
    log: Vec<BusAccess>,
}

impl MockBus {
    pub fn new(base_address: u32, size: usize) -> Self {
        Self {
            memory: vec![0; size],
            base_address,
            log: Vec::new(),
        }
    }

    /// Load data at an absolute address (for test setup).
    pub fn load(&mut self, address: u32, data: &[u8]) {
        let offset = (address - self.base_address) as usize;
        self.memory[offset..offset + data.len()].copy_from_slice(data);
    }

    /// Read raw bytes at an absolute address (for test verification).
    pub fn peek(&self, address: u32, len: usize) -> &[u8] {
        let offset = (address - self.base_address) as usize;
        &self.memory[offset..offset + len]
    }

    /// Read a single byte at `address` without logging.
    pub fn peek_u8(&self, address: u32) -> u8 {
        self.peek(address, 1)[0]
    }

    /// Read a little-endian u16 at `address` without logging.
    pub fn peek_u16(&self, address: u32) -> u16 {
        let bytes = self.peek(address, 2);
        u16::from_le_bytes(bytes.try_into().unwrap())
    }

    /// Read a little-endian u32 at `address` without logging. Used by
    /// bus-observing properties (store verification) to inspect memory
    /// state without side-effecting the access log.
    pub fn peek_u32(&self, address: u32) -> u32 {
        let bytes = self.peek(address, 4);
        u32::from_le_bytes(bytes.try_into().unwrap())
    }

    /// Get the access log for assertions.
    pub fn access_log(&self) -> &[BusAccess] {
        &self.log
    }

    /// Clear the access log.
    pub fn clear_log(&mut self) {
        self.log.clear();
    }

    fn offset(&self, address: u32) -> Result<usize, BusError> {
        let offset = address.wrapping_sub(self.base_address) as usize;
        if offset < self.memory.len() {
            Ok(offset)
        } else {
            Err(BusError::Unmapped { address })
        }
    }

    fn check_alignment(address: u32, width: AccessWidth) -> Result<(), BusError> {
        let align = match width {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        if !address.is_multiple_of(align) {
            Err(BusError::Alignment { address, width })
        } else {
            Ok(())
        }
    }
}

/// MockBus accepts any context type — it ignores the context.
impl<Ctx> BusAccessor<Ctx> for MockBus {
    fn probe(
        &self,
        _ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Self::check_alignment(address, width)?;
        let offset = self.offset(address)?;
        if offset + width_bytes(width) as usize > self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        Ok(())
    }

    fn read8(&mut self, _ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        let offset = self.offset(address)?;
        let value = self.memory[offset];
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::Byte,
            value: value as u32,
        });
        Ok(value)
    }

    fn read16(&mut self, _ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        let offset = self.offset(address)?;
        if offset + 1 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let value = u16::from_le_bytes([self.memory[offset], self.memory[offset + 1]]);
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::HalfWord,
            value: value as u32,
        });
        Ok(value)
    }

    fn read32(&mut self, _ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        let offset = self.offset(address)?;
        if offset + 3 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let value = u32::from_le_bytes([
            self.memory[offset],
            self.memory[offset + 1],
            self.memory[offset + 2],
            self.memory[offset + 3],
        ]);
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::Word,
            value,
        });
        Ok(value)
    }

    fn write8(&mut self, _ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        let offset = self.offset(address)?;
        self.memory[offset] = value;
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::Byte,
            value: value as u32,
        });
        Ok(())
    }

    fn write16(&mut self, _ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        let offset = self.offset(address)?;
        if offset + 1 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let bytes = value.to_le_bytes();
        self.memory[offset] = bytes[0];
        self.memory[offset + 1] = bytes[1];
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::HalfWord,
            value: value as u32,
        });
        Ok(())
    }

    fn write32(&mut self, _ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        let offset = self.offset(address)?;
        if offset + 3 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let bytes = value.to_le_bytes();
        self.memory[offset..offset + 4].copy_from_slice(&bytes);
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::Word,
            value,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x20000000;
    const SIZE: usize = 1024;

    #[test]
    fn read_write_u8_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write8(&(), BASE, 0x42).unwrap();
        assert_eq!(bus.read8(&(), BASE).unwrap(), 0x42);
    }

    #[test]
    fn read_write_u16_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write16(&(), BASE, 0xBEEF).unwrap();
        assert_eq!(bus.read16(&(), BASE).unwrap(), 0xBEEF);
    }

    #[test]
    fn read_write_u32_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write32(&(), BASE, 0xDEADBEEF).unwrap();
        assert_eq!(bus.read32(&(), BASE).unwrap(), 0xDEADBEEF);
    }

    #[test]
    fn little_endian_storage() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write32(&(), BASE, 0x04030201).unwrap();
        assert_eq!(bus.peek(BASE, 4), &[0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn unmapped_access() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read8(&(), 0x10000000);
        assert!(matches!(result, Err(BusError::Unmapped { .. })));
    }

    #[test]
    fn alignment_error_u16() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read16(&(), BASE + 1);
        assert!(matches!(result, Err(BusError::Alignment { .. })));
    }

    #[test]
    fn alignment_error_u32() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read32(&(), BASE + 2);
        assert!(matches!(result, Err(BusError::Alignment { .. })));
    }

    #[test]
    fn access_log_records_operations() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write8(&(), BASE, 0x42).unwrap();
        bus.read8(&(), BASE).unwrap();

        let log = bus.access_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].kind, BusAccessKind::Write);
        assert_eq!(log[0].value, 0x42);
        assert_eq!(log[1].kind, BusAccessKind::Read);
        assert_eq!(log[1].value, 0x42);
    }

    #[test]
    fn probe_reports_the_error_of_the_real_access_without_logging() {
        let bus = MockBus::new(BASE, SIZE);
        let probe = |a, w| BusAccessor::<()>::probe(&bus, &(), a, w, BusAccessKind::Write);
        assert_eq!(probe(BASE, AccessWidth::Word), Ok(()));
        assert!(matches!(
            probe(BASE + 2, AccessWidth::Word),
            Err(BusError::Alignment { .. })
        ));
        assert_eq!(
            probe(BASE + SIZE as u32 - 2, AccessWidth::Word),
            Err(BusError::Alignment {
                address: BASE + SIZE as u32 - 2,
                width: AccessWidth::Word
            })
        );
        assert_eq!(
            probe(BASE + SIZE as u32, AccessWidth::Byte),
            Err(BusError::Unmapped {
                address: BASE + SIZE as u32
            })
        );
        assert!(bus.access_log().is_empty(), "probe must not log");
    }

    #[test]
    fn load_and_peek() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.load(BASE + 10, &[0xAA, 0xBB, 0xCC]);
        assert_eq!(bus.peek(BASE + 10, 3), &[0xAA, 0xBB, 0xCC]);
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    const BASE: u32 = 0x20000000;
    const SIZE: usize = 256;

    proptest! {
        #[test]
        fn write_read_u8_consistent(offset in 0u32..256, value in any::<u8>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write8(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read8(&(), BASE + offset).unwrap(), value);
        }

        #[test]
        fn write_read_u16_consistent(offset in (0u32..128).prop_map(|x| x * 2), value in any::<u16>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write16(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read16(&(), BASE + offset).unwrap(), value);
        }

        /// `probe` predicts exactly what the real access reports.
        #[test]
        fn probe_agrees_with_access(
            address in (BASE - 8)..(BASE + SIZE as u32 + 8),
            w in 0u8..3,
            write in any::<bool>(),
        ) {
            let width = [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word][w as usize];
            let mut bus = MockBus::new(BASE, SIZE);
            let kind = if write { BusAccessKind::Write } else { BusAccessKind::Read };
            let probed = BusAccessor::<()>::probe(&bus, &(), address, width, kind);
            let real = match (width, write) {
                (AccessWidth::Byte, false) => bus.read8(&(), address).map(|_| ()),
                (AccessWidth::HalfWord, false) => bus.read16(&(), address).map(|_| ()),
                (AccessWidth::Word, false) => bus.read32(&(), address).map(|_| ()),
                (AccessWidth::Byte, true) => bus.write8(&(), address, 0),
                (AccessWidth::HalfWord, true) => bus.write16(&(), address, 0),
                (AccessWidth::Word, true) => bus.write32(&(), address, 0),
            };
            prop_assert_eq!(probed, real);
        }

        #[test]
        fn write_read_u32_consistent(offset in (0u32..63).prop_map(|x| x * 4), value in any::<u32>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write32(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read32(&(), BASE + offset).unwrap(), value);
        }
    }
}
