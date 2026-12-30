//! RM0433 §6.8. Supply acceptance and voltage scaling are independent
//! polling conditions. Both settle on the initiating write in virtual time.
use crate::{
    gpio::{GpioPort, PortId},
    sleep::PowerState,
};
use mimop_stm32_common::ip::merge;

const STOPF: u32 = 1 << 5;
const STANDBY_FLAGS: u32 = 7 << 6;
const WKUP_MASK: u32 = 0x0fff_3f3f;
// WKUP3 (PI8) and WKUP5 (PI11) exist on the die but are unbonded on LQFP144,
// so no external drive reaches them.
const PINS: [(PortId, usize); 6] = [
    (PortId::A, 0),
    (PortId::A, 2),
    (PortId::I, 8),
    (PortId::C, 13),
    (PortId::I, 11),
    (PortId::C, 1),
];

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Pwr {
    cr1: u32,
    cr2: u32,
    cr3: u32,
    cpucr: u32,
    wkupfr: u32,
    wkupepr: u32,
    previous: u32,
    d3cr: u32,
    latched: bool,
    pub(crate) oden: bool,
}

impl Default for Pwr {
    fn default() -> Self {
        Self {
            cr1: 0xf000_c000,
            cr2: 0,
            cr3: 0x46,
            cpucr: 0,
            wkupfr: 0,
            wkupepr: 0,
            previous: 0,
            d3cr: 0x4000,
            latched: false,
            oden: false,
        }
    }
}

impl Pwr {
    // RM0433 §6.8.4. Only POR reopens the supply selection latch.
    pub(crate) fn system_reset(&mut self, standby: bool) {
        *self = Self {
            cr3: self.cr3,
            cpucr: if standby { STANDBY_FLAGS } else { 0 },
            wkupfr: if standby { self.wkupfr } else { 0 },
            latched: self.latched,
            ..Self::default()
        };
    }

    /// RM0433 Rev 9 §6.8.6 p.310. VOSRDY settles within the ODEN write.
    /// RM0433 Rev 9 §§6.8.2, 6.8.6 pp.306, 310. ODEN leaves VOS at 11.
    pub fn vos(&self) -> usize {
        if self.oden {
            return 0;
        }
        4 - (self.d3cr >> 14) as usize
    }

    pub(crate) fn backup_writable(&self) -> bool {
        self.cr1 & (1 << 8) != 0
    }

    pub(crate) fn deep_mode(&self) -> Result<PowerState, &'static str> {
        match self.cpucr & 7 {
            0 if self.cpucr & (1 << 11) == 0 => Ok(PowerState::Stop),
            0 => Ok(PowerState::StopRunD3),
            7 if self.wakeup_pending() => Err("Standby with WKUPF pending"),
            7 => Ok(PowerState::Standby),
            _ => Err("mixed PWR_CPUCR.PDDS domain settings"),
        }
    }
    pub(crate) fn exit_stop(&mut self) {
        self.cpucr |= STOPF;
    }
    pub(crate) fn wakeup_pending(&self) -> bool {
        self.wkupfr != 0
    }
    pub(crate) fn sample_wakeup(&mut self, gpio: &[GpioPort; 11], arm: bool) {
        let enabled = self.wkupepr & 63;
        if enabled == 0 {
            return;
        }
        let mut levels = 0;
        for (i, (port, pin)) in PINS.into_iter().enumerate() {
            let pull_up = (self.wkupepr >> (16 + 2 * i)) & 3 == 1;
            if gpio[port as usize].external_inputs()[pin].unwrap_or(pull_up) {
                levels |= 1 << i;
            }
        }
        // Changing the pull or arming an already high pad is not an external edge.
        if !arm {
            self.wkupfr |= enabled & (levels ^ self.previous) & (levels ^ (self.wkupepr >> 8));
        }
        self.previous = levels;
    }

    pub fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0 => self.cr1,
            4 => {
                (self.d3cr & 0xc000)
                    | if self.latched && self.cr3 & 3 == 2 {
                        1 << 13
                    } else {
                        0
                    }
            }
            8 => self.cr2,
            12 => {
                self.cr3
                    | if self.cr3 & (3 << 24) != 0 {
                        1 << 26
                    } else {
                        0
                    }
            }
            16 => self.cpucr,
            24 => self.d3cr,
            0x20 => 0,
            0x24 => self.wkupfr,
            0x28 => self.wkupepr,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        match offset {
            0 => self.cr1 = merge(self.cr1, value, lanes, 0x7c3f1),
            8 => self.cr2 = merge(self.cr2, value, lanes, 0x11),
            12 => {
                let select = !self.latched && lanes & 0xff != 0;
                let mask = 0x0300_0300 | if select { 3 } else { 0 };
                self.cr3 = merge(self.cr3, value, lanes, mask);
                if !select {
                    return Ok(());
                }
                self.cr3 &= !4;
                self.latched = true;
                match self.cr3 & 3 {
                    2 => (),
                    1 => return Err("PWR_CR3.BYPASS external supply"),
                    _ => return Err("PWR_CR3 invalid LDOEN/BYPASS combination"),
                }
            }
            16 => {
                self.cpucr = merge(self.cpucr, value, lanes, 0x807);
                if value & lanes & (1 << 9) != 0 {
                    self.cpucr &= !(STOPF | STANDBY_FLAGS);
                }
            }
            0x20 => self.wkupfr &= !(value & lanes & 63),
            0x28 => self.wkupepr = merge(self.wkupepr, value, lanes, WKUP_MASK),
            24 if lanes & 0xc000 != 0 => {
                let scale = value & 0xc000;
                if scale == 0 {
                    return Err("PWR_D3CR.VOS reserved scale");
                }
                if self.oden && scale != 0xc000 {
                    return Err("PWR_D3CR.VOS requires VOS1 while SYSCFG_PWRCR.ODEN is set");
                }
                self.d3cr = scale | 0x2000;
            }
            _ => (),
        }
        Ok(())
    }
}
