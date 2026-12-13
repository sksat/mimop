//! RTT poller: shared polling logic for RTT control block discovery and data reading.
//!
//! Extracts the polling state machine from the CLI's `RttReader` into a reusable
//! component. Both CLI and WASM bridge use this to poll RTT data from emulator memory.
//!
//! The poller handles:
//! - Control block discovery (via ELF symbol or SRAM scan)
//! - Channel 0 descriptor caching and validation
//! - Ring buffer reading with read_offset writeback
//! - defmt channel name detection
//!
//! Decoding (defmt vs raw text) is the caller's responsibility.

use crate::rtt;

/// Subset of memory access needed for RTT polling.
///
/// Same signatures as `DebugTarget::read_memory`/`write_memory`.
/// A blanket impl is provided for all `DebugTarget` implementors.
pub trait RttMemory {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize;
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize;
}

impl<T: crate::debug::DebugTarget> RttMemory for T {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        crate::debug::DebugTarget::read_memory(self, addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        crate::debug::DebugTarget::write_memory(self, addr, data)
    }
}

/// Cached channel 0 state.
struct CachedChannel {
    buffer_ptr: u32,
    buffer_size: u32,
    read_offset: u32,
    /// Whether the channel name is "defmt".
    pub is_defmt: bool,
}

/// Default RP2040 SRAM range for RTT control block scanning.
///
/// Used by [`RttPollerConfig::rp2040`] and by [`RttPoller::new`] (the
/// backwards-compatible RP2040 constructor). SoCs with a different SRAM
/// shape — notably RP2350 with its 520 KB SRAM — build their own
/// [`RttPollerConfig`] instead.
///
/// 型は `u32` を採用 (Cortex-M / RP2350 とも 32-bit addressing で、
/// [`RttPollerConfig::sram_size`] が `u32` であることに合わせる;
/// `sram_size: usize` だと `buffer_ptr.checked_add` のような u32
/// アドレス境界計算で overflow 検査の意味が薄れるため避ける)。
pub const RP2040_DEFAULT_RTT_SRAM_BASE: u32 = 0x2000_0000;
pub const RP2040_DEFAULT_RTT_SRAM_SIZE: u32 = 264 * 1024; // 264KB
pub const RP2040_DEFAULT_RTT_SRAM_END: u32 =
    RP2040_DEFAULT_RTT_SRAM_BASE + RP2040_DEFAULT_RTT_SRAM_SIZE;

/// Default RP2350 SRAM range for RTT control block scanning (520 KB at
/// 0x2000_0000; datasheet §2.2). Shared by Pico 2 and XIAO RP2350 board
/// crates through [`crate::board::BoardSystem::rtt_capability`], and by
/// [`RttPollerConfig::rp2350`] for direct CLI/test construction.
///
/// 型は `u32` を採用 (Cortex-M33 / Hazard3 とも 32-bit addressing で、
/// [`RttPollerConfig::sram_size`] が `u32` であることに合わせる;
/// `sram_size: usize` だと `buffer_ptr.checked_add` のような u32
/// アドレス境界計算で overflow 検査の意味が薄れるため避ける)。
pub const RP2350_DEFAULT_RTT_SRAM_BASE: u32 = 0x2000_0000;
pub const RP2350_DEFAULT_RTT_SRAM_SIZE: u32 = 520 * 1024; // 520KB
pub const RP2350_DEFAULT_RTT_SRAM_END: u32 =
    RP2350_DEFAULT_RTT_SRAM_BASE + RP2350_DEFAULT_RTT_SRAM_SIZE;

/// Configuration for [`RttPoller`].
///
/// Decouples the poller from any single SoC's SRAM geometry: hosts supply
/// the scan range alongside the optional ELF-symbol hint. RP2040 boards
/// keep their historical defaults via [`RttPollerConfig::rp2040`]; RP2350
/// boards advertise their full 520 KB SRAM through `BoardSystem::rtt_capability`.
///
/// Callers that only know the SRAM geometry — because symbol resolution
/// happens further down (e.g. `essiun-wasm`'s `RttState::from_elf`) —
/// should pass an [`RttScanRange`] instead, so they are never handed a
/// `symbol_addr` field whose value would be discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RttPollerConfig {
    /// Optional `_SEGGER_RTT` symbol address. `None` falls back to a scan.
    pub symbol_addr: Option<u32>,
    /// Inclusive lower bound of the SoC's SRAM (RTT control block + ring
    /// buffer must live in `[sram_base, sram_base + sram_size)`).
    pub sram_base: u32,
    /// Length of the SRAM window in bytes.
    pub sram_size: u32,
}

impl RttPollerConfig {
    /// Named constructor for the RP2040 / Pico / XIAO RP2040 geometry
    /// (264 KB SRAM at 0x2000_0000).
    pub fn rp2040(symbol_addr: Option<u32>) -> Self {
        Self {
            symbol_addr,
            sram_base: RP2040_DEFAULT_RTT_SRAM_BASE,
            sram_size: RP2040_DEFAULT_RTT_SRAM_SIZE,
        }
    }

