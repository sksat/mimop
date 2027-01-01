use super::*;
pub(super) const ADC: u32 = 0x40007000;
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Signal {
    pub due: Option<u64>,
    pub events: crate::ip::Events,
    pulses: u32,
}
impl Signal {
    pub fn valid(&self, mask: u32) -> bool {
        self.pulses == 0 && (self.events.flags | self.events.enabled) & !mask == 0
    }
    pub fn raise(&mut self, bits: u32) {
        self.pulses |= bits;
        self.events.flags |= bits;
    }
    fn access(&mut self, o: u32, w: Option<u32>, mask: u32) -> Option<u32> {
        let w = if o == 0x308 && w == Some(!0) {
            Some(mask)
        } else {
            w
        };
        if o == 0x300 && mask != 1 {
            if w.is_some_and(|v| v & !mask != 0) {
                return None;
            }
            return register(&mut self.events.enabled, w, !0);
        }
        if matches!(o, 0x304 | 0x308) && w.is_some_and(|v| v & !mask != 0) {
            return None;
        }
        self.events.access(
            o,
            crate::ip::index(o, 0x100, 32)
                .map(|i| i as u32)
                .filter(|i| mask & (1 << i) != 0),
            w,
        )
    }
}
fn layout(base: u32) -> Option<(usize, u32, u32)> {
    match base {
        0x40014000..=0x40019000 => {
            Some((17 + ((base - 0x40014000) >> 12) as usize, 0xffff, 0xffff))
        }
        I2S => Some((26, 3, 38)),
        NFCT => Some((31, 0x68f, nfct::MASK)),
        PDM => Some((30, 3, 7)),
        QSPI => Some((29, 31, 1)),
        RADIO => Some((28, 0x1fff, radio::MASK)),
        CRYPTO => Some((27, 15, 7)),
        ECB => Some((25, 3, 3)),
        COMP => Some((24, 7, 15)),
        QDEC => Some((23, 31, 31)),
        ADC => Some((6, 15, 0x3fffff)),
        TEMP => Some((13, 3, 1)),
        RNG => Some((12, 3, 1)),
        WDT => Some((11, 1, 1)),
        _ if PWM.contains(&base) => Some((7 + PWM.iter().position(|&b| b == base)?, 30, 254)),
        _ => None,
    }
}
pub(super) fn endpoint(base: u32, o: u32, task: bool) -> bool {
    let Some((_, tasks, events)) = layout(base) else {
        return false;
    };
    let (offset, mask) = if task { (0, tasks) } else { (0x100, events) };
    crate::ip::index(o, offset, 32).is_some_and(|bit| mask & (1 << bit) != 0)
}
impl Bus {
    pub(super) fn signal(&mut self, i: usize) -> &mut Signal {
        match i {
            6 => &mut self.adc.signal,
            13 => &mut self.temp.signal,
            12 => &mut self.rng.signal,
            11 => &mut self.wdt.signal,
            7..=10 => &mut self.pwm[i - 7].signal,
            17..=22 => &mut self.egu[i - 17],
            23 => &mut self.qdec.signal,
            24 => &mut self.comp.signal,
            25 => &mut self.ecb.signal,
            26 => &mut self.i2s.signal,
            27 => &mut self.crypto.signal,
            28 => &mut self.radio.signal,
            29 => &mut self.qspi.signal,
            30 => &mut self.pdm.signal,
            31 => &mut self.nfct.signal,
            _ => unreachable!(),
        }
    }
    pub(super) fn finish_device(&mut self, i: usize, base: u32) {
        let pulses = std::mem::take(&mut self.signal(i).pulses);
        events::emit(&mut self.events, base + 0x100, pulses);
        self.irq_dirty |= 1 << i;
        if matches!(i, 23 | 29 | 30) {
            self.resolve();
        }
        if (7..=10).contains(&i) {
            self.pwm_pads();
        }
        self.schedule()
    }
    pub(super) fn device(&mut self, base: u32, o: u32, w: Option<u32>) -> Option<u32> {
        let (i, _, mask) = layout(base)?;
        if matches!(base, ECB | CRYPTO | RADIO) && o == 0x300 {
            return None;
        }
        if w == Some(1) && o == 0 && matches!(base, ADC | COMP) && self.adc.uses(self.comp.pins()) {
            self.failure = Some("SAADC and comparator share an analog input".into());
            return None;
        }
        if base == QSPI && o == 0x300 {
            let result = register(&mut self.qspi.signal.events.enabled, w, 1);
            self.irq_dirty |= 1 << 29;
            return result;
        }
        let result = if (0x100..0x180).contains(&o) || matches!(o, 0x300 | 0x304 | 0x308) {
            self.signal(i).access(o, w, mask)
        } else {
            match base {
                0x40014000..=0x40019000 if o < 64 => {
                    if w == Some(1) {
                        self.signal(i).raise(1 << (o / 4));
                    }
                    Some(0)
                }
                I2S => {
                    let result = self
                        .i2s
                        .access(self.now, &self.power.dma(&mut self.ram), o, w);
                    if w.is_some() {
                        self.resolve()
                    }
                    result
                }
                NFCT => self
                    .nfct
                    .access(self.now, &self.power.dma(&mut self.ram), o, w),
                PDM => self.pdm.access(self.now, o, w),
                QSPI => self.qspi.access(self.now, o, w),
                RADIO => {
                    self.radio
                        .access(self.now, &self.power.dma(&mut self.ram), &self.crypto, o, w)
                }
                CRYPTO => {
                    self.crypto
                        .access(self.now, &self.power.dma(&mut self.ram), &self.radio, o, w)
                }
                ECB => self
                    .ecb
                    .access(self.now, &self.power.dma(&mut self.ram), o, w),
                COMP => self.comp.access(self.now, o, w),
                QDEC => self.qdec.access(self.now, self.pads, o, w),
                ADC => self.adc.access(self.now, o, w),
                TEMP => self.temp.access(self.now, o, w),
                RNG => self.rng.access(self.now, o, w),
                WDT => self.wdt.access(self.now, o, w),
                _ if PWM.contains(&base) => {
                    self.pwm[i - 7].access(self.now, &self.power.dma(&mut self.ram), o, w)
                }
                _ => None,
            }
        };
        if result.is_none() {
            let reason = match (base, o) {
                (ADC, 0) => "START state, channel combination or EasyDMA range",
                (ADC, 4) => "SAMPLE before START or during conversion",
                (ADC, 0x510..=0x58c) => {
                    "channel selection, resistor, acquisition time or active configuration"
                }
                (ADC, 0x5f8) => "SAMPLERATE mode or timer interval",
                (WDT, 0x600..=0x61c) => "reload key or disabled request",
                (WDT, 0x504..=0x50c) => "locked configuration or reserved bits",
                (TEMP, 0x520..=0x570) => "calibration coefficient",
                (_, 0x504) if PWM.contains(&base) && w == Some(0) => {
                    "MODE change while counting down (PS table 72)"
                }
                (_, 0x50c) if PWM.contains(&base) && w.is_some_and(|v| v <= 7) => {
                    "PRESCALER change between counter ticks (PS table 72)"
                }
                (_, 0x504 | 0x50c) if PWM.contains(&base) => {
                    "MODE or PRESCALER value or transition phase"
                }
                (_, 8 | 12) if PWM.contains(&base) => "SEQSTART state, countertop or EasyDMA range",
                (_, 0x560..=0x56c) if PWM.contains(&base) => "PSEL output pin",
                _ => "register, access direction or value",
            };
            self.failure = Some(format!(
                "unsupported {} {reason} at {:#010x} ({w:?})",
                name(base),
                base + o
            ));
        }
        if w.is_some() {
            self.finish_device(i, base)
        }
        result
    }
    pub(super) fn devices_advance(&mut self, now: u64) {
        if self.i2s.signal.due == Some(now) {
            if self
                .i2s
                .advance(now, self.pads, &mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("I2S EasyDMA range".into());
            }
            self.resolve();
            self.finish_device(26, I2S);
        }
        if self.nfct.signal.due == Some(now) {
            if self
                .nfct
                .advance(now, &mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("NFCT unsupported frame or invalid EasyDMA".into());
            }
            self.finish_device(31, NFCT);
        }
        if self.pdm.signal.due == Some(now) {
            if self
                .pdm
                .advance(now, self.pads, &mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("PDM invalid sample buffer".into());
            }
            self.finish_device(30, PDM);
        }
        if self.qspi.edge == Some(now) {
            self.qspi.advance_edge(now);
            self.resolve();
            self.schedule();
        }
        if self.qspi.erase_due() == Some(now) {
            self.finish_erase()
        }
        if self.qspi.signal.due == Some(now) {
            if self
                .qspi
                .finish(&mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("QSPI invalid transfer or unsupported flash command".into());
            }
            self.irq_dirty |= 1 << 15;
            self.finish_device(29, QSPI);
        }
        if self.radio.signal.due == Some(now) {
            if self
                .radio
                .advance(now, &mut self.power.dma(&mut self.ram), &self.crypto)
                .is_none()
            {
                self.failure =
                    Some("RADIO unsupported packet configuration, state or DMA range".into());
            }
            self.finish_device(28, RADIO);
        }
        if self.crypto.signal.due == Some(now) {
            if self
                .crypto
                .finish(now, &mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("CCM invalid packet or EasyDMA".into());
            }
            self.finish_device(27, CRYPTO);
        }
        if self.ecb.signal.due == Some(now) {
            if self
                .ecb
                .finish(&mut self.power.dma(&mut self.ram))
                .is_none()
            {
                self.failure = Some("ECB invalid EasyDMA".into());
            }
            self.finish_device(25, ECB);
        }
        if self.comp.signal.due == Some(now) {
            self.comp.startup(&self.analog, self.supply.0.into());
            self.finish_device(24, COMP);
        }
        if self.qdec.signal.due == Some(now) {
            self.qdec.advance(now, self.pads);
            self.finish_device(23, QDEC);
        }
        if self.temp.signal.due == Some(now) {
            self.temp.advance(self.temperature);
            self.finish_device(13, TEMP);
        }
        if self.rng.signal.due == Some(now) {
            self.rng.advance(now);
            self.finish_device(12, RNG);
        }
        if self.wdt.signal.due == Some(now) {
            if self.wdt.advance(now) {
                self.irq_dirty |= 1 << 14;
            }
            self.finish_device(11, WDT);
        }
        for (j, base) in PWM.into_iter().enumerate() {
            let p = &mut self.pwm[j];
            if p.signal.due == Some(now) {
                if p.advance(now, &self.power.dma(&mut self.ram)).is_none() {
                    p.signal.due = None;
                    self.failure = Some(format!(
                        "PWM{j} invalid sequence or EasyDMA at {:#010x}",
                        base + 0x520
                    ));
                }
                self.finish_device(7 + j, base);
            }
        }
        if self.adc.signal.due == Some(now) {
            if self
                .adc
                .advance(
                    now,
                    self.supply,
                    &self.analog,
                    &mut self.power.dma(&mut self.ram),
                )
                .is_none()
            {
                self.failure = Some("SAADC invalid conversion or EasyDMA at 0x4000762c".into())
            }
            self.finish_device(6, ADC);
        }
    }
}

