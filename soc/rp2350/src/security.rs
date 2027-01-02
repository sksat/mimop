//! RP2350 IDAU and SAU: which addresses are Secure, Non-secure callable or
//! Non-secure.

use mimop_cortex_m::v7m::security::SecureFaultCause;

const SFARVALID: u8 = 1 << 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Attribute {
    NonSecure,
    Nsc,
    Secure,
    Exempt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attribution {
    pub attribute: Attribute,
    pub iregion: u8,
    pub irvalid: bool,
    pub sregion: u8,
    pub srvalid: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sau {
    ctrl: u32,
    rnr: u8,
    rbar: [u32; 8],
    rlar: [u32; 8],
    sfsr: u8,
    sfar: u32,
    /// See [`Self::has_non_secure_code`].
    non_secure_code: bool,
}

impl Sau {
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0xDD0 => self.ctrl,
            0xDD4 => 8,
            0xDD8 => self.rnr as u32,
            0xDDC => self.rbar[self.rnr as usize],
            0xDE0 => self.rlar[self.rnr as usize],
            0xDE4 => self.sfsr as u32,
            0xDE8 => self.sfar,
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32) {
        match offset {
            0xDD0 => self.ctrl = value & 3,
            0xDD8 => self.rnr = (value & 7) as u8,
            0xDDC => self.rbar[self.rnr as usize] = value & !31,
            0xDE0 => self.rlar[self.rnr as usize] = value & !0x1c,
            0xDE4 => self.sfsr &= !(value as u8),
            0xDE8 => self.sfar = value,
            _ => {}
        }
        self.non_secure_code = self.finds_non_secure_code();
    }

    /// Record a SecureFault in SFSR and SFAR.
    pub(crate) fn latch(&mut self, cause: SecureFaultCause) {
        self.sfsr |= cause.sfsr();
        if let Some(address) = cause.address() {
            self.sfar = address;
            self.sfsr |= SFARVALID;
        }
    }

    /// Whether code can run in Non-secure memory: the SAU is on with a
    /// Non-secure region outside the boot ROM, or off with ALLNS.
    #[inline(always)]
    pub(crate) fn has_non_secure_code(&self) -> bool {
        self.non_secure_code
    }

    pub(crate) fn valid_saved_state(&self) -> bool {
        self.rnr < 8 && self.non_secure_code == self.finds_non_secure_code()
    }

    fn finds_non_secure_code(&self) -> bool {
        if self.ctrl & 1 == 0 {
            return self.ctrl & 2 != 0;
        }
        (0..8).any(|i| self.rlar[i] & 3 == 1 && (self.rlar[i] & !31) >= 0x1000_0000)
    }

    /// Whether code of the given state cannot run at `address`. An SG in
    /// Non-secure callable memory is an exception to this.
    pub(crate) fn refuses_fetch(&self, address: u32, non_secure: bool) -> bool {
        (self.attribute_for(address, true, non_secure).attribute == Attribute::NonSecure)
            != non_secure
    }

    /// Attribute of a data access, as Secure code sees it.
    pub fn attribute(&self, address: u32) -> Attribution {
        self.attribute_for(address, false, false)
    }

    /// Armv8-M SecurityCheck for an access by the core in the given state.
    pub fn attribute_for(&self, address: u32, fetch: bool, non_secure: bool) -> Attribution {
        if fetch && address >> 28 == 0xF {
            return Attribution {
                attribute: Attribute::Secure,
                iregion: 0,
                irvalid: false,
                sregion: 0,
                srvalid: false,
            };
        }
        let (ida, iregion, irvalid) = if fetch {
            idau_fetch(address)
        } else {
            idau(address)
        };
        // The architecture exempts the PPB and fixes the instruction side of
        // the system space whatever the SAU says.
        let system = address >> 28 == 0xE;
        let exempt = if fetch {
            system
        } else {
            matches!(
                address,
                0xE000_0000..=0xE000_3FFF
                    | 0xE000_5000..=0xE000_5FFF
                    | 0xE000_E000..=0xE000_EFFF
                    | 0xE002_E000..=0xE002_EFFF
                    | 0xE004_0000..=0xE004_1FFF
                    | 0xE00F_F000..=0xE00F_FFFF
            )
        };
        // An Exempt address takes the current security state and reports no
        // region; pico-sdk relies on it (`tt` of address 0 reports S = 1).
        if ida == Attribute::Exempt || exempt {
            return Attribution {
                attribute: if non_secure {
                    Attribute::NonSecure
                } else {
                    Attribute::Secure
                },
                iregion: 0,
                irvalid: false,
                sregion: 0,
                srvalid: false,
            };
        }
        let mut result = if self.ctrl & 1 == 0 {
            if self.ctrl & 2 != 0 {
                Attribute::NonSecure
            } else {
                Attribute::Secure
            }
        } else {
            Attribute::Secure
        };
        let mut sregion = 0;
        let mut srvalid = false;
        if self.ctrl & 1 != 0 {
            for i in 0..8 {
                let rbar = self.rbar[i];
                let rlar = self.rlar[i];
                if rlar & 1 != 0 && address >= rbar & !31 && address <= (rlar & !31) | 31 {
                    if srvalid {
                        result = Attribute::Secure;
                        srvalid = false;
                        break;
                    }
                    sregion = i as u8;
                    srvalid = true;
                    result = if rlar & 2 != 0 {
                        Attribute::Nsc
                    } else {
                        Attribute::NonSecure
                    };
                }
            }
        }
        result = match ida {
            Attribute::Exempt => result,
            Attribute::Secure => Attribute::Secure,
            Attribute::Nsc if result == Attribute::NonSecure => Attribute::Nsc,
            _ => result,
        };
        Attribution {
            attribute: result,
            iregion,
            irvalid,
            sregion,
            srvalid,
        }
    }
}

/// The instruction side of the IDAU.
fn idau_fetch(address: u32) -> (Attribute, u8, bool) {
    if is_nsboot_target(address) {
        (Attribute::NonSecure, 1, true)
    } else {
        idau(address)
    }
}

/// Table 943, RP2350 datasheet §10.2.2. Region 1 is instruction-side only.
pub fn idau(address: u32) -> (Attribute, u8, bool) {
    let a = if address <= 0x0fff_ffff {
        address & 0x7fff
    } else {
        address
    };
    match a {
        0x0000_0000..=0x0000_42ff => (Attribute::Exempt, 0, true),
        0x0000_4300..=0x0000_7dff => (Attribute::Exempt, 0, true),
        0x0000_7e00..=0x0000_7fff => (Attribute::Nsc, 2, true),
        0x1000_0000..=0x1fff_ffff => (Attribute::NonSecure, 3, true),
        0x2000_0000..=0x2008_1fff => (Attribute::NonSecure, 4, true),
        0x4000_0000..=0x4fff_ffff => (Attribute::Exempt, 5, true),
        0x5000_0000..=0x5fff_ffff => (Attribute::Exempt, 6, true),
        0xd000_0000..=0xdfff_ffff => (Attribute::Exempt, 7, true),
        _ => (Attribute::NonSecure, 0, false),
    }
}

/// The instruction-side IDAU decodes this part of the mirrored boot ROM as
/// the USB/RISC-V boot region (RP2350 datasheet §10.2.2, Table 943).
pub fn is_nsboot_target(target: u32) -> bool {
    target <= 0x0fff_ffff && (0x4300..=0x7dff).contains(&(target & 0x7fff))
}

pub fn tt_security(a: Attribution) -> u32 {
    ((a.iregion as u32) << 24)
        | (u32::from(a.irvalid) << 23)
        | (u32::from(a.attribute != Attribute::NonSecure) << 22)
        | (u32::from(a.srvalid) << 17)
        | ((a.sregion as u32) << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nsboot_target_mirrors_do_not_include_xip() {
        assert!(is_nsboot_target(0x4300));
        assert!(is_nsboot_target(0x17dff));
        assert!(!is_nsboot_target(0x42ff));
        assert!(!is_nsboot_target(0x7e00));
        assert!(!is_nsboot_target(0x1000_4300));
    }

    #[test]
    fn sau_registers_and_overlap() {
        let mut sau = Sau::default();
        assert_eq!(sau.read(0xDD4), 8);
        sau.write(0xDD8, 7);
        sau.write(0xDDC, 0x4787);
        sau.write(0xDE0, 0x7fe3);
        assert_eq!(sau.read(0xDDC), 0x4780);
        assert_eq!(sau.read(0xDE0), 0x7fe3);
        sau.write(0xDD0, 1);
        assert_eq!(sau.attribute(0x7fe1).attribute, Attribute::Nsc);
        assert_eq!(sau.attribute(0x7fe1).sregion, 7);
        sau.write(0xDD8, 6);
        sau.write(0xDDC, 0x7e00);
        sau.write(0xDE0, 0x7fe1);
        assert_eq!(sau.attribute(0x7fe1).attribute, Attribute::Secure);
        sau.sfsr = 0xc3;
        sau.write(0xDE4, 0x81);
        assert_eq!(sau.read(0xDE4), 0x42);
        sau.write(0xDE8, 0x2000_1234);
        assert_eq!(sau.read(0xDE8), 0x2000_1234);
    }

    #[test]
    fn idau_table_and_mirror() {
        assert_eq!(idau(0x7fe1), (Attribute::Nsc, 2, true));
        assert_eq!(idau(0x17fe1), idau(0x7fe1));
        assert_eq!(idau(0x7000), (Attribute::Exempt, 0, true));
        assert_eq!(idau(0x1000_0000), (Attribute::NonSecure, 3, true));
        assert_eq!(idau(0x2008_1fff), (Attribute::NonSecure, 4, true));
        assert_eq!(idau(0x4000_0000), (Attribute::Exempt, 5, true));
        assert_eq!(idau(0xe000_ed00), (Attribute::NonSecure, 0, false));
    }

    #[test]
    fn attribution_combines_sau_and_idau() {
        let mut sau = Sau::default();
        assert_eq!(sau.attribute(0x1000_0000).attribute, Attribute::Secure);
        sau.write(0xDD0, 2);
        assert_eq!(sau.attribute(0x1000_0000).attribute, Attribute::NonSecure);
        sau.write(0xDD0, 1);
        sau.write(0xDD8, 0);
        sau.write(0xDDC, 0x1000_0000);
        sau.write(0xDE0, 0x1fff_ffe1);
        assert_eq!(sau.attribute(0x1000_0000).attribute, Attribute::NonSecure);
        assert_eq!(sau.attribute(0x1000_0000).sregion, 0);
        assert_eq!(sau.attribute(0x2000_0000).attribute, Attribute::Secure);
        assert_eq!(sau.attribute(0x4000_0000).attribute, Attribute::Secure);
        assert_eq!(sau.attribute(0xe000_ed00).attribute, Attribute::Secure);
        sau.write(0xDD8, 1);
        sau.write(0xDDC, 0x2000_0000);
        sau.write(0xDE0, 0x2000_ffe3);
        assert_eq!(sau.attribute(0x2000_0000).attribute, Attribute::Nsc);
        sau.write(0xDD8, 2);
        sau.write(0xDDC, 0x7e00);
        sau.write(0xDE0, 0x7fe1);
        assert_eq!(sau.attribute(0x7e00).attribute, Attribute::Nsc);
        assert_eq!(sau.attribute(0x7e00).iregion, 2);
    }

    #[test]
    fn tt_fields_cover_default_map_and_unprivileged_query() {
        let mut sau = Sau::default();
        sau.write(0xDD0, 1);
        let mpu = crate::mpu::Mpu::new();
        for (address, iregion, irvalid) in [
            (0x1000_0000, 3, true),
            (0x2000_0000, 4, true),
            (0x4000_0000, 0, false),
            (0xe000_ed00, 0, false),
        ] {
            let a = sau.attribute(address);
            assert_eq!(a.iregion, iregion);
            assert_eq!(a.irvalid, irvalid);
            assert_eq!(mpu.tt_permissions(address, true), 3 << 18);
        }
        assert_eq!(mpu.tt_permissions(0xe000_ed00, false), 0);
        assert_eq!(mpu.tt_permissions(0x2000_0000, false), 3 << 18);
    }

    #[test]
    fn exempt_addresses_take_the_secure_state_under_a_non_secure_sau_region() {
        let mut sau = Sau::default();
        sau.write(0xDD0, 1);
        sau.write(0xDD8, 7);
        sau.write(0xDDC, 0);
        sau.write(0xDE0, 0x7fe1);
        let a = sau.attribute(0);
        assert_eq!(a.attribute, Attribute::Secure);
        assert!(!a.srvalid && !a.irvalid);
        assert_eq!(tt_security(a), 1 << 22);
        assert_eq!(sau.attribute(0x5000_0000).attribute, Attribute::Secure);
    }

    #[test]
    fn a4_tt_words_before_and_after_secure_mpu() {
        let mut sau = Sau::default();
        sau.write(0xDD0, 1);
        sau.write(0xDD8, 7);
        sau.write(0xDDC, 0x4787);
        sau.write(0xDE0, 0x7fe1);
        let a = sau.attribute(0x7fe1);
        assert_eq!(tt_security(a) | (3 << 18), 0x02ce_0700);
        let mut mpu = crate::mpu::Mpu::new();
        mpu.write(crate::mpu::reg::CTRL, 5);
        mpu.write(crate::mpu::reg::RNR, 3);
        mpu.write(crate::mpu::reg::RBAR, 0x4785);
        mpu.write(crate::mpu::reg::RLAR, 0x7fd1);
        assert_eq!(mpu.tt_region(0x7fd1), Some(3));
        assert_eq!(
            tt_security(sau.attribute(0x7fd1)) | (1 << 16) | 3 | mpu.tt_permissions(0x7fd1, true),
            0x02c7_0703
        );
    }
}
