//! Classic pcap files with Ethernet frames, as far as replay and capture need them.

use essiun_core::ethernet::FRAME_LENGTH;
use std::io::{self, Write};

const NS: u64 = 1_000_000_000;
const NANO: u32 = 0xa1b23c4d;
const MICRO: u32 = 0xa1b2c3d4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub ns: u64,
    pub data: Vec<u8>,
}

/// Little-endian, nanosecond timestamps, no FCS.
pub struct Writer<W>(W);
impl<W: Write> Writer<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        for word in [NANO, 0x0004_0002, 0, 0, 262144, 1] {
            out.write_all(&word.to_le_bytes())?;
        }
        Ok(Self(out))
    }
    pub fn packet(&mut self, ns: u64, data: &[u8]) -> io::Result<()> {
        let sec = u32::try_from(ns / NS)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "pcap seconds overflow"))?;
        let len = data.len() as u32;
        let mut record = Vec::with_capacity(16 + data.len());
        for word in [sec, (ns % NS) as u32, len, len] {
            record.extend_from_slice(&word.to_le_bytes());
        }
        record.extend_from_slice(data);
        self.0.write_all(&record)
    }
    pub fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Read a file of either byte order and precision, removing a declared FCS.
pub fn parse(bytes: &[u8]) -> Result<Vec<Packet>, String> {
    let magic = u32::from_le_bytes(
        bytes
            .first_chunk()
            .copied()
            .ok_or("truncated pcap header")?,
    );
    let read = match magic {
        NANO | MICRO => u32::from_le_bytes,
        0x0a0d0d0a => return Err("pcapng: convert with editcap -F pcap in.pcapng out.pcap".into()),
        m if matches!(m.swap_bytes(), NANO | MICRO) => u32::from_be_bytes,
        _ => return Err("invalid pcap magic".into()),
    };
    let (header, mut rest) = bytes.split_at_checked(24).ok_or("truncated pcap header")?;
    let word = |b: &[u8], i: usize| read(b[i..i + 4].try_into().unwrap());
    let scale = if word(header, 0) == MICRO { 1000 } else { 1 };
    let version = if matches!(magic, NANO | MICRO) {
        0x0004_0002
    } else {
        0x0002_0004
    };
    if word(header, 4) != version {
        return Err("expected pcap version 2.4".into());
    }
    let link = word(header, 20);
    if link & 0xffff != 1 {
        return Err("expected Ethernet pcap".into());
    }
    // pcap-savefile(5): Reserved3 and R must be zero. P marks the FCS length in 16-bit words.
    if link & 0x0bff_0000 != 0 {
        return Err("reserved pcap link bits set".into());
    }
    let fcs = if link & (1 << 26) != 0 {
        (link >> 28) as usize * 2
    } else {
        0
    };
    let mut packets = vec![];
    while !rest.is_empty() {
        let error = |reason: &str| format!("packet {}: {reason}", packets.len() + 1);
        let (record, payload) = rest
            .split_at_checked(16)
            .ok_or_else(|| error("truncated record header"))?;
        let fraction = u64::from(word(record, 4)) * scale;
        if fraction >= NS {
            return Err(error("timestamp fraction >= 1 second"));
        }
        let len = word(record, 8);
        let original = word(record, 12);
        if len < original {
            return Err(error("truncated capture"));
        }
        if len > original {
            return Err(error("included length exceeds original length"));
        }
        let (data, next) = payload
            .split_at_checked(len as usize)
            .ok_or_else(|| error("truncated packet data"))?;
        let n = data.len().saturating_sub(fcs);
        if !FRAME_LENGTH.contains(&n) {
            return Err(error(&format!(
                "Ethernet frame length {n} outside {FRAME_LENGTH:?}"
            )));
        }
        packets.push(Packet {
            ns: u64::from(word(record, 0)) * NS + fraction,
            data: data[..n].to_vec(),
        });
        rest = next;
    }
    Ok(packets)
}
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn one_write_per_record() {
        #[derive(Default)]
        struct Writes {
            sizes: Vec<usize>,
        }
        impl Write for Writes {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.sizes.push(data.len());
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut writer = Writer(Writes::default());
        writer.packet(1, &[0; 60]).unwrap();
        writer.packet(2, &[0; 64]).unwrap();
        assert_eq!(writer.0.sizes, [76, 80]);
    }

    const GOLD: &[u8] = &[
        77, 60, 178, 161, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 1, 0, 0, 0, 1, 0, 0, 0,
        2, 0, 0, 0, 14, 0, 0, 0, 14, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13,
    ];
    #[test]
    fn golden() {
        let mut buf = vec![];
        let mut w = Writer::new(&mut buf).unwrap();
        w.packet(1_000_000_002, &GOLD[40..]).unwrap();
        assert!(w.packet(u64::MAX, &[]).is_err());
        assert_eq!(buf, GOLD);
        assert!(parse(&buf[..24]).unwrap().is_empty());
        for (magic, ns) in [(0xa1b23c4du32, 1_000_000_002), (0xa1b2c3d4, 1_000_002_000)] {
            buf[..4].copy_from_slice(&magic.to_le_bytes());
            let expected = vec![Packet {
                ns,
                data: GOLD[40..].to_vec(),
            }];
            assert_eq!(parse(&buf).unwrap(), expected);
            let mut big = buf.clone();
            for i in [0, 8, 12, 16, 20, 24, 28, 32, 36] {
                big[i..i + 4].reverse();
            }
            big.swap(4, 5);
            big.swap(6, 7);
            assert_eq!(parse(&big).unwrap(), expected);
        }
        buf[23] = 0x24;
        buf[32] = 18;
        buf[36] = 18;
        buf.extend([0; 4]);
        assert_eq!(parse(&buf).unwrap()[0].data, &GOLD[40..]);
    }
    #[test]
    fn invalid() {
        for n in 0..GOLD.len() {
            if n != 24 {
                assert!(parse(&GOLD[..n]).is_err());
            }
        }
        assert!(
            parse(&[10, 13, 13, 10])
                .unwrap_err()
                .contains("editcap -F pcap in.pcapng out.pcap")
        );
        for i in [0, 4, 20, 22, 23] {
            let mut b = GOLD.to_vec();
            b[i] ^= if i == 23 { 8 } else { 1 };
            assert!(parse(&b).is_err());
        }
        for (frac, n, m) in [
            (1_000_000_000, 14u32, 14u32),
            (0, 13, 14),
            (0, 15, 14),
            (0, 13, 13),
            (0, 1519, 1519),
        ] {
            let mut b = GOLD.to_vec();
            for word in [0, frac, n, m] {
                b.extend(word.to_le_bytes());
            }
            b.extend(vec![0; n as usize]);
            assert!(parse(&b).unwrap_err().contains("packet 2"));
        }
    }
    proptest! {
        #[test]
        fn roundtrip(items in prop::collection::vec(
            (0u64..4_294_967_296_000_000_000, prop::collection::vec(any::<u8>(), 14..=1518)), 0..5
        )) {
            let mut buf = vec![];
            let mut writer = Writer::new(&mut buf).unwrap();
            let packets: Vec<_> = items.into_iter().map(|(ns, data)| {
                writer.packet(ns, &data).unwrap();
                Packet { ns, data }
            }).collect();
            prop_assert_eq!(parse(&buf).unwrap(), packets);
        }
    }
}