    /// Named constructor for the RP2350 / Pico 2 / XIAO RP2350 geometry
    /// (520 KB SRAM at 0x2000_0000). Mirrors
    /// `BoardSystem::rtt_capability` for those boards, so CLI and direct
    /// callers can build a matching config without restating the literals.
    pub fn rp2350(symbol_addr: Option<u32>) -> Self {
        Self {
            symbol_addr,
            sram_base: RP2350_DEFAULT_RTT_SRAM_BASE,
            sram_size: RP2350_DEFAULT_RTT_SRAM_SIZE,
        }
    }
}

/// SRAM window a host supplies for RTT control-block scanning and
/// descriptor validation.
///
/// Deliberately *excludes* `symbol_addr`: resolving `_SEGGER_RTT` from the
/// ELF is the responsibility of whoever parses the ELF (such as
/// `essiun-wasm`'s `RttState::from_elf`), not of the host that only knows
/// the board's SRAM geometry. Passing an [`RttPollerConfig`] there instead
/// let callers hand over a `symbol_addr` that was then silently
/// overwritten — a type-level lie this struct removes.
///
/// [`RttPollerConfig`] is still the input to [`RttPoller::with_config`],
/// for callers that genuinely own both halves (CLI `RttReader`, tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RttScanRange {
    /// Inclusive lower bound of the SoC's SRAM.
    pub sram_base: u32,
    /// Length of the SRAM window in bytes.
    pub sram_size: u32,
}

impl RttScanRange {
    /// STM32H743ZI DTCM (RM0433 §2.3). RTT scans one contiguous window.
    pub fn stm32h743zi() -> Self {
        Self {
            sram_base: 0x2000_0000,
            sram_size: 128 * 1024,
        }
    }
    /// STM32G071RB SRAM window (RM0444, 36 KiB at 0x2000_0000).
    pub fn stm32g071rb() -> Self {
        Self {
            sram_base: 0x2000_0000,
            sram_size: 36 * 1024,
        }
    }
    /// STM32F411RE SRAM window (RM0383, 128 KiB at 0x2000_0000).
    pub fn stm32f411re() -> Self {
        Self {
            sram_base: 0x2000_0000,
            sram_size: 128 * 1024,
        }
    }

    /// RP2040 / Pico / XIAO RP2040 geometry (264 KB SRAM at 0x2000_0000).
    pub fn rp2040() -> Self {
        Self {
            sram_base: RP2040_DEFAULT_RTT_SRAM_BASE,
            sram_size: RP2040_DEFAULT_RTT_SRAM_SIZE,
        }
    }

    /// RP2350 / Pico 2 / XIAO RP2350 geometry (520 KB SRAM at 0x2000_0000).
    pub fn rp2350() -> Self {
        Self {
            sram_base: RP2350_DEFAULT_RTT_SRAM_BASE,
            sram_size: RP2350_DEFAULT_RTT_SRAM_SIZE,
        }
    }
}

/// Convert a half-open `base..end` address range into a base + length
/// window. An inverted or degenerate range saturates to length 0 rather
/// than underflowing into a window that spans (almost) the whole address
/// space.
///
/// Kept as the generic "I know the window as a range" entry point — the
/// `RP2040_DEFAULT_RTT_SRAM_BASE..RP2040_DEFAULT_RTT_SRAM_END` pair is the
/// natural way to spell an SRAM window — even though board crates now
/// advertise [`RttScanRange`] directly through
/// [`crate::board::BoardSystem::rtt_capability`].
impl From<core::ops::Range<u32>> for RttScanRange {
    fn from(range: core::ops::Range<u32>) -> Self {
        Self {
            sram_base: range.start,
            sram_size: range.end.saturating_sub(range.start),
        }
    }
}

/// A board's RTT capability: the SRAM window to scan **and** the memory
/// accessor to scan it with, advertised as one indivisible value.
///
/// Before this struct, [`crate::board::BoardSystem`] carried
/// two independent methods — `rtt_memory()` and `rtt_scan_range()` — and a
/// board that overrode only one produced a host-side silent no-op: the
/// bridge advertised RTT (`has_rtt() == true`) while `load_elf` quietly
/// skipped poller construction because the other half was `None`.
/// Bundling both halves into a single `Option` makes the
/// half-configured state unrepresentable: a board either advertises RTT
/// completely or not at all.
///
/// A named struct rather than a tuple so call sites read `cap.scan_range`
/// / `cap.memory`, and so future additions (a down-channel handle, a
/// per-board poll interval) are additive fields instead of tuple-arity
/// breakage.
///
/// [`scan_range`](Self::scan_range) is `Copy`, so callers that only need
/// the geometry can destructure it and drop the borrow immediately:
///
/// ```ignore
/// let range = board.rtt_capability().map(|cap| cap.scan_range);
/// ```
pub struct RttCapability<'a> {
    /// SRAM window the poller scans / validates buffer pointers against.
    pub scan_range: RttScanRange,
    /// Memory accessor the poller reads the control block and ring buffer
    /// through (and writes `read_offset` back to).
    pub memory: &'a mut dyn RttMemory,
}

/// Portable RTT poller. Manages control block discovery, channel caching,
/// and ring buffer reading. Decoding (defmt vs raw) is the caller's job.
pub struct RttPoller {
    /// Address of the RTT control block (None until found).
    cb_addr: Option<u32>,
    /// Address hint from ELF symbol (re-checked each poll until magic is valid).
    symbol_addr: Option<u32>,
    /// Cached channel 0 state.
    channel: Option<CachedChannel>,
    /// Inclusive lower bound of the SRAM scan/validation window.
    sram_base: u32,
    /// Exclusive upper bound (`sram_base + sram_size`, pre-computed at construction).
    sram_end: u32,
    /// SRAM window length in bytes (kept for the scan-buffer alloc).
    sram_size: u32,
}

