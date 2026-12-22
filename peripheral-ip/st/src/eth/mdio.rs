use super::{Eth, reg::*};
use essiun_core::time::Tick;
use essiun_peripheral_ip::ethernet::Lan8742a;

impl Eth {
    pub(super) fn begin_mdio(&mut self, now: Tick, v: u32) -> Result<(), &'static str> {
        if !matches!(v & 12, 4 | 12) {
            return Err("ETH invalid Clause 22 command");
        }
        let divider = match (v >> 8) & 15 {
            0 => 42,
            1 => 62,
            2 => 16,
            3 => 26,
            4 => 102,
            5 => 124,
            6 | 7 => return Err("ETH reserved MDC divider"),
            n => 2 * n - 12,
        };
        // RM0433 §58.11.4 pp.2987–2989. BTB releases MB before the trailing clocks.
        let periods = if v & (1 << 27) != 0 { 33 } else { 64 };
        let trailing = if v & (1 << 26) == 0 { v >> 12 & 7 } else { 0 };
        self.mdio = Some(self.after(now, divider * (periods + trailing)));
        Ok(())
    }

    pub(super) fn finish_mdio(
        &mut self,
        now: Tick,
        phy: &mut Lan8742a,
    ) -> Result<(), &'static str> {
        self.mdio = None;
        let v = self.r[MACMDIOAR];
        self.r[MACMDIOAR] &= !1;
        let present = self.mdio_connected && (v >> 21 & 31) as u8 == phy.address();
        let reg = (v >> 16 & 31) as u8;
        if v & 8 != 0 {
            let data = if present { phy.read(reg, now) } else { 0xffff };
            self.r[MACMDIODR] = (self.r[MACMDIODR] & 0xffff0000) | u32::from(data);
        } else if present {
            phy.write(reg, self.r[MACMDIODR] as u16, now)?;
        }
        Ok(())
    }
}
