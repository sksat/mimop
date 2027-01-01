pub(super) const GATE: u32 = 1 << 17;
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Pd {
    pub(super) reset: bool,
    pub(super) mv: [u32; 2],
    pub(super) ports: [u8; 2],
}

impl Pd {
    fn port(&self, i: usize) -> u32 {
        let cfg = self.ports[i];
        let threshold = [0, 0, 220, 430, 550, 660, 960, 1230][usize::from(cfg >> 5)];
        u32::from(cfg) | 2 | u32::from(self.mv[i] >= threshold)
    }
    pub(super) fn access(&mut self, offset: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        let (first, count) = match (offset, n) {
            (12, 4) => (0, 2),
            (12, 2) => (0, 1),
            (14, 2) => (1, 1),
            _ => return Err(format!("unsupported USBPD offset {offset:#x}/{n}")),
        };
        if let Some(v) = w {
            let mut ports = self.ports;
            for j in 0..count {
                let cfg = (v >> (j * 16)) & 0xffff;
                if cfg & !0xff != 0 || cfg >> 5 == 1 {
                    return Err(format!("reserved USBPD CC configuration {cfg:#x}"));
                }
                ports[first + j] = cfg as u8 & !3;
            }
            self.ports = ports;
        }
        Ok(if count == 2 {
            self.port(0) | (self.port(1) << 16)
        } else {
            self.port(first)
        })
    }
}
impl crate::System {
    /// Supply the resolved CC1 or CC2 voltage at the comparator.
    pub fn set_cc_mv(&mut self, cc: u8, mv: u32) -> Result<(), String> {
        let i = usize::from(cc.wrapping_sub(1));
        *self.bus.pd.mv.get_mut(i).ok_or("expected CC1 or CC2")? = mv;
        Ok(())
    }
    /// Selected source current for an external Type-C termination model.
    pub fn cc_pullup_ua(&self, cc: u8) -> Option<u16> {
        let cfg = *self.bus.pd.ports.get(usize::from(cc.wrapping_sub(1)))?;
        Some([0, 330, 180, 80][usize::from(cfg >> 2 & 3)])
    }
    pub fn cc_low_voltage_drive(&self, cc: u8) -> Option<bool> {
        self.bus
            .pd
            .ports
            .get(usize::from(cc.wrapping_sub(1)))
            .map(|v| v & 16 != 0)
    }
}
