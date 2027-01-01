//! System peripherals shared by firmware and the boot ROM.
use super::{
    accessctrl::Accessctrl, glitch::Glitch, otp::Otp, powman::Powman, rosc::Rosc, sha256::Sha256,
    trng::Trng,
};
use mimop_rp_common::write_kind::WriteKind;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PendingRomAction {
    pub psm_reset: u32,
    pub proc1_hold: bool,
    pub proc1_release: bool,
    pub sysresetreq: bool,
    pub glitch_reset: bool,
    pub systick_sync: bool,
    pub halt_reason: Option<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TraceCapture {
    enabled: bool,
    overflow: bool,
    words: std::collections::VecDeque<u32>,
}
impl TraceCapture {
    fn status(&self) -> u32 {
        u32::from(!self.enabled) | u32::from(self.overflow) << 1
    }
    pub fn dreq(&self) -> bool {
        !self.words.is_empty()
    }
    pub fn sample(&mut self, ctl: bool, data: u32) {
        if !self.enabled || ctl && data & 3 != 0 {
            return;
        }
        if self.words.len() >= 8 {
            self.overflow = true
        } else {
            self.words.push_back(data)
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RomMmio {
    pub rom_boot: bool,
    pub bootsel: bool,
    #[serde(skip)]
    pending_action: PendingRomAction,
    pub accessctrl: Accessctrl,
    pub trace: TraceCapture,
    pub powman: Powman,
    pub trng: Trng,
    pub sha: Sha256,
    pub otp: Otp,
    pub rosc: Rosc,
    pub glitch: Glitch,
}
impl RomMmio {
    pub(crate) fn schedule_halt(&mut self, reason: &'static str) {
        self.pending_action.halt_reason = Some(reason);
    }
    pub fn schedule_psm_reset(&mut self, mask: u32) {
        self.pending_action.psm_reset |= mask;
    }
    pub fn schedule_proc1_transition(&mut self, held: bool) {
        if held {
            self.pending_action.proc1_hold = true;
        } else {
            self.pending_action.proc1_release = true;
        }
    }

    pub fn schedule_sysresetreq(&mut self) {
        self.pending_action.sysresetreq = true;
    }

    /// The tick generators of SysTick changed.
    pub(crate) fn schedule_systick_sync(&mut self) {
        self.pending_action.systick_sync = true;
    }

    pub(crate) fn systick_synced(&mut self) {
        self.pending_action.systick_sync = false;
    }

    pub fn take_pending_action(&mut self) -> PendingRomAction {
        std::mem::take(&mut self.pending_action)
    }

    pub fn has_pending_action(&self) -> bool {
        self.pending_action != PendingRomAction::default()
    }

    // §§7.4.1, 8.3: ROSC is stable before either processor starts. Unsigned
    // images keep ACCESSCTRL defaults (§10.6), blank OTP (§13), disarmed
    // glitch detection (§10.9) and reset TRNG/SHA state (§§12.12–13).
    pub fn image_handoff(&mut self) {
        // Match STATE and BOOTDIS observed at unsigned Arm entry (§§5.2.2, 6.4).
        self.powman.image_handoff();
    }

    pub fn reset_peripherals(&mut self, asserted: u32) {
        if asserted & (1 << 25) != 0 {
            self.trng = Default::default();
        }
        if asserted & (1 << 17) != 0 {
            self.sha = Default::default();
        }
    }

    pub fn start_rom_boot(&mut self) {
        let bootsel = self.bootsel;
        *self = Self {
            rom_boot: true,
            bootsel,
            ..Self::default()
        };
    }
    pub fn contains(addr: u32) -> bool {
        if (0x4013_0000..0x4014_0000).contains(&addr) {
            return true;
        }
        let off = addr & 0xfff;
        if off & 3 != 0 {
            return false;
        }
        // Only SDK-defined register words are routed. Reserved words use the
        // normal unmapped-bus fault in strict mode or the lenient MMIO policy.
        match addr & !0xfff {
            0x5070_0000 => off <= 4,
            0x4006_0000 => off <= 0xe8,
            0x4010_0000 => off <= 0xec,
            0x400f_0000 => {
                (0x100..=0x138).contains(&off)
                    || matches!(off, 0x140 | 0x1b4..=0x1c0 | 0x1e0..=0x1e8)
            }
            0x400f_8000 => off <= 0x24,
            0x4012_0000 => off <= 0x12c || (0x134..=0x170).contains(&off),
            0x400e_8000 => off <= 0x24,
            0x4015_8000 => off <= 0x14,
            _ => false,
        }
    }
    pub fn read(&mut self, addr: u32) -> u32 {
        if (0x4013_0000..0x4014_0000).contains(&addr) {
            return self.otp.read_data(addr);
        }
        let off = addr & 0xfff;
        match addr & !0xfff {
            0x5070_0000 if off == 0 => self.trace.status(),
            0x5070_0000 => self.trace.words.pop_front().unwrap_or_default(),
            0x4006_0000 => self.accessctrl.read(off),
            0x4010_0000 => self.powman.read(off),
            0x400f_8000 => self.sha.read(off),
            0x4012_0000 => self.otp.read(off),
            0x400e_8000 => self.rosc.read(off),
            0x4015_8000 => self.glitch.read(off),
            _ => unreachable!(),
        }
    }
    pub fn write(&mut self, addr: u32, value: u32, kind: WriteKind) {
        if (0x4013_0000..0x4014_0000).contains(&addr) {
            self.pending_action.halt_reason = Some("OTP programming is not modelled");
            return;
        }
        let off = addr & 0xfff;
        match addr & !0xfff {
            0x5070_0000 if off == 0 => {
                let v = kind.apply(self.trace.status(), value);
                self.trace.enabled = v & 1 == 0;
                if !self.trace.enabled {
                    self.trace.words.clear()
                }
                if v & 2 != 0 {
                    self.trace.overflow = false
                }
            }
            0x5070_0000 => eprintln!("warning: write to read-only TRACE_CAPTURE_FIFO"),
            0x4006_0000 => self.accessctrl.write(off, value, kind),
            0x4010_0000 => self.powman.write(off, value, kind),
            0x400f_8000 => {
                let data = if kind == WriteKind::Normal || off == 4 {
                    value
                } else {
                    kind.apply(self.sha.read(off), value)
                };
                self.sha.write(off, data);
            }
            0x4012_0000 => {
                if self.otp.write(off, value, kind) {
                    self.pending_action.halt_reason = Some("OTP programming is not modelled");
                }
            }
            0x400e_8000 => self.rosc.write(off, value, kind),
            0x4015_8000 => {
                self.glitch.write(off, value, kind);
                if off == 0x14 && value & 0xf != 0 && self.glitch.armed(self.otp.read(0x148)) {
                    self.pending_action.glitch_reset = true;
                }
            }
            _ => unreachable!(),
        }
    }
}
impl mimop::state::RestoreState for RomMmio {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        self.powman.validate_restored()
    }
    fn rebuild_caches(&mut self) {
        self.pending_action = PendingRomAction::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otp_halts_and_armed_glitch_requests_reset() {
        let mut mmio = RomMmio::default();
        mmio.write(0x4012_0100, 0x6000_0000, WriteKind::Normal);
        assert_eq!(
            mmio.take_pending_action().halt_reason,
            Some("OTP programming is not modelled")
        );
        mmio.write(0x4013_0000, 1, WriteKind::Normal);
        assert_eq!(
            mmio.take_pending_action().halt_reason,
            Some("OTP programming is not modelled")
        );
        mmio.write(0x4015_8000, 0, WriteKind::Normal);
        mmio.write(0x4015_8014, 0b1000, WriteKind::Normal);
        assert_eq!(mmio.glitch.read(0x10), 0b1000);
        assert!(mmio.take_pending_action().glitch_reset);
    }
}
