//! Fast programming uses a page buffer separate from both executable aliases.
use super::*;
const FWAKEIE: u32 = 1 << 13;
const FWAKE: u32 = 64;
const OBWRE: u32 = 512;
const OBER: u32 = 32;
const MER: u32 = 4;
const BER32: u32 = 1 << 23;
const PER: u32 = 2;
pub(super) const OPTIONS: usize = 62 * 1024;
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
    pub(super) options: [u8; 16],
    pub(super) obr: u32,
    wpr: u32,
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
            options: [
                165, 90, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0,
            ],
            obr: 0x3ffff7c,
            wpr: u32::MAX,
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
            || f.mode() != PROGRAM
            || i >= OPTIONS && f.ctl & OBWRE == 0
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
            let (offset, len) = f.range().unwrap();
            let mode = f.mode();
            let page = if offset == OPTIONS {
                &mut f.options[..]
            } else {
                &mut self.flash[offset..offset + len]
            };
            if mode != PROGRAM {
                page.fill(255)
            } else {
                for (dst, src) in page.iter_mut().zip(&f.buffer) {
                    *dst &= *src;
                }
            }
            if offset == OPTIONS && mode == PROGRAM && f.obr & 2 != 0 && f.options[..2] == [165, 90]
            {
                self.flash.fill(255);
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
            4 | 8 | 36 if w.is_some() => {
                let flag = if a == 4 { LOCK } else { FAST_LOCK };
                match (f.key.take(), v) {
                    (None, 0x45670123) => f.key = Some(a),
                    (Some(k), 0xcdef89ab) if k == a && (a == 4 || f.ctl & LOCK == 0) => {
                        if a == 8 {
                            f.ctl |= OBWRE
                        } else {
                            f.ctl &= !flag
                        }
                    }
                    _ => return Err("FLASH invalid unlock sequence".into()),
                }
            }
            12 if v & !0xb070 == 0 => {
                if w.is_some() {
                    f.status &= !((v & 0x30) | (!v & FWAKE));
                }
                return Ok(f.status | u32::from(f.due.is_some()));
            }
            16 if w.is_none() => return Ok(f.ctl),
            28 if w.is_none() => return Ok(f.obr),
            32 if w.is_none() => return Ok(f.wpr),
            16 if v == LOCK | FAST_LOCK => f.ctl = v,
            16 if f.ctl & LOCK == 0 => {
                let mode = v & !(FAST_LOCK | LOCK | OBWRE | FWAKEIE | START | CLEAR | LOAD);
                let flags = (v & (LOCK | FAST_LOCK)) | (f.ctl & FAST_LOCK) | (f.ctl & v & OBWRE);
                if !matches!(mode, 0 | PROGRAM | ERASE | PER | OBER | MER | BER32)
                    || matches!(mode, PROGRAM | ERASE | BER32) && flags & FAST_LOCK != 0
                    || mode == OBER && flags & OBWRE == 0
                {
                    return Err(format!("unsupported FLASH CTLR {v:#x}"));
                }
                let old = f.mode();
                f.ctl = flags | mode | (v & FWAKEIE);
                match v & (START | CLEAR | LOAD) {
                    0 => {}
                    CLEAR if mode == PROGRAM => {
                        f.word = None;
                        f.page = None;
                        f.buffer = vec![255; 256];
                        f.status |= EOP;
                    }
                    LOAD if mode == PROGRAM && old == PROGRAM => {
                        let (i, word) = f.word.take().ok_or("FLASH BUFLOAD without data")?;
                        f.buffer[i..i + 4].copy_from_slice(&word.to_le_bytes());
                        f.status |= EOP;
                    }
                    START => {
                        let (page, len) = f.range().ok_or("FLASH invalid page or mode")?;
                        if page != OPTIONS
                            && mode != MER
                            && ((page / 2048..=(page + len - 1) / 2048)
                                .any(|i| f.wpr & (1 << i) == 0)
                                || f.obr & 2 != 0
                                    && (page < 2048 || flash_offset(self.fallback.pc).is_none()))
                        {
                            f.status |= 16;
                        } else {
                            f.due = Some(
                                self.now
                                    + match mode {
                                        PROGRAM => 72000,
                                        PER => 129600,
                                        _ => 120000,
                                    },
                            );
                        }
                    }
                    _ => return Err(format!("unsupported FLASH CTLR {v:#x}")),
                }
            }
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
    pub(super) fn reload(&mut self, old: &Self) {
        self.options = old.options;
        let o = self.options;
        self.wpr = u32::from_le_bytes([o[8], o[10], o[12], o[14]]);
        self.obr = u32::from(o.as_chunks::<2>().0.iter().any(|p| p[0] != !p[1]))
            | u32::from(o[..2] != [165, 90]) << 1
            | u32::from(o[2] & 31) << 2
            | 0x300
            | u32::from(o[4]) << 10
            | u32::from(o[6]) << 18;
    }
    pub(super) fn wake(&mut self) {
        self.status |= FWAKE;
    }
    pub(super) fn wake_irq(&self) -> bool {
        self.status & FWAKE != 0 && self.ctl & FWAKEIE != 0
    }
    fn mode(&self) -> u32 {
        self.ctl & !(OBWRE | FAST_LOCK | LOCK | FWAKEIE)
    }
    fn range(&self) -> Option<(usize, usize)> {
        let mode = self.mode();
        if mode == OBER {
            return (self.ctl & OBWRE != 0).then_some((OPTIONS, 16));
        }
        if mode == MER {
            return Some((0, OPTIONS));
        }
        if mode == BER32 {
            return (flash_offset(self.addr)? == 0 && self.obr & 2 == 0).then_some((0, 32768));
        }
        let len = match mode {
            PER => 1024,
            PROGRAM | ERASE => 256,
            _ => return None,
        };
        let offset = if self.addr == 0x1ffff800 && mode == PROGRAM && self.ctl & OBWRE != 0 {
            OPTIONS
        } else {
            flash_offset(self.addr)?
        };
        if offset % len != 0
            || mode == PROGRAM && (self.page != Some(offset) || self.word.is_some())
        {
            return None;
        }
        Some((offset, len))
    }

    pub(super) fn valid(&self) -> bool {
        matches!(self.buffer.len(), 0 | 256)
            && self
                .word
                .is_none_or(|(off, _)| self.buffer.len() == 256 && off < 256 && off % 4 == 0)
            && self
                .page
                .is_none_or(|p| p <= OPTIONS && p % 256 == 0 && self.buffer.len() == 256)
            && (self.due.is_none() || self.range().is_some())
    }
}

