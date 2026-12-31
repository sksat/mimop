//! Fast programming uses a page buffer separate from both executable aliases.
use super::*;
const LOCK: u32 = 128;
const FAST_LOCK: u32 = 32768;
const PROGRAM: u32 = 1 << 16;
const ERASE: u32 = 1 << 17;
const LOAD: u32 = 1 << 18;
const CLEAR: u32 = 1 << 19;
const START: u32 = 64;
const EOP: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Flash {
    ctl: u32,
    key: Option<u32>,
    addr: u32,
    status: u32,
    buffer: Vec<u8>,
    word: Option<(usize, u32)>,
    page: Option<usize>,
    due: Option<u64>,
}
impl Default for Flash {
    fn default() -> Self {
        Self {
            ctl: LOCK | FAST_LOCK,
            key: None,
            addr: 0,
            status: 0xb000,
            buffer: Vec::new(),
            word: None,
            page: None,
            due: None,
        }
    }
}
impl Fabric {
    pub(super) fn stage(&mut self, i: usize, n: usize, value: u32) -> Result<(), String> {
        let f = &mut self.program;
        if n != 4
            || !i.is_multiple_of(4)
            || f.ctl != PROGRAM
            || f.due.is_some()
            || f.word.is_some()
            || f.buffer.len() != 256
        {
            return Err(format!(
                "unsupported Flash programming {i:#x}/{n} CTLR {:#x}",
                f.ctl
            ));
        }
        if f.page.is_some_and(|page| page != i & !255) {
            return Err("FLASH mixed pages".into());
        }
        f.page = Some(i & !255);
        f.word = Some((i & 255, value));
        Ok(())
    }
    pub(super) fn flash_due(&self) -> u64 {
        self.program.due.map_or(u64::MAX, |d| {
            self.last
                .saturating_add(d.saturating_sub(self.sync_tick).div_ceil(self.div()))
        })
    }
    pub(crate) fn flash_event(&mut self) {
        let f = &mut self.program;
        if f.due.is_some_and(|d| d <= self.now) {
            let offset = flash_offset(f.addr).unwrap();
            let page = &mut self.flash[offset..offset + 256];
            if f.ctl == ERASE {
                page.fill(255)
            } else {
                for (dst, src) in page.iter_mut().zip(&f.buffer) {
                    *dst &= *src;
                }
            }
            f.due = None;
            f.status |= EOP;
        }
    }
    pub(super) fn flash_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let f = &mut self.program;
        let v = w.unwrap_or_default();
        if f.due.is_some() && w.is_some() {
            return Err("FLASH busy".into());
        }
        match a {
            4 | 36 if w.is_some() => {
                let flag = if a == 4 { LOCK } else { FAST_LOCK };
                match (f.key.take(), v) {
                    (None, 0x45670123) => f.key = Some(a),
                    (Some(k), 0xcdef89ab) if k == a && (a == 4 || f.ctl & LOCK == 0) => {
                        f.ctl &= !flag
                    }
                    _ => return Err("FLASH invalid unlock sequence".into()),
                }
            }
            12 if v & !0xb030 == 0 => {
                f.status &= !(v & 0x30);
                return Ok(f.status | u32::from(f.due.is_some()));
            }
            16 if w.is_none() => return Ok(f.ctl),
            16 if v == LOCK | FAST_LOCK => f.ctl = v,
            16 if f.ctl & (LOCK | FAST_LOCK) == 0 => match v {
                0 | PROGRAM | ERASE => f.ctl = v,
                _ if v == PROGRAM | CLEAR => {
                    f.ctl = PROGRAM;
                    f.word = None;
                    f.page = None;
                    f.buffer = vec![255; 256];
                    f.status |= EOP;
                }
                _ if v == PROGRAM | LOAD && f.ctl == PROGRAM => {
                    let (i, word) = f.word.take().ok_or("FLASH BUFLOAD without data")?;
                    f.buffer[i..i + 4].copy_from_slice(&word.to_le_bytes());
                    f.status |= EOP;
                }
                _ if v == f.ctl | START && matches!(f.ctl, PROGRAM | ERASE) => {
                    let page = flash_offset(f.addr)
                        .filter(|p| p % 256 == 0)
                        .ok_or("FLASH invalid page")?;
                    if f.ctl == PROGRAM && (f.page != Some(page) || f.word.is_some()) {
                        return Err("FLASH buffer address mismatch".into());
                    }
                    f.due = Some(self.now + if f.ctl == PROGRAM { 72000 } else { 120000 });
                }
                _ => return Err(format!("unsupported FLASH CTLR {v:#x}")),
            },
            20 => {
                if w.is_some() {
                    f.addr = v
                }
                return Ok(f.addr);
            }
            _ => return Err(format!("unsupported FLASH +{a:#x} {w:x?}")),
        }
        Ok(0)
    }
}

impl Flash {
    pub(super) fn valid(&self) -> bool {
        matches!(self.buffer.len(), 0 | 256)
            && self
                .word
                .is_none_or(|(off, _)| self.buffer.len() == 256 && off < 256 && off % 4 == 0)
            && self
                .page
                .is_none_or(|p| p < 62 * 1024 && p % 256 == 0 && self.buffer.len() == 256)
            && (self.due.is_none()
                || flash_offset(self.addr).is_some_and(|p| {
                    p % 256 == 0
                        && (self.ctl == ERASE || self.ctl == PROGRAM && self.page == Some(p))
                }))
    }
}
