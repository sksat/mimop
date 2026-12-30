use super::*;
pub(super) const GOTGCTL: u32 = 0;
pub(super) const GOTGINT: u32 = 4;
pub(super) const GAHBCFG: u32 = 8;
pub(super) const GUSBCFG: u32 = 12;
pub(super) const GRSTCTL: u32 = 16;
pub(super) const GINTSTS: u32 = 20;
pub(super) const GINTMSK: u32 = 24;
pub(super) const GRXSTSR: u32 = 28;
pub(super) const GRXSTSP: u32 = 32;
pub(super) const GRXFSIZ: u32 = 36;
pub(super) const DIEPTXF0: u32 = 40;
pub(super) const GCCFG: u32 = 56;
pub(super) const CID: u32 = 60;
pub(super) const GSNPSID: u32 = 0x40;
pub(super) const GHWCFG4: u32 = 0x50;
pub(super) const DCFG: u32 = 0x800;
pub(super) const DCTL: u32 = 0x804;
pub(super) const DSTS: u32 = 0x808;
pub(super) const DIEPMSK: u32 = 0x810;
pub(super) const DOEPMSK: u32 = 0x814;
pub(super) const DAINT: u32 = 0x818;
pub(super) const DAINTMSK: u32 = 0x81c;
pub(super) const DIEPEMPMSK: u32 = 0x834;
pub(super) const PCGCCTL: u32 = 0xe00;
pub(super) const DAD: u32 = 127 << 4;
pub(super) const PKTCNT: u32 = 1 << 19;
pub(super) const XFRSIZ: u32 = 0x7ffff;
pub(super) const BVALOEN: u32 = 1 << 6;
pub(super) const BVALOVAL: u32 = 1 << 7;
pub(super) const BSVLD: u32 = 1 << 19;
pub(super) const PHYSEL: u32 = 1 << 6;
pub(super) const FHMOD: u32 = 1 << 29;
pub(super) const DMAEN: u32 = 1 << 5;
pub(super) const GINT: u32 = 1 << 0;
pub(super) const CSRST: u32 = 1 << 0;
pub(super) const RXFFLSH: u32 = 1 << 4;
pub(super) const TXFFLSH: u32 = 1 << 5;
pub(super) const AHBIDL: u32 = 1 << 31;
pub(super) const SOF: u32 = 1 << 3;
pub(super) const RXFLVL: u32 = 1 << 4;
pub(super) const GINAKEFF: u32 = 1 << 6;
pub(super) const GONAKEFF: u32 = 1 << 7;
pub(super) const USBSUSP: u32 = 1 << 11;
pub(super) const USBRST: u32 = 1 << 12;
pub(super) const ENUMDNE: u32 = 1 << 13;
pub(super) const IEPINT: u32 = 1 << 18;
pub(super) const OEPINT: u32 = 1 << 19;
pub(super) const WKUPINT: u32 = 1 << 31;
pub(super) const PWRDWN: u32 = 1 << 16;
pub(super) const VBUSBSEN: u32 = 1 << 19;
pub(super) const NOVBUSSENS: u32 = 1 << 21;
pub(super) const VBDEN: u32 = 1 << 21;
pub(super) const RWUSIG: u32 = 1 << 0;
pub(super) const SDIS: u32 = 1 << 1;
pub(super) const GINSTS: u32 = 1 << 2;
pub(super) const GONSTS: u32 = 1 << 3;
pub(super) const SGINAK: u32 = 1 << 7;
pub(super) const CGINAK: u32 = 1 << 8;
pub(super) const SGONAK: u32 = 1 << 9;
pub(super) const CGONAK: u32 = 1 << 10;
pub(super) const EPENA: u32 = 1 << 31;
pub(super) const EPDIS: u32 = 1 << 30;
pub(super) const SDATA0PID: u32 = 1 << 28;
pub(super) const SNAK: u32 = 1 << 27;
pub(super) const CNAK: u32 = 1 << 26;
pub(super) const STALL: u32 = 1 << 21;
pub(super) const NAKSTS: u32 = 1 << 17;
pub(super) const USBAEP: u32 = 1 << 15;
pub(super) const XFRC: u32 = 1 << 0;
pub(super) const EPDISD: u32 = 1 << 1;
pub(super) const STUP: u32 = 1 << 3;
pub(super) const TXFE: u32 = 1 << 7;
pub(super) const TXFELVL: u32 = 1 << 7;
pub(super) const B2BSTUP: u32 = 1 << 6;
impl<const N: usize> Device<N> {
    fn txfe(&self, i: usize) -> u32 {
        let f = &self.tx[i];
        if f.free() != 0
            && (f.data.is_empty() || self.gahbcfg & TXFELVL == 0 && f.free() * 2 >= f.layout >> 16)
        {
            TXFE
        } else {
            0
        }
    }
    fn daint(&self) -> u32 {
        let mut bits = 0;
        for i in 0..self.instance.caps().endpoints {
            if self.input[i].int & self.diepmsk != 0
                || self.txfe(i) != 0 && self.diepempmsk & (1 << i) != 0
            {
                bits |= 1 << i;
            }
            if self.output[i].int & self.doepmsk != 0 {
                bits |= 1 << (16 + i);
            }
        }
        bits
    }
    fn interrupts(&self) -> u32 {
        let ep = self.daint() & self.daintmsk;
        let mut flags = self.gintsts;
        if ep & 0xffff != 0 {
            flags |= IEPINT;
        }
        if ep >> 16 != 0 {
            flags |= OEPINT;
        }
        if !self.status.is_empty() {
            flags |= RXFLVL;
        }
        if self.dctl & GINSTS != 0 {
            flags |= GINAKEFF;
        }
        if self.dctl & GONSTS != 0 {
            flags |= GONAKEFF;
        }
        flags
    }
    pub fn irq(&self) -> bool {
        self.gahbcfg & GINT != 0 && self.interrupts() & self.gintmsk != 0
    }
    fn index(&self, i: u32) -> Result<usize, &'static str> {
        if (i as usize) < self.instance.caps().endpoints {
            Ok(i as usize)
        } else {
            Err("OTG_FS endpoint")
        }
    }
    pub fn read(&mut self, a: u32) -> Result<u32, &'static str> {
        if a & 3 != 0 {
            return Err("OTG_FS alignment");
        }
        Ok(match a {
            GOTGCTL => self.gotgctl | 1 << 16 | if self.session() { BSVLD } else { 0 },
            GOTGINT => 0,
            GAHBCFG => self.gahbcfg,
            GUSBCFG => self.gusbcfg,
            GRSTCTL => AHBIDL,
            GINTSTS => self.interrupts(),
            GINTMSK => self.gintmsk,
            GRXSTSR => self.status.front().copied().unwrap_or(0),
            GRXSTSP => {
                let s = self.status.pop_front().unwrap_or(0);
                let ep = &mut self.output[(s & 15) as usize];
                ep.int |= match s >> 17 {
                    3 => XFRC,
                    4 => STUP,
                    _ => 0,
                };
                s
            }
            GRXFSIZ => self.rx_size,
            DIEPTXF0 => self.tx[0].layout,
            GCCFG => self.gccfg,
            CID => self.instance.caps().cid,
            GSNPSID => return Err("OTG_FS GSNPSID"),
            GHWCFG4 => 0, // Internal FS PHY has no wide UTMI interface.
            0x104..=0x13c => self.tx[self.index((a - 0x100) / 4)?].layout,
            DCFG => self.dcfg,
            DCTL => self.dctl,
            DSTS => self.dsts,
            DIEPMSK => self.diepmsk,
            DOEPMSK => self.doepmsk,
            DAINT => self.daint(),
            DAINTMSK => self.daintmsk,
            DIEPEMPMSK => self.diepempmsk,
            PCGCCTL => self.pcgcctl,
            0x900..=0xcff => {
                let i = self.index(((a - 0x900) & 511) / 32)?;
                let input = a < 0xb00;
                let ep = if input {
                    &self.input[i]
                } else {
                    &self.output[i]
                };
                match a & 31 {
                    0 => {
                        ep.ctl
                            | if i == 0 { USBAEP } else { 0 }
                            | if ep.pid == Pid::Data1 { 1 << 16 } else { 0 }
                    }
                    8 => ep.int | if input { self.txfe(i) } else { 0 },
                    16 => ep.size,
                    24 if input => self.tx[i].free(),
                    20 => return Err("OTG_FS endpoint DMA"),
                    _ => return Err("OTG_FS endpoint register"),
                }
            }
            0x1000..=0xffff => {
                self.index(a / 4096 - 1)?;
                self.rx.pop_front().unwrap_or(0)
            }
            0x400..=0x7ff | 0x100 => return Err("OTG_FS host"),
            _ => return Err("OTG_FS register"),
        })
    }
    pub fn write(&mut self, a: u32, v: u32) -> Result<(), &'static str> {
        if a & 3 != 0 {
            return Err("OTG_FS alignment");
        }
        let caps = self.instance.caps();
        match a {
            GOTGCTL => self.gotgctl = v & (BVALOEN | BVALOVAL),
            GOTGINT => (),
            GAHBCFG if v & DMAEN != 0 => return Err("OTG_FS GAHBCFG.DMAEN"),
            GAHBCFG => self.gahbcfg = v,
            GUSBCFG if v & FHMOD != 0 => return Err("OTG_FS GUSBCFG.FHMOD"),
            GUSBCFG if v & caps.phy == 0 => return Err("OTG_FS ULPI"),
            GUSBCFG => self.gusbcfg = v,
            GRSTCTL => {
                if v & CSRST != 0 {
                    self.reset_transfers();
                    self.gintsts = 0;
                    self.enumerating = false;
                }
                if v & RXFFLSH != 0 {
                    self.flush_rx();
                }
                if v & TXFFLSH != 0 {
                    let n = (v >> 6) & 31;
                    if n == 16 {
                        for f in &mut self.tx {
                            f.data.clear();
                        }
                    } else {
                        let i = self.index(n)?;
                        self.tx[i].data.clear();
                    }
                }
            }
            GINTSTS => self.gintsts &= !v,
            GINTMSK => self.gintmsk = v,
            GRXFSIZ if v <= caps.words => self.rx_size = v,
            GRXFSIZ => return Err("OTG_FS GRXFSIZ"),
            DIEPTXF0 | 0x104..=0x13c => {
                let i = if a == DIEPTXF0 {
                    0
                } else {
                    self.index((a - 0x100) / 4)?
                };
                if (v & 65535) + (v >> 16) > caps.words {
                    return Err("OTG_FS DIEPTXF");
                }
                self.tx[i].layout = v;
            }
            GCCFG => self.gccfg = v,
            DCFG if v & 3 != 3 => return Err("OTG_FS DCFG.DSPD (full speed only)"),
            DCFG => self.dcfg = v,
            DCTL if v & RWUSIG != 0 => return Err("OTG_FS DCTL.RWUSIG"),
            DCTL => {
                self.dctl = (self.dctl & (GINSTS | GONSTS)) | (v & SDIS);
                for (set, clear, flag) in [(SGINAK, CGINAK, GINSTS), (SGONAK, CGONAK, GONSTS)] {
                    if v & set != 0 {
                        self.dctl |= flag;
                    }
                    if v & clear != 0 {
                        self.dctl &= !flag;
                    }
                }
            }
            DIEPMSK => self.diepmsk = v,
            DOEPMSK => self.doepmsk = v,
            DAINTMSK => self.daintmsk = v,
            DIEPEMPMSK => self.diepempmsk = v,
            PCGCCTL => self.pcgcctl = v,
            0x900..=0xcff => {
                let i = self.index(((a - 0x900) & 511) / 32)?;
                let ep = if a < 0xb00 {
                    &mut self.input[i]
                } else {
                    &mut self.output[i]
                };
                match a & 31 {
                    0 => {
                        if v >> 18 & 3 == 1 {
                            return Err("OTG_FS isochronous endpoint");
                        }
                        ep.ctl = (ep.ctl & (NAKSTS | EPENA))
                            | (v & (EPENA | 0x3c00000 | STALL | 0xc0000 | USBAEP | 2047));
                        if v & SDATA0PID != 0 {
                            ep.pid = Pid::Data0;
                        }
                        if v & SNAK != 0 {
                            ep.ctl |= NAKSTS;
                        }
                        if v & CNAK != 0 {
                            ep.ctl &= !NAKSTS;
                            if a >= 0xb00 && ep.size != 0 {
                                ep.ctl |= EPENA;
                            }
                        }
                        if v & EPDIS != 0 {
                            ep.disable();
                            ep.int |= EPDISD;
                        }
                    }
                    8 => ep.int &= !v,
                    16 => ep.size = v,
                    20 => return Err("OTG_FS endpoint DMA"),
                    _ => return Err("OTG_FS endpoint register"),
                }
            }
            0x1000..=0xffff => {
                let i = self.index(a / 4096 - 1)?;
                let f = &mut self.tx[i];
                if f.free() == 0 {
                    return Err("OTG_FS TX FIFO full");
                }
                f.data.push_back(v);
            }
            0x400..=0x7ff | 0x100 => return Err("OTG_FS host"),
            _ => return Err("OTG_FS register"),
        }
        Ok(())
    }
}