use crate::usbd::Device;
use mimop::usb::link::{Controller, Link};
pub(super) const USBD: u32 = 0x40027000;
impl Controller for Bus {
    type Device = Device;
    fn link(&self) -> &Link<Device> {
        &self.usb
    }
    fn link_mut(&mut self) -> &mut Link<Device> {
        &mut self.usb
    }
    fn change_cable(&mut self, plugged: bool) {
        if self.usb.cable != plugged {
            if plugged {
                self.vbus_rise()
            }
            if !plugged {
                self.usb.device.cancel_drive();
                self.usb.device.suspended = None;
            }
            self.usb.cable = plugged;
            self.clock.vbus = u32::from(plugged);
            self.clock.ready = plugged.then(|| self.now.saturating_add(640));
            self.power_event(if plugged { 7 } else { 8 });
            self.propagate();
        }
    }
    fn schedule_usb(&mut self) {
        self.usb.device.powered = self.usb.wired && self.clock.vbus == 3 && self.clock.active[0];
        if self.usb.device.suspended.is_some() || (self.usb.cable && self.usb.device.low) {
            self.usb.due = None;
        } else {
            self.usb.schedule(Tick(self.now), 64_000_000);
        }

        self.usb_due = [
            self.clock.ready,
            self.clock.due[0],
            self.usb.device.dma_due,
            self.usb.device.line_due,
            self.usb.due.map(|t| t.0),
        ]
        .into_iter()
        .flatten()
        .min();
        self.schedule()
    }
}
impl Bus {
    pub(super) fn power_event(&mut self, bit: u32) {
        self.clock.events.flags |= 1 << bit;
        self.events.push(CLOCK_POWER + 0x100 + 4 * bit);
    }
    pub(crate) fn usb_event(&mut self) {
        self.emit_usb();
        self.propagate()
    }
    fn emit_usb(&mut self) {
        events::emit(
            &mut self.events,
            USBD + 0x100,
            std::mem::take(&mut self.usb.device.pulses),
        );
        self.irq_dirty |= 1 << 16;
        self.schedule_usb();
    }
    pub fn inherit_usb(&mut self, old: &mut Self) {
        self.usb.inherit(&mut old.usb);
        if std::mem::take(&mut self.usb.cable) {
            self.change_cable(true);
            self.schedule_usb()
        }
    }
    pub(super) fn usbd(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        let r = self.usb.device.access(self.now, o, w);
        if r.is_none() {
            let name = match o {
                4..=0x20 => "STARTEPIN EasyDMA pointer, length or ownership",
                0x28..=0x44 => "STARTEPOUT EasyDMA pointer, SIZE/MAXCNT or ownership",
                0x24 | 0x48 | 0x51c | 0x530 => "isochronous transfer",
                0x58 | 0x5c | 0x508 => "remote wakeup",
                0x600..=0x7a8 => "EasyDMA PTR, MAXCNT or AMOUNT",
                _ => "register or value",
            };
            self.failure = Some(format!(
                "unsupported USBD {name} at {:#010x} ({w:?})",
                USBD + o
            ));
        } else if w.is_some() {
            self.emit_usb()
        }
        r
    }
    pub(super) fn advance_usb(&mut self, now: u64) {
        self.usb.device.advance_line(now);
        if self.clock.ready == Some(now) {
            self.clock.ready = None;
            self.clock.vbus = 3;
            self.power_event(9);
        }
        if self.usb.device.dma_due == Some(now)
            && self
                .usb
                .device
                .complete(&mut self.power.dma(&mut self.ram))
                .is_none()
        {
            self.failure = Some("invalid USBD EasyDMA completion".into())
        }
        if self.usb.due == Some(Tick(now)) {
            self.usb.step()
        }
        if let Err(task) = self.usb.device.apply_shortcuts(now) {
            self.failure = Some(format!(
                "USBD SHORTS {task}: invalid EasyDMA buffer or ownership"
            ));
        }
        self.emit_usb();
    }
}