impl RttPoller {
    /// Create a new RTT poller with the legacy RP2040 SRAM geometry
    /// (264 KB SRAM at 0x2000_0000). Equivalent to
    /// `Self::with_config(RttPollerConfig::rp2040(symbol_addr))`; kept as a
    /// compatibility shim for RP2040 callers (CLI `RttReader`, RP2040
    /// board tests).
    ///
    /// `symbol_addr`: address of `_SEGGER_RTT` from ELF, or `None` to scan SRAM.
    pub fn new(symbol_addr: Option<u32>) -> Self {
        Self::with_config(RttPollerConfig::rp2040(symbol_addr))
    }

    /// Create a new RTT poller from an explicit [`RttPollerConfig`].
    ///
    /// Hosts that target an SoC other than RP2040 build the
    /// config from `BoardSystem::rtt_capability` so symbol-driven discovery
    /// and the SRAM scan both honor the SoC's full SRAM window.
    pub fn with_config(config: RttPollerConfig) -> Self {
        let sram_end = config.sram_base.saturating_add(config.sram_size);
        RttPoller {
            cb_addr: None,
            symbol_addr: config.symbol_addr,
            channel: None,
            sram_base: config.sram_base,
            sram_end,
            sram_size: config.sram_size,
        }
    }

    /// Poll for new RTT data.
    ///
    /// Returns `Some((data, is_defmt_channel))` if data was read from channel 0.
    /// The `is_defmt_channel` flag indicates whether the channel name is "defmt",
    /// so the caller can route data through a defmt decoder or display as raw text.
    ///
    /// Returns `None` if no data is available (control block not found yet,
    /// no new data in ring buffer, etc.).
    pub fn poll(&mut self, mem: &mut dyn RttMemory) -> Option<(Vec<u8>, bool)> {
        if self.cb_addr.is_none() {
            self.discover_control_block(mem);
        }

        let cb_addr = self.cb_addr?;

        self.channel = None;
        self.cache_channel(cb_addr, mem);

        let channel = self.channel.as_ref()?;
        let buffer_ptr = channel.buffer_ptr;
        let buffer_size = channel.buffer_size;
        let read_offset = channel.read_offset;
        let is_defmt = channel.is_defmt;

        // Channel 0 write_offset is at cb_addr + 24 (header) + 12 (offset within channel desc).
        let write_off_addr = cb_addr + 24 + 12;
        let mut wo_buf = [0u8; 4];
        if mem.read_memory(write_off_addr, &mut wo_buf) < 4 {
            return None;
        }
        let write_offset = u32::from_le_bytes(wo_buf);

        if write_offset >= buffer_size {
            return None; // Corrupted write_offset
        }
        if write_offset == read_offset {
            return None; // No new data
        }

        let mut ring_buf = vec![0u8; buffer_size as usize];
        if mem.read_memory(buffer_ptr, &mut ring_buf) < buffer_size as usize {
            return None;
        }

        let ch = rtt::RttChannel {
            name_ptr: 0,
            buffer_ptr,
            buffer_size,
            write_offset,
            read_offset,
            flags: 0,
        };

        let mut out = vec![0u8; buffer_size as usize];
        let (n, new_read) = ch.read_from_buffer(&ring_buf, &mut out);

        if n > 0 {
            // Channel 0 read_offset is at cb_addr + 24 (header) + 16 (offset within channel desc).
            let read_off_addr = cb_addr + 24 + 16;
            mem.write_memory(read_off_addr, &new_read.to_le_bytes());

            if let Some(ref mut ch) = self.channel {
                ch.read_offset = new_read;
            }

            Some((out[..n].to_vec(), is_defmt))
        } else {
            None
        }
    }

    /// Discover the RTT control block address.
    fn discover_control_block(&mut self, mem: &dyn RttMemory) {
        if let Some(sym_addr) = self.symbol_addr {
            let mut magic_buf = [0u8; 16];
            if mem.read_memory(sym_addr, &mut magic_buf) == 16 && magic_buf == rtt::RTT_ID {
                self.cb_addr = Some(sym_addr);
            }
        } else {
            let mut sram = vec![0u8; self.sram_size as usize];
            mem.read_memory(self.sram_base, &mut sram);
            if let Some(offset) = rtt::scan_for_rtt(&sram) {
                self.cb_addr = Some(self.sram_base + offset as u32);
            }
        }
    }