// RM §§20.1, 20.5.4 and DS alternate-function table note 2.
#[test]
fn option_reload_and_unprotect() {
    for g8u6 in [false, true] {
        let mut s = crate::System::default();
        s.bus.g8u6 = g8u6;
        s.bus.program.options[..4].copy_from_slice(&[0, 255, 7, !7]);
        s.bus.reset().unwrap();
        s.bus.flash.fill(0);
        s.hart.x[1] = 42;
        s.drive_pad(PortId::C, 3, Drive::Low).unwrap();
        assert_eq!(s.hart.x[1] == 42, g8u6);
        assert_eq!(s.peek(0, 1), None);
        s.bus.program.options.fill(255);
        let f = &mut s.bus.program;
        f.ctl = PROGRAM | OBWRE;
        f.buffer = vec![255; 256];
        f.buffer[..2].copy_from_slice(&[165, 90]);
        f.page = Some(OPTIONS);
        f.addr = 0x1ffff800;
        s.bus
            .flash_access(16, Some(PROGRAM | OBWRE | START))
            .unwrap();
        s.bus.now = 72000;
        s.bus.flash_event();
        assert!(s.bus.flash.iter().all(|v| *v == 255));
        assert_eq!(s.peek(0, 1), None);
        s.bus.reset().unwrap();
        assert_eq!(s.peek(0, 1), Some(255));
    }
}
