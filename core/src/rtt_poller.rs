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

/// RP2040 SRAM range for RTT control block scanning.
const SRAM_BASE: u32 = 0x2000_0000;
const SRAM_SIZE: usize = 264 * 1024; // 264KB
const SRAM_END: u32 = 0x2004_2000;

/// Portable RTT poller. Manages control block discovery, channel caching,
/// and ring buffer reading. Decoding (defmt vs raw) is the caller's job.
pub struct RttPoller {
    /// Address of the RTT control block (None until found).
    cb_addr: Option<u32>,
    /// Address hint from ELF symbol (re-checked each poll until magic is valid).
    symbol_addr: Option<u32>,
    /// Cached channel 0 state.
    channel: Option<CachedChannel>,
}

impl RttPoller {
    /// Create a new RTT poller.
    ///
    /// `symbol_addr`: address of `_SEGGER_RTT` from ELF, or `None` to scan SRAM.
    pub fn new(symbol_addr: Option<u32>) -> Self {
        RttPoller {
            cb_addr: None,
            symbol_addr,
            channel: None,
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
    pub fn poll(&mut self, mem: &mut impl RttMemory) -> Option<(Vec<u8>, bool)> {
        // Find control block if not yet known.
        if self.cb_addr.is_none() {
            self.discover_control_block(mem);
        }

        let cb_addr = self.cb_addr?;

        // Parse header and cache channel 0 if not yet done.
        if self.channel.is_none() {
            self.cache_channel(cb_addr, mem);
        }

        let channel = self.channel.as_ref()?;
        let buffer_ptr = channel.buffer_ptr;
        let buffer_size = channel.buffer_size;
        let read_offset = channel.read_offset;
        let is_defmt = channel.is_defmt;

        // Read the live write_offset from the control block.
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

        // Read ring buffer contents.
        let mut ring_buf = vec![0u8; buffer_size as usize];
        if mem.read_memory(buffer_ptr, &mut ring_buf) < buffer_size as usize {
            return None;
        }

        // Build channel state for reading.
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
            // Write back the new read_offset to emulator memory.
            // Channel 0 read_offset is at cb_addr + 24 (header) + 16 (offset within channel desc).
            let read_off_addr = cb_addr + 24 + 16;
            mem.write_memory(read_off_addr, &new_read.to_le_bytes());

            // Update cached read offset.
            if let Some(ref mut ch) = self.channel {
                ch.read_offset = new_read;
            }

            Some((out[..n].to_vec(), is_defmt))
        } else {
            None
        }
    }

    /// Discover the RTT control block address.
    fn discover_control_block(&mut self, mem: &impl RttMemory) {
        if let Some(sym_addr) = self.symbol_addr {
            // ELF symbol known: just check magic at that address.
            let mut magic_buf = [0u8; 16];
            if mem.read_memory(sym_addr, &mut magic_buf) == 16 && magic_buf == rtt::RTT_ID {
                self.cb_addr = Some(sym_addr);
            }
        } else {
            // No ELF symbol: scan SRAM for RTT magic.
            let mut sram = vec![0u8; SRAM_SIZE];
            mem.read_memory(SRAM_BASE, &mut sram);
            if let Some(offset) = rtt::scan_for_rtt(&sram) {
                self.cb_addr = Some(SRAM_BASE + offset as u32);
            }
        }
    }

    /// Parse the RTT header and cache channel 0 descriptor.
    fn cache_channel(&mut self, cb_addr: u32, mem: &mut impl RttMemory) {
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

        // Read channel 0 descriptor.
        let mut ch_buf = [0u8; 24];
        if mem.read_memory(cb_addr + 24, &mut ch_buf) < 24 {
            return;
        }
        if let Some(ch) = rtt::RttChannel::parse_32(&ch_buf)
            && ch.is_active()
            && ch.buffer_size > 0
            && ch.buffer_size <= 64 * 1024
            && ch.buffer_ptr >= SRAM_BASE
            && ch.buffer_ptr < SRAM_END
            && ch.read_offset < ch.buffer_size
            && ch.write_offset < ch.buffer_size
        {
            // Check channel name for "defmt".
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtt::RTT_ID;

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
            let offset = (addr - self.base) as usize;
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

        // Write RTT header
        mem.write_at(cb_addr, &RTT_ID);
        mem.write_at(cb_addr + 16, &1u32.to_le_bytes()); // max_up_channels = 1
        mem.write_at(cb_addr + 20, &0u32.to_le_bytes()); // max_down_channels = 0

        // Write channel 0 descriptor (at cb_addr + 24)
        mem.write_at(cb_addr + 24, &name_addr.to_le_bytes()); // name_ptr
        mem.write_at(cb_addr + 28, &ring_addr.to_le_bytes()); // buffer_ptr
        mem.write_at(cb_addr + 32, &ring_size.to_le_bytes()); // buffer_size
        mem.write_at(cb_addr + 36, &write_offset.to_le_bytes()); // write_offset
        mem.write_at(cb_addr + 40, &read_offset.to_le_bytes()); // read_offset
        mem.write_at(cb_addr + 44, &0u32.to_le_bytes()); // flags

        // Write channel name if provided
        if let Some(name) = channel_name {
            mem.write_at(name_addr, name);
        }

        // Write ring buffer data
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

        // Write ring buffer data manually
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

        // Check that read_offset was written back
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

        // First poll reads "AB"
        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"AB");

        // No new data
        assert!(poller.poll(&mut mem).is_none());

        // Write more data to ring buffer
        let ring_addr = SRAM_BASE + cb_offset + 256;
        mem.write_at(ring_addr + 2, b"CD");
        // Update write_offset in control block
        let write_off_addr = SRAM_BASE + cb_offset + 24 + 12;
        mem.write_at(write_off_addr, &4u32.to_le_bytes());

        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"CD");
    }

    #[test]
    fn no_rtt_control_block() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        // Empty memory, no RTT control block
        let mut poller = RttPoller::new(None);
        assert!(poller.poll(&mut mem).is_none());
    }

    #[test]
    fn symbol_address_not_yet_valid() {
        let mut mem = MockMemory::new(SRAM_BASE, SRAM_SIZE);
        // Symbol address given but magic not written yet
        let mut poller = RttPoller::new(Some(SRAM_BASE + 0x100));
        assert!(poller.poll(&mut mem).is_none());

        // Now write the control block
        setup_rtt_memory(&mut mem, 0x100, None, b"Late", 64, 4, 0);
        let result = poller.poll(&mut mem);
        assert_eq!(result.unwrap().0, b"Late");
    }
}