    /// Parse the RTT header and cache channel 0 descriptor.
    fn cache_channel(&mut self, cb_addr: u32, mem: &mut dyn RttMemory) {
        let mut header_buf = [0u8; 24];
        if mem.read_memory(cb_addr, &mut header_buf) < 24 {
            return;
        }
        let header = match rtt::RttHeader::parse(&header_buf) {
            Some(h) => h,
            None => {
                // Magic not yet written — firmware hasn't initialized RTT yet.
                self.cb_addr = None;
                return;
            }
        };
        if header.max_up_channels == 0 {
            return;
        }

        let mut ch_buf = [0u8; 24];
        if mem.read_memory(cb_addr + 24, &mut ch_buf) < 24 {
            return;
        }
        // Buffer must fit entirely inside the configured SRAM window:
        // `buffer_ptr + buffer_size <= sram_end`. The checked_add guards
        // against u32 overflow when the firmware advertises a wild
        // pointer/size combination — a silent reject is the only safe
        // response, since the poller would otherwise read garbage.
        let sram_base = self.sram_base;
        let sram_end = self.sram_end;
        if let Some(ch) = rtt::RttChannel::parse_32(&ch_buf)
            && ch.is_active()
            && ch.buffer_size > 0
            && ch.buffer_size <= 64 * 1024
            && ch.buffer_ptr >= sram_base
            && let Some(buffer_end) = ch.buffer_ptr.checked_add(ch.buffer_size)
            && buffer_end <= sram_end
            && ch.read_offset < ch.buffer_size
            && ch.write_offset < ch.buffer_size
        {
            let is_defmt = if ch.name_ptr != 0 {
                let mut name_buf = [0u8; 6];
                mem.read_memory(ch.name_ptr, &mut name_buf) >= 5 && &name_buf[..5] == b"defmt"
            } else {
                false
            };

            self.channel = Some(CachedChannel {
                buffer_ptr: ch.buffer_ptr,
                buffer_size: ch.buffer_size,
                read_offset: ch.read_offset,
                is_defmt,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtt::RTT_ID;

    #[test]
    fn reset_offsets_start_a_new_rtt_stream() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb = SRAM_BASE + 0x100;
        setup_rtt_memory(&mut mem, 0x100, None, b"old-data", 64, 8, 0);
        let mut poller = RttPoller::new(Some(cb));
        assert_eq!(poller.poll(&mut mem).unwrap().0, b"old-data");
        mem.write_at(cb + 36, &0u32.to_le_bytes());
        mem.write_at(cb + 40, &0u32.to_le_bytes());
        assert!(poller.poll(&mut mem).is_none());
        mem.write_at(cb + 256, b"new");
        mem.write_at(cb + 36, &3u32.to_le_bytes());
        assert_eq!(poller.poll(&mut mem).unwrap().0, b"new");
    }

    #[test]
    fn stale_cached_offset_does_not_wrap_into_old_bytes() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb = SRAM_BASE + 0x100;
        setup_rtt_memory(&mut mem, 0x100, None, b"old-data", 64, 8, 0);
        let mut poller = RttPoller::new(Some(cb));
        poller.poll(&mut mem);
        mem.write_at(cb + 256, b"ok");
        mem.write_at(cb + 36, &2u32.to_le_bytes());
        mem.write_at(cb + 40, &0u32.to_le_bytes());
        assert_eq!(poller.poll(&mut mem).unwrap().0, b"ok");
    }

    #[test]
    fn changed_channel_descriptor_and_invalid_read_offset_are_rechecked() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb = SRAM_BASE + 0x100;
        setup_rtt_memory(&mut mem, 0x100, None, b"old", 64, 3, 0);
        let mut poller = RttPoller::new(Some(cb));
        assert_eq!(poller.poll(&mut mem).unwrap().0, b"old");
        mem.write_at(cb + 40, &64u32.to_le_bytes());
        assert!(poller.poll(&mut mem).is_none());
        let new_ring = cb + 512;
        mem.write_at(new_ring, b"fresh");
        mem.write_at(cb + 28, &new_ring.to_le_bytes());
        mem.write_at(cb + 32, &32u32.to_le_bytes());
        mem.write_at(cb + 36, &5u32.to_le_bytes());
        mem.write_at(cb + 40, &0u32.to_le_bytes());
        assert_eq!(poller.poll(&mut mem).unwrap().0, b"fresh");
    }

    /// Local aliases so existing RP2040-shaped tests keep their concise
    /// names while the public consts carry the explicit `RP2040_DEFAULT_*`
    /// prefix expected outside this module.
    const SRAM_BASE: u32 = RP2040_DEFAULT_RTT_SRAM_BASE;
    const SRAM_SIZE: usize = RP2040_DEFAULT_RTT_SRAM_SIZE as usize;
    const SRAM_END: u32 = RP2040_DEFAULT_RTT_SRAM_END;

    /// Mock memory for testing RttPoller.
    struct MockMemory {
        data: Vec<u8>,
        base: u32,
        writes: Vec<(u32, Vec<u8>)>,
    }

    impl MockMemory {
        fn new(base: u32, size: usize) -> Self {
            MockMemory {
                data: vec![0u8; size],
                base,
                writes: Vec::new(),
            }
        }

        fn write_at(&mut self, addr: u32, data: &[u8]) {
            // Guard against `addr < self.base` so tests
            // can freely reference addresses outside the mock's window
            // (e.g. a buffer_ptr in the XIP region below SRAM). The
            // debug-build subtraction previously panicked with
            // "attempt to subtract with overflow".
            let Some(offset) = (addr as usize).checked_sub(self.base as usize) else {
                return;
            };
            if offset + data.len() <= self.data.len() {
                self.data[offset..offset + data.len()].copy_from_slice(data);
            }
        }
    }

    impl RttMemory for MockMemory {
        fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
            if addr < self.base {
                return 0;
            }
            let offset = (addr - self.base) as usize;
            if offset >= self.data.len() {
                return 0;
            }
            let available = self.data.len() - offset;
            let to_copy = buf.len().min(available);
            buf[..to_copy].copy_from_slice(&self.data[offset..offset + to_copy]);
            to_copy
        }

        fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
            self.writes.push((addr, data.to_vec()));
            let offset = (addr - self.base) as usize;
            if offset + data.len() <= self.data.len() {
                self.data[offset..offset + data.len()].copy_from_slice(data);
            }
            data.len()
        }
    }

    /// Build a minimal RTT control block + channel 0 + ring buffer in mock memory.
    fn setup_rtt_memory(
        mem: &mut MockMemory,
        cb_offset: u32,
        channel_name: Option<&[u8]>,
        ring_data: &[u8],
        ring_size: u32,
        write_offset: u32,
        read_offset: u32,
    ) {
        let cb_addr = SRAM_BASE + cb_offset;
        let ring_addr = cb_addr + 256; // Place ring buffer after control block
        let name_addr = if channel_name.is_some() {
            cb_addr + 200
        } else {
            0u32
        };

        mem.write_at(cb_addr, &RTT_ID);
        mem.write_at(cb_addr + 16, &1u32.to_le_bytes()); // max_up_channels = 1
        mem.write_at(cb_addr + 20, &0u32.to_le_bytes()); // max_down_channels = 0

        mem.write_at(cb_addr + 24, &name_addr.to_le_bytes()); // name_ptr
        mem.write_at(cb_addr + 28, &ring_addr.to_le_bytes()); // buffer_ptr
        mem.write_at(cb_addr + 32, &ring_size.to_le_bytes()); // buffer_size
        mem.write_at(cb_addr + 36, &write_offset.to_le_bytes()); // write_offset
        mem.write_at(cb_addr + 40, &read_offset.to_le_bytes()); // read_offset
        mem.write_at(cb_addr + 44, &0u32.to_le_bytes()); // flags

        if let Some(name) = channel_name {
            mem.write_at(name_addr, name);
        }

        if !ring_data.is_empty() {
            mem.write_at(ring_addr, ring_data);
        }
    }

    #[test]
    fn discover_via_symbol() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        setup_rtt_memory(&mut mem, cb_offset, None, b"Hello", 64, 5, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        let result = poller.poll(&mut mem);

        assert!(result.is_some());
        let (data, is_defmt) = result.unwrap();
        assert_eq!(&data, b"Hello");
        assert!(!is_defmt);
    }

    #[test]
    fn discover_via_sram_scan() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x200;
        setup_rtt_memory(&mut mem, cb_offset, None, b"Scan!", 64, 5, 0);

        let mut poller = RttPoller::new(None); // No symbol
        let result = poller.poll(&mut mem);

        assert!(result.is_some());
        let (data, _) = result.unwrap();
        assert_eq!(&data, b"Scan!");
    }

    #[test]
    fn no_data_returns_none() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        // write_offset == read_offset → no data
        setup_rtt_memory(&mut mem, cb_offset, None, &[], 64, 0, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        let result = poller.poll(&mut mem);
        assert!(result.is_none());
    }

    #[test]
    fn defmt_channel_detected() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        setup_rtt_memory(&mut mem, cb_offset, Some(b"defmt\0"), b"binary", 64, 6, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        let result = poller.poll(&mut mem);

        assert!(result.is_some());
        let (data, is_defmt) = result.unwrap();
        assert_eq!(&data, b"binary");
        assert!(is_defmt);
    }

    #[test]
    fn non_defmt_channel() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        setup_rtt_memory(&mut mem, cb_offset, Some(b"Terminal\0"), b"text!", 64, 5, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        let result = poller.poll(&mut mem);

        assert!(result.is_some());
        let (data, is_defmt) = result.unwrap();
        assert_eq!(&data, b"text!");
        assert!(!is_defmt);
    }

    #[test]
    fn wraparound_read() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        let ring_size = 16u32;

        // Place data that wraps: read_offset=14, write_offset=3
        // Ring buffer: [A, B, C, 0, 0, ..., 0, X, Y]
        //               ^write=3          read=14^
        setup_rtt_memory(&mut mem, cb_offset, None, &[], ring_size, 3, 14);

        let ring_addr = SRAM_BASE + cb_offset + 256;
        let mut ring = vec![0u8; ring_size as usize];
        ring[14] = b'X';
        ring[15] = b'Y';
        ring[0] = b'A';
        ring[1] = b'B';
        ring[2] = b'C';
        mem.write_at(ring_addr, &ring);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        let result = poller.poll(&mut mem);

        assert!(result.is_some());
        let (data, _) = result.unwrap();
        assert_eq!(&data, b"XYABC");
    }

    #[test]
    fn read_offset_writeback() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        setup_rtt_memory(&mut mem, cb_offset, None, b"Hi", 64, 2, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));
        poller.poll(&mut mem);

        let read_off_addr = SRAM_BASE + cb_offset + 24 + 16;
        let write = mem.writes.iter().find(|(addr, _)| *addr == read_off_addr);
        assert!(write.is_some());
        let new_read = u32::from_le_bytes(write.unwrap().1[..4].try_into().unwrap());
        assert_eq!(new_read, 2);
    }

    #[test]
    fn second_poll_reads_new_data() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let cb_offset = 0x100;
        setup_rtt_memory(&mut mem, cb_offset, None, b"AB", 64, 2, 0);

        let mut poller = RttPoller::new(Some(SRAM_BASE + cb_offset));

        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"AB");

        assert!(poller.poll(&mut mem).is_none());

        let ring_addr = SRAM_BASE + cb_offset + 256;
        mem.write_at(ring_addr + 2, b"CD");
        let write_off_addr = SRAM_BASE + cb_offset + 24 + 12;
        mem.write_at(write_off_addr, &4u32.to_le_bytes());

        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"CD");
    }

    #[test]
    fn no_rtt_control_block() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let mut poller = RttPoller::new(None);
        assert!(poller.poll(&mut mem).is_none());
    }

    #[test]
    fn symbol_address_not_yet_valid() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        let mut poller = RttPoller::new(Some(SRAM_BASE + 0x100));
        assert!(poller.poll(&mut mem).is_none());

        setup_rtt_memory(&mut mem, 0x100, None, b"Late", 64, 4, 0);
        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"Late");
    }

    /// RP2350 SRAM geometry (520 KB at 0x2000_0000). Mirrors the values
    /// the rp-pico2 / xiao-rp2350 board crates advertise through
    /// `BoardSystem::rtt_capability`.
    const RP2350_SRAM_BASE: u32 = 0x2000_0000;
    const RP2350_SRAM_SIZE: u32 = 520 * 1024;

    /// Build an RP2350-shaped config for the upper-SRAM regression tests.
    fn rp2350_config(symbol_addr: Option<u32>) -> RttPollerConfig {
        RttPollerConfig {
            symbol_addr,
            sram_base: RP2350_SRAM_BASE,
            sram_size: RP2350_SRAM_SIZE,
        }
    }

    /// Write a header + channel-0 descriptor + ring buffer triple at an
    /// arbitrary absolute control-block address. Differs from
    /// [`setup_rtt_memory`] (which hard-codes the RP2040 base) so we can
    /// place RTT entirely inside the RP2350's upper SRAM half.
    #[allow(clippy::too_many_arguments)] // test fixture helper
    fn setup_rtt_at(
        mem: &mut MockMemory,
        cb_addr: u32,
        ring_addr: u32,
        name_addr: u32,
        channel_name: Option<&[u8]>,
        ring_data: &[u8],
        ring_size: u32,
        write_offset: u32,
        read_offset: u32,
    ) {
        mem.write_at(cb_addr, &RTT_ID);
        mem.write_at(cb_addr + 16, &1u32.to_le_bytes()); // max_up_channels = 1
        mem.write_at(cb_addr + 20, &0u32.to_le_bytes()); // max_down_channels = 0

        mem.write_at(cb_addr + 24, &name_addr.to_le_bytes());
        mem.write_at(cb_addr + 28, &ring_addr.to_le_bytes());
        mem.write_at(cb_addr + 32, &ring_size.to_le_bytes());
        mem.write_at(cb_addr + 36, &write_offset.to_le_bytes());
        mem.write_at(cb_addr + 40, &read_offset.to_le_bytes());
        mem.write_at(cb_addr + 44, &0u32.to_le_bytes());

        if let Some(name) = channel_name {
            mem.write_at(name_addr, name);
        }
        if !ring_data.is_empty() {
            mem.write_at(ring_addr, ring_data);
        }
    }

    #[test]
    fn rp2350_range_symbol_discovery_finds_high_sram_buffer() {
        // Control block + ring buffer placed in the RP2350 upper SRAM
        // half (>= 0x2004_2000, where the RP2040-shaped 264KB window
        // ends). The RP2040 default config used to silently drop these
        // — the RP2350 config must accept them.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_8000u32;
        let ring_addr = 0x2007_C000u32;
        let name_addr = cb_addr + 200;
        setup_rtt_at(
            &mut mem, cb_addr, ring_addr, name_addr, None, b"high!", 64, 5, 0,
        );

        let mut poller = RttPoller::with_config(rp2350_config(Some(cb_addr)));
        let result = poller.poll(&mut mem).expect("RP2350 high SRAM must poll");
        assert_eq!(&result.0, b"high!");
        assert!(!result.1);
    }

    #[test]
    fn rp2350_range_scan_mode_finds_high_sram_control_block() {
        // No ELF symbol: the SRAM scan must walk the full 520 KB window
        // and discover a control block placed deep in the upper half.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_8000u32;
        let ring_addr = 0x2007_C000u32;
        let name_addr = cb_addr + 200;
        setup_rtt_at(
            &mut mem,
            cb_addr,
            ring_addr,
            name_addr,
            None,
            b"Scan2350!",
            64,
            9,
            0,
        );

        let mut poller = RttPoller::with_config(rp2350_config(None));
        let result = poller.poll(&mut mem).expect("scan must find high-SRAM cb");
        assert_eq!(&result.0, b"Scan2350!");
    }

    #[test]
    fn cache_channel_rejects_buffer_overflow_or_off_sram() {
        // Three invalid layouts that must all be rejected by cache_channel's
        // `buffer_ptr + buffer_size <= sram_end` (overflow-safe) check.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);

        // (1) buffer_ptr inside SRAM, but buffer_ptr + buffer_size walks off
        //     the top end (sram_end = 0x2008_2000).
        let cb_addr = 0x2007_F000u32;
        let runaway_ptr = 0x2008_1000u32;
        // 0x2008_1000 + 0x4000 = 0x2008_5000 > 0x2008_2000 — must reject.
        setup_rtt_at(
            &mut mem,
            cb_addr,
            runaway_ptr,
            cb_addr + 200,
            None,
            b"never",
            0x4000,
            5,
            0,
        );
        let mut p = RttPoller::with_config(rp2350_config(Some(cb_addr)));
        // Force a poll so cache_channel runs; the channel must be rejected,
        // so subsequent polls keep returning None.
        assert!(p.poll(&mut mem).is_none());
        // Sanity: the cb was actually found (magic is valid), only the
        // channel descriptor was rejected.
        assert!(p.cb_addr.is_some());
        assert!(p.channel.is_none());

        // (2) buffer_ptr near u32::MAX with size that overflows u32. The
        //     channel-size <= 64 KiB guard fires first, so use the
        //     bound-check directly via a small construction.
        let mut mem2 = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb2 = 0x2007_E000u32;
        // buffer_ptr = 0xFFFF_F000, buffer_size = 0x2000 -> overflow when added.
        // Place a synthetic descriptor manually.
        mem2.write_at(cb2, &RTT_ID);
        mem2.write_at(cb2 + 16, &1u32.to_le_bytes());
        mem2.write_at(cb2 + 20, &0u32.to_le_bytes());
        mem2.write_at(cb2 + 24, &0u32.to_le_bytes()); // name_ptr
        mem2.write_at(cb2 + 28, &0xFFFF_F000u32.to_le_bytes()); // buffer_ptr
        mem2.write_at(cb2 + 32, &0x2000u32.to_le_bytes()); // buffer_size (<=64KB)
        mem2.write_at(cb2 + 36, &0u32.to_le_bytes()); // write_offset
        mem2.write_at(cb2 + 40, &0u32.to_le_bytes()); // read_offset
        mem2.write_at(cb2 + 44, &0u32.to_le_bytes()); // flags
        let mut p2 = RttPoller::with_config(rp2350_config(Some(cb2)));
        assert!(p2.poll(&mut mem2).is_none());
        assert!(p2.channel.is_none());

        // (3) buffer_ptr clearly below sram_base (e.g. XIP @ 0x1000_0000).
        let mut mem3 = MockMemory::new(0x1000_0000, RP2350_SRAM_SIZE as usize);
        let cb3 = 0x2007_E000u32;
        setup_rtt_at(&mut mem3, cb3, 0x1000_0000, cb3 + 200, None, b"x", 64, 1, 0);
        // MockMemory only spans XIP here; the poller still scans the
        // RP2350 SRAM window, so the descriptor magic is *not* found.
        // The expected behaviour at the cache_channel layer is captured
        // by (1) and (2); this case is a belt-and-braces sanity check.
        let mut p3 = RttPoller::with_config(rp2350_config(Some(cb3)));
        assert!(p3.poll(&mut mem3).is_none());
    }

    #[test]
    fn cache_channel_rejects_buffer_below_sram_base() {
        // Exercise the `ch.buffer_ptr >= sram_base` lower-bound guard. This pins the
        // "buffer_ptr points below SRAM" branch (e.g. firmware advertising
        // a ring buffer in the XIP region at 0x1000_0000).
        //
        // MockMemory is anchored at RP2350 SRAM base so the CB + magic
        // are legitimately findable, but buffer_ptr is set to the XIP
        // region well below sram_base. The guard must reject the
        // channel while keeping `cb_addr` populated (magic was valid).
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_E000u32;
        let ring_addr_below_sram = 0x1000_0000u32; // XIP — clearly < sram_base
        // ring_data write to XIP is silently dropped by MockMemory
        // (offset underflow ≫ data.len()); we only need the descriptor
        // fields to fire the guard.
        setup_rtt_at(
            &mut mem,
            cb_addr,
            ring_addr_below_sram,
            cb_addr + 200,
            None,
            b"x",
            64,
            1,
            0,
        );

        let mut poller = RttPoller::with_config(rp2350_config(Some(cb_addr)));
        assert!(poller.poll(&mut mem).is_none());
        // Sanity: cb was found (magic is valid), only the channel
        // descriptor was rejected by the lower-bound check.
        assert!(poller.cb_addr.is_some());
        assert!(
            poller.channel.is_none(),
            "buffer_ptr < sram_base must not be cached",
        );
    }

    #[test]
    fn rp2040_default_range_rejects_high_sram_buffer() {
        // Compatibility guard: the default RP2040 config (via the
        // backwards-compatible `RttPoller::new` constructor) must keep
        // rejecting buffers that live past 0x2004_2000.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_8000u32;
        let ring_addr = 0x2007_C000u32;
        let name_addr = cb_addr + 200;
        setup_rtt_at(
            &mut mem, cb_addr, ring_addr, name_addr, None, b"dropme", 64, 6, 0,
        );
        // Note we still pass the symbol — so the cb is discovered; only
        // the channel descriptor must be rejected because ring_addr is
        // beyond the RP2040 SRAM window end (SRAM_END).
        assert!(ring_addr >= SRAM_END);
        let mut poller = RttPoller::new(Some(cb_addr));
        assert!(poller.poll(&mut mem).is_none());
        assert!(poller.cb_addr.is_some());
        assert!(poller.channel.is_none());
    }

    #[test]
    fn scan_range_rp2040_matches_defaults() {
        let range = RttScanRange::rp2040();
        assert_eq!(range.sram_base, RP2040_DEFAULT_RTT_SRAM_BASE);
        assert_eq!(range.sram_size, RP2040_DEFAULT_RTT_SRAM_SIZE);
        assert_eq!(
            range.sram_base + range.sram_size,
            RP2040_DEFAULT_RTT_SRAM_END
        );
    }

    #[test]
    fn scan_range_rp2350_matches_defaults() {
        let range = RttScanRange::rp2350();
        assert_eq!(range.sram_base, RP2350_DEFAULT_RTT_SRAM_BASE);
        assert_eq!(range.sram_size, RP2350_DEFAULT_RTT_SRAM_SIZE);
        assert_eq!(
            range.sram_base + range.sram_size,
            RP2350_DEFAULT_RTT_SRAM_END
        );
    }

    #[test]
    fn scan_range_from_board_range_uses_start_and_length() {
        // A half-open `base..end` `Range<u32>` is the natural way to
        // spell an SRAM window; the conversion must turn `end` into a
        // *length*, not carry it through as an address.
        let range = RttScanRange::from(RP2350_DEFAULT_RTT_SRAM_BASE..RP2350_DEFAULT_RTT_SRAM_END);
        assert_eq!(range.sram_base, RP2350_DEFAULT_RTT_SRAM_BASE);
        assert_eq!(range.sram_size, RP2350_DEFAULT_RTT_SRAM_SIZE);
    }

    #[test]
    fn scan_range_from_inverted_board_range_is_empty() {
        // Defensive: an inverted/degenerate range must saturate to a
        // zero-length window rather than underflow into a huge one.
        // (Bounds come from bindings so clippy's `reversed_empty_ranges`
        // literal check doesn't fire on this deliberately-empty range.)
        let start = 0x2000_1000u32;
        let end = 0x2000_0000u32;
        let range = RttScanRange::from(start..end);
        assert_eq!(range.sram_base, start);
        assert_eq!(range.sram_size, 0);

        // Equal bounds are the boundary case of the same rule.
        let empty = RttScanRange::from(start..start);
        assert_eq!(empty.sram_size, 0);
    }

    #[test]
    fn scan_range_rp2350_drives_high_sram_discovery() {
        // Behavioural link: a config built from `RttScanRange::rp2350()`
        // plus a symbol hint must accept the upper-SRAM control block
        // that the RP2040 window rejects.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_8000u32;
        let ring_addr = 0x2007_C000u32;
        let name_addr = cb_addr + 200;
        setup_rtt_at(
            &mut mem,
            cb_addr,
            ring_addr,
            name_addr,
            None,
            b"scanrange",
            64,
            9,
            0,
        );

        let scan = RttScanRange::rp2350();
        let mut poller = RttPoller::with_config(RttPollerConfig {
            symbol_addr: Some(cb_addr),
            sram_base: scan.sram_base,
            sram_size: scan.sram_size,
        });
        let result = poller
            .poll(&mut mem)
            .expect("RttScanRange::rp2350 must poll");
        assert_eq!(&result.0, b"scanrange");
    }

    #[test]
    fn rtt_capability_carries_range_and_memory_together() {
        // Shape lock: the struct owns a `Copy` range plus a borrowed
        // accessor, so a board physically cannot advertise one without
        // the other.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, 1024);
        let cap = RttCapability {
            scan_range: RttScanRange::rp2350(),
            memory: &mut mem,
        };

        assert_eq!(cap.scan_range, RttScanRange::rp2350());

        let addr = RP2350_SRAM_BASE + 0x40;
        assert_eq!(cap.memory.write_memory(addr, b"cap"), 3);
        let mut buf = [0u8; 3];
        assert_eq!(cap.memory.read_memory(addr, &mut buf), 3);
        assert_eq!(&buf, b"cap");
    }

    #[test]
    fn rtt_capability_drives_a_full_poll() {
        // End-to-end through the capability: build the poller from
        // `cap.scan_range` (Copy, so the borrow of `cap` is not extended)
        // and poll through `cap.memory`.
        let mut mem = MockMemory::new(RP2350_SRAM_BASE, RP2350_SRAM_SIZE as usize);
        let cb_addr = 0x2007_0000u32;
        setup_rtt_at(
            &mut mem,
            cb_addr,
            cb_addr + 0x400,
            cb_addr + 200,
            None,
            b"via-cap",
            64,
            7,
            0,
        );

        let cap = RttCapability {
            scan_range: RttScanRange::rp2350(),
            memory: &mut mem,
        };

        let range = cap.scan_range;
        let mut poller = RttPoller::with_config(RttPollerConfig {
            symbol_addr: Some(cb_addr),
            sram_base: range.sram_base,
            sram_size: range.sram_size,
        });
        let (data, is_defmt) = poller.poll(cap.memory).expect("capability must poll");
        assert_eq!(&data, b"via-cap");
        assert!(!is_defmt);
    }
}
