//! Sparse, zero-filled 512-byte sectors. Only dirty sectors enter snapshots.
use super::*;
use std::collections::BTreeMap;
pub(super) const CONFIG: &[u8] = &[
    9, 2, 32, 0, 1, 1, 0, 128, 25, 9, 4, 0, 0, 2, 8, 6, 80, 0, 7, 5, 2, 2, 64, 0, 0, 7, 5, 130, 2,
    64, 0, 0,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Recovery {
    #[default]
    Ready,
    Reset,
    Both,
    In,
    Out,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Disk {
    recovery: Recovery,
    stall_after_data: Option<u8>,
    blocks: u32,
    sectors: BTreeMap<u32, Vec<u8>>,
    csw: Option<[u8; 13]>,
    reply: Option<Packet>,
    offset: u32,
    left: u32,
    write: bool,
    failed: bool,
}

impl Peer {
    pub fn storage(blocks: u32) -> Result<Self, &'static str> {
        if !(1..=4096).contains(&blocks) {
            return Err("USB disk requires 1..4096 sectors");
        }
        Ok(Self {
            disk: Some(Box::new(Disk {
                blocks,
                ..Disk::default()
            })),
            ..Self::default()
        })
    }
    pub fn write_sector(&mut self, lba: u32, data: &[u8]) -> Result<(), &'static str> {
        let d = self.disk.as_mut().ok_or("no USB disk")?;
        if lba >= d.blocks || data.len() != 512 || d.csw.is_some() {
            return Err("invalid sector or USB disk busy");
        }
        d.sectors.insert(lba, data.to_vec());
        Ok(())
    }
    pub fn sector(&self, lba: u32) -> Option<&[u8]> {
        let d = self.disk.as_ref()?;
        (lba < d.blocks).then(|| d.sectors.get(&lba).map_or(&[0; 512][..], Vec::as_slice))
    }
}
impl Disk {
    pub(super) fn valid(&self) -> bool {
        (self.recovery == Recovery::Ready || self.csw.is_none())
            && matches!(self.stall_after_data, None | Some(2 | 130))
            && (1..=4096).contains(&self.blocks)
            && self
                .sectors
                .iter()
                .all(|(&i, b)| i < self.blocks && b.len() == 512)
            && self.offset % 64 == 0
            && (!self.write || self.left % 64 == 0)
            && self
                .offset
                .checked_add(self.left)
                .is_some_and(|n| n <= self.blocks * 512)
            && self
                .reply
                .is_none_or(|p| p.valid() && self.csw.is_some() && self.left == 0)
            && (self.left == 0 || self.csw.is_some())
            && self.csw.is_none_or(|s| &s[..4] == b"USBS" && s[12] <= 2)
    }
    pub(super) fn reset(&mut self) {
        *self = Self {
            blocks: self.blocks,
            sectors: std::mem::take(&mut self.sectors),
            ..Self::default()
        }
    }
    pub(super) fn bulk_reset(&mut self) {
        let recovering = self.recovery != Recovery::Ready;
        let halt = self.stall_after_data.filter(|&ep| self.halted(ep));
        self.reset();
        self.stall_after_data = halt;
        if recovering {
            self.recovery = Recovery::Both;
        }
    }
    pub(super) fn clear_halt(&mut self, ep: u8) {
        use Recovery::*;
        if self.stall_after_data == Some(ep) && self.halted(ep) {
            self.stall_after_data = None;
        }
        self.recovery = match (&self.recovery, ep) {
            (Both, 2) => In,
            (Both, 130) => Out,
            (In, 130) | (Out, 2) => Ready,
            _ => return,
        }
    }
    pub(super) fn halted(&self, ep: u8) -> bool {
        self.recovery != Recovery::Ready
            || (self.stall_after_data == Some(ep) && self.left == 0 && self.reply.is_none())
    }
    pub(super) fn check_out(&mut self, b: &[u8]) -> bool {
        if self.accepts(b) {
            return true;
        }
        if self.csw.is_none() {
            self.recovery = Recovery::Reset;
        }
        false
    }
    fn accepts(&self, b: &[u8]) -> bool {
        if self.csw.is_some() {
            return self.write && self.left != 0 && b.len() == 64.min(self.left as usize);
        }
        b.len() == 31
            && &b[..4] == b"USBC"
            && b[12] & 127 == 0
            && b[13] == 0
            && (1..=16).contains(&b[14])
    }
    pub(super) fn out(&mut self, b: &[u8]) {
        if !self.accepts(b) {
            return;
        }
        if self.left > 0 {
            let i = (self.offset % 512) as usize;
            self.sectors
                .entry(self.offset / 512)
                .or_insert_with(|| vec![0; 512])[i..i + b.len()]
                .copy_from_slice(b);
            self.advance(b.len());
            return;
        }
        let mut csw = [0; 13];
        csw[..4].copy_from_slice(b"USBS");
        csw[4..8].copy_from_slice(&b[4..8]);
        let len = u32::from_le_bytes(b[8..12].try_into().unwrap());
        let c = &b[15..];
        let mut data = vec![];
        let mut ok = true;
        self.write = false;
        match c[0] {
            0 | 0x1b | 0x1e | 0x35 => {}
            0x12 => {
                data.extend([0, 128, 5, 2, 31, 0, 0, 0]);
                data.extend(b"mimop   USB Disk        0001");
                data.truncate(c[4] as usize)
            }
            3 => {
                data.resize(18, 0);
                data[0] = 0x70;
                data[7] = 10;
                if self.failed {
                    data[2] = 5;
                    data[12] = 0x20
                }
                data.truncate(c[4] as usize)
            }
            0x1a => data.extend([3, 0, 0, 0]),
            0x25 => {
                data.extend((self.blocks - 1).to_be_bytes());
                data.extend(512u32.to_be_bytes())
            }
            0x28 | 0x2a => {
                let lba = u32::from_be_bytes(c[2..6].try_into().unwrap());
                let count = u32::from(u16::from_be_bytes([c[7], c[8]]));
                self.write = c[0] == 0x2a;
                ok = lba < self.blocks && count <= self.blocks - lba && b[14] >= 10;
                if ok {
                    self.offset = lba * 512;
                    self.left = count * 512
                }
            }
            _ => ok = false,
        }
        // BOT §6.7 compares the command's intent with the host's data phase.
        let input = b[12] == 128;
        let intended = self.left + data.len() as u32;
        let mismatch = intended != 0 && input == self.write;
        let phase_error = mismatch || intended > len;
        // Reject short writes before modifying any sector.
        if mismatch || (self.write && phase_error) {
            self.left = 0;
            data.clear();
        }
        self.left = self.left.min(len);
        data.truncate(len as usize);
        let residue = len - self.left - data.len() as u32;
        if residue != 0 {
            self.stall_after_data = Some(if input { 130 } else { 2 });
        }
        if !data.is_empty() {
            self.reply = Packet::new(&data)
        }
        csw[8..12].copy_from_slice(&residue.to_le_bytes());
        csw[12] = if phase_error { 2 } else { u8::from(!ok) };
        self.failed = !ok;
        self.csw = Some(csw)
    }
    fn advance(&mut self, n: usize) {
        self.offset += n as u32;
        self.left -= n as u32;
        if self.left == 0 {
            self.offset = 0;
        }
    }
    pub(super) fn input(&self) -> Option<Packet> {
        if self.reply.is_some() {
            return self.reply;
        }
        if self.left == 0 {
            return Packet::new(&self.csw?);
        }
        if self.write {
            return None;
        }
        let i = (self.offset % 512) as usize;
        let b = self
            .sectors
            .get(&(self.offset / 512))
            .map_or(&[0; 512][..], Vec::as_slice);
        Packet::new(&b[i..i + self.left.min(64) as usize])
    }
    pub(super) fn ack(&mut self) {
        if self.reply.take().is_none() {
            if self.left > 0 {
                self.advance(self.left.min(64) as usize)
            } else {
                self.csw = None
            }
        }
    }
}
