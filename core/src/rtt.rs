//! SEGGER RTT (Real-Time Transfer) memory structure parsing.
//!
//! Parses the RTT control block and ring buffers from raw memory.
//! Architecture-independent — only the memory layout interpretation lives here.
//! Control block discovery (RAM scan / ELF symbol), polling, and UI integration
//! are the caller's responsibility.
//!
//! Reference: probe-rs rtt.rs / channel.rs, SEGGER RTT specification.

/// RTT magic string: "SEGGER RTT" null-padded to 16 bytes.
pub const RTT_ID: [u8; 16] = *b"SEGGER RTT\0\0\0\0\0\0";

/// RTT control block header (24 bytes).
/// Followed by up channel descriptors, then down channel descriptors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RttHeader {
    pub max_up_channels: u32,
    pub max_down_channels: u32,
}

/// A single RTT channel descriptor (parsed from 24 bytes for 32-bit targets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RttChannel {
    /// Pointer to null-terminated channel name (0 = unnamed).
    pub name_ptr: u32,
    /// Pointer to ring buffer data (0 = channel not in use).
    pub buffer_ptr: u32,
    /// Total ring buffer size in bytes.
    pub buffer_size: u32,
    /// Write position (next byte to write). 0 <= write < buffer_size.
    pub write_offset: u32,
    /// Read position (next byte to read). 0 <= read < buffer_size.
    pub read_offset: u32,
    /// Channel mode flags.
    pub flags: u32,
}

/// Channel operating mode (lowest 2 bits of flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelMode {
    /// If data doesn't fit entirely, skip write completely.
    NoBlockSkip = 0,
    /// Write as much as possible, discard the rest.
    NoBlockTrim = 1,
    /// Spin-wait if buffer is full.
    BlockIfFull = 2,
}

impl ChannelMode {
    pub fn from_flags(flags: u32) -> Self {
        match flags & 0x3 {
            0 => ChannelMode::NoBlockSkip,
            1 => ChannelMode::NoBlockTrim,
            2 => ChannelMode::BlockIfFull,
            _ => ChannelMode::NoBlockSkip, // 3 is undefined, treat as skip
        }
    }
}

/// Size of the control block header in bytes.
const HEADER_SIZE: usize = 24;

/// Size of a 32-bit channel descriptor in bytes.
const CHANNEL_DESC_SIZE_32: usize = 24;

impl RttHeader {
    /// Parse the RTT control block header from raw bytes.
    /// Returns None if magic string doesn't match or data is too short.
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < HEADER_SIZE {
            return None;
        }
        if data[..16] != RTT_ID {
            return None;
        }
        let max_up = u32::from_le_bytes(data[16..20].try_into().ok()?);
        let max_down = u32::from_le_bytes(data[20..24].try_into().ok()?);
        Some(RttHeader {
            max_up_channels: max_up,
            max_down_channels: max_down,
        })
    }

    /// Total size of the full control block (header + all channel descriptors).
    pub fn control_block_size(&self) -> usize {
        HEADER_SIZE
            + (self.max_up_channels as usize + self.max_down_channels as usize)
                * CHANNEL_DESC_SIZE_32
    }
}

impl RttChannel {
    /// Parse a 32-bit channel descriptor from raw bytes (24 bytes).
    pub fn parse_32(data: &[u8]) -> Option<Self> {
        if data.len() < CHANNEL_DESC_SIZE_32 {
            return None;
        }
        let r = |off: usize| -> u32 { u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        Some(RttChannel {
            name_ptr: r(0),
            buffer_ptr: r(4),
            buffer_size: r(8),
            write_offset: r(12),
            read_offset: r(16),
            flags: r(20),
        })
    }

    /// Whether this channel is in use (buffer pointer != 0).
    pub fn is_active(&self) -> bool {
        self.buffer_ptr != 0 && self.buffer_size > 0
    }

    /// Channel mode.
    pub fn mode(&self) -> ChannelMode {
        ChannelMode::from_flags(self.flags)
    }

    /// Number of bytes available to read from this up channel.
    pub fn readable_bytes(&self) -> u32 {
        if self.buffer_size == 0 {
            return 0;
        }
        if self.write_offset >= self.read_offset {
            self.write_offset - self.read_offset
        } else {
            self.buffer_size - self.read_offset + self.write_offset
        }
    }

    /// Read available data from the ring buffer into `out`.
    /// `buffer` is the ring buffer content (buffer_size bytes).
    /// Returns the number of bytes read and the new read_offset.
    pub fn read_from_buffer(&self, buffer: &[u8], out: &mut [u8]) -> (usize, u32) {
        if self.buffer_size == 0 || buffer.len() < self.buffer_size as usize {
            return (0, self.read_offset);
        }

        let size = self.buffer_size as usize;
        let mut read = self.read_offset as usize;
        let write = self.write_offset as usize;
        let mut total = 0;

        // Up to 2 iterations: before wrap, after wrap
        for _ in 0..2 {
            let contiguous = if read <= write {
                write - read
            } else {
                size - read
            };

            let to_copy = contiguous.min(out.len() - total);
            if to_copy == 0 {
                break;
            }

            out[total..total + to_copy].copy_from_slice(&buffer[read..read + to_copy]);
            total += to_copy;
            read += to_copy;
            if read >= size {
                read = 0;
            }
        }

        (total, read as u32)
    }
}

/// Parse all up channels from a full control block.
pub fn parse_up_channels(control_block: &[u8]) -> Option<Vec<RttChannel>> {
    let header = RttHeader::parse(control_block)?;
    let mut channels = Vec::new();
    for i in 0..header.max_up_channels as usize {
        let offset = HEADER_SIZE + i * CHANNEL_DESC_SIZE_32;
        let ch = RttChannel::parse_32(&control_block[offset..])?;
        channels.push(ch);
    }
    Some(channels)
}

/// Parse all down channels from a full control block.
pub fn parse_down_channels(control_block: &[u8]) -> Option<Vec<RttChannel>> {
    let header = RttHeader::parse(control_block)?;
    let up_size = header.max_up_channels as usize * CHANNEL_DESC_SIZE_32;
    let mut channels = Vec::new();
    for i in 0..header.max_down_channels as usize {
        let offset = HEADER_SIZE + up_size + i * CHANNEL_DESC_SIZE_32;
        let ch = RttChannel::parse_32(&control_block[offset..])?;
        channels.push(ch);
    }
    Some(channels)
}

/// Scan a memory region for the RTT magic string.
/// Returns the offset within `memory` where the control block starts.
pub fn scan_for_rtt(memory: &[u8]) -> Option<usize> {
    // RTT ID must be word-aligned (4-byte)
    (0..memory.len().saturating_sub(HEADER_SIZE))
        .step_by(4)
        .find(|&offset| memory[offset..offset + 16] == RTT_ID)
}

// ---------------------------------------------------------------------------
// Tests (TDD — written before implementation was finalized)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal control block in memory.
    fn build_control_block(max_up: u32, max_down: u32, channels: &[RttChannel]) -> Vec<u8> {
        let mut buf = Vec::new();
        // Header
        buf.extend_from_slice(&RTT_ID);
        buf.extend_from_slice(&max_up.to_le_bytes());
        buf.extend_from_slice(&max_down.to_le_bytes());
        // Channel descriptors
        for ch in channels {
            buf.extend_from_slice(&ch.name_ptr.to_le_bytes());
            buf.extend_from_slice(&ch.buffer_ptr.to_le_bytes());
            buf.extend_from_slice(&ch.buffer_size.to_le_bytes());
            buf.extend_from_slice(&ch.write_offset.to_le_bytes());
            buf.extend_from_slice(&ch.read_offset.to_le_bytes());
            buf.extend_from_slice(&ch.flags.to_le_bytes());
        }
        buf
    }

    // --- Header parsing ---

    #[test]
    fn parse_header_valid() {
        let cb = build_control_block(2, 1, &[]);
        let header = RttHeader::parse(&cb).unwrap();
        assert_eq!(header.max_up_channels, 2);
        assert_eq!(header.max_down_channels, 1);
    }

    #[test]
    fn parse_header_bad_magic() {
        let mut cb = build_control_block(1, 0, &[]);
        cb[0] = b'X'; // corrupt magic
        assert!(RttHeader::parse(&cb).is_none());
    }

    #[test]
    fn parse_header_too_short() {
        assert!(RttHeader::parse(&[0u8; 10]).is_none());
    }

    #[test]
    fn control_block_size() {
        let header = RttHeader {
            max_up_channels: 2,
            max_down_channels: 1,
        };
        // 24 + 3 * 24 = 96
        assert_eq!(header.control_block_size(), 24 + 3 * 24);
    }

    // --- Channel parsing ---

    #[test]
    fn parse_channel_active() {
        let ch = RttChannel {
            name_ptr: 0x20001000,
            buffer_ptr: 0x20002000,
            buffer_size: 1024,
            write_offset: 100,
            read_offset: 50,
            flags: 1, // NoBlockTrim
        };
        let cb = build_control_block(1, 0, std::slice::from_ref(&ch));
        let channels = parse_up_channels(&cb).unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0], ch);
        assert!(channels[0].is_active());
        assert_eq!(channels[0].mode(), ChannelMode::NoBlockTrim);
    }

    #[test]
    fn parse_channel_inactive() {
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0,
            buffer_size: 0,
            write_offset: 0,
            read_offset: 0,
            flags: 0,
        };
        let cb = build_control_block(1, 0, &[ch]);
        let channels = parse_up_channels(&cb).unwrap();
        assert!(!channels[0].is_active());
    }

    // --- Ring buffer reading ---

    #[test]
    fn readable_bytes_normal() {
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 50,
            read_offset: 20,
            flags: 0,
        };
        assert_eq!(ch.readable_bytes(), 30);
    }

    #[test]
    fn readable_bytes_wrapped() {
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 10,
            read_offset: 90,
            flags: 0,
        };
        // 100 - 90 + 10 = 20
        assert_eq!(ch.readable_bytes(), 20);
    }

    #[test]
    fn readable_bytes_empty() {
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 50,
            read_offset: 50,
            flags: 0,
        };
        assert_eq!(ch.readable_bytes(), 0);
    }

    #[test]
    fn read_from_buffer_normal() {
        // Buffer: [0,1,2,...,99], read=20, write=25
        let buffer: Vec<u8> = (0..100).collect();
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 25,
            read_offset: 20,
            flags: 0,
        };
        let mut out = [0u8; 10];
        let (n, new_read) = ch.read_from_buffer(&buffer, &mut out);
        assert_eq!(n, 5);
        assert_eq!(new_read, 25);
        assert_eq!(&out[..5], &[20, 21, 22, 23, 24]);
    }

    #[test]
    fn read_from_buffer_wrapped() {
        // Buffer: [0,1,...,99], read=95, write=5
        let buffer: Vec<u8> = (0..100).collect();
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 5,
            read_offset: 95,
            flags: 0,
        };
        let mut out = [0u8; 20];
        let (n, new_read) = ch.read_from_buffer(&buffer, &mut out);
        assert_eq!(n, 10); // 5 from end + 5 from start
        assert_eq!(new_read, 5);
        assert_eq!(&out[..10], &[95, 96, 97, 98, 99, 0, 1, 2, 3, 4]);
    }

    #[test]
    fn read_from_buffer_empty() {
        let buffer = vec![0u8; 100];
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 50,
            read_offset: 50,
            flags: 0,
        };
        let mut out = [0u8; 10];
        let (n, new_read) = ch.read_from_buffer(&buffer, &mut out);
        assert_eq!(n, 0);
        assert_eq!(new_read, 50);
    }

    #[test]
    fn read_from_buffer_partial_out() {
        // More data available than output buffer
        let buffer: Vec<u8> = (0..100).collect();
        let ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20000000,
            buffer_size: 100,
            write_offset: 30,
            read_offset: 10,
            flags: 0,
        };
        let mut out = [0u8; 5]; // Only 5 bytes of space
        let (n, new_read) = ch.read_from_buffer(&buffer, &mut out);
        assert_eq!(n, 5);
        assert_eq!(new_read, 15);
        assert_eq!(&out, &[10, 11, 12, 13, 14]);
    }

    // --- Memory scan ---

    #[test]
    fn scan_finds_rtt_id() {
        let mut memory = vec![0u8; 256];
        // Place RTT ID at offset 64
        memory[64..80].copy_from_slice(&RTT_ID);
        memory[80..84].copy_from_slice(&1u32.to_le_bytes()); // max_up
        memory[84..88].copy_from_slice(&0u32.to_le_bytes()); // max_down
        assert_eq!(scan_for_rtt(&memory), Some(64));
    }

    #[test]
    fn scan_no_rtt() {
        let memory = vec![0u8; 256];
        assert_eq!(scan_for_rtt(&memory), None);
    }

    #[test]
    fn scan_word_aligned() {
        let mut memory = vec![0u8; 256];
        // Place at non-aligned offset — should NOT be found
        memory[3..19].copy_from_slice(&RTT_ID);
        assert_eq!(scan_for_rtt(&memory), None);
    }

    // --- Channel mode ---

    #[test]
    fn channel_modes() {
        assert_eq!(ChannelMode::from_flags(0), ChannelMode::NoBlockSkip);
        assert_eq!(ChannelMode::from_flags(1), ChannelMode::NoBlockTrim);
        assert_eq!(ChannelMode::from_flags(2), ChannelMode::BlockIfFull);
        assert_eq!(ChannelMode::from_flags(3), ChannelMode::NoBlockSkip); // undefined
        assert_eq!(ChannelMode::from_flags(0x102), ChannelMode::BlockIfFull); // upper bits ignored
    }

    // --- Down channels ---

    #[test]
    fn parse_down_channels_offset() {
        let up_ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20001000,
            buffer_size: 512,
            write_offset: 0,
            read_offset: 0,
            flags: 0,
        };
        let down_ch = RttChannel {
            name_ptr: 0,
            buffer_ptr: 0x20002000,
            buffer_size: 256,
            write_offset: 0,
            read_offset: 0,
            flags: 1,
        };
        let cb = build_control_block(1, 1, &[up_ch, down_ch.clone()]);
        let channels = parse_down_channels(&cb).unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].buffer_ptr, 0x20002000);
        assert_eq!(channels[0].buffer_size, 256);
    }
}
