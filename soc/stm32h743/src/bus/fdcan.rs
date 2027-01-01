//! RM0433 §56.3: the connections of FDCAN1, FDCAN2 and the clock calibration unit.
use super::*;
use crate::rcc::registers::APB1HENR;
use mimop_stm32_common::ip::fdcan::{Fdcan, PULSE_CYCLE, PULSE_MARK, PULSE_TRIGGER, Supply};
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (APB1HENR, 8);
/// FDCAN1_IT0, FDCAN1_IT1, FDCAN2_IT0, FDCAN2_IT1 and FDCAN_CAL.
pub(crate) const IRQS: [usize; 5] = [19, 21, 20, 22, 63];
const AF: u32 = 9;
/// RX and TX pads of each controller.
const PADS: [[&[(PortId, usize)]; 2]; 2] = [
    [
        &[(PortId::A, 11), (PortId::B, 8), (PortId::D, 0)],
        &[(PortId::A, 12), (PortId::B, 9), (PortId::D, 1)],
    ],
    [
        &[(PortId::B, 12), (PortId::B, 5)],
        &[(PortId::B, 13), (PortId::B, 6)],
    ],
];

// RM0433 table 487. Event trigger n and stop watch trigger n share one source.
const TIMERS: [TimId; 2] = [TimId::Tim2, TimId::Tim3];
const HRTIM_DAC_TRG1: usize = 3;

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(super) struct Port {
    ip: Fdcan,
    /// Levels of the trigger inputs.
    triggers: u8,
    #[serde(skip)]
    pub(super) lines_dirty: bool,
    /// Timers whose TRGO drives a selected trigger input.
    #[serde(skip)]
    pub(super) watched: u16,
}
impl Port {
    /// The user of `can_connector` can move this.
    #[inline]
    pub(super) fn due(&self) -> Option<Tick> {
        self.ip.due()
    }
    pub(super) fn valid(&self) -> bool {
        self.ip.valid()
    }
    pub(super) fn line(&self, irq: usize) -> bool {
        IRQS.iter()
            .position(|&i| i == irq)
            .is_some_and(|i| self.ip.irqs()[i])
    }
}

impl Stm32h743Bus {
    pub fn can_connector(&mut self) -> &mut dyn mimop::can::CanHost {
        self.refresh_fdcan();
        &mut self.can.ip
    }
    fn fdcan_supply(&self) -> Supply {
        let enabled = !self.power.deep()
            && self.rcc.link_enabled(GATE)
            && (self.power != PowerState::Sleep || self.rcc.sleep_gate(GATE));
        let clock = enabled.then(|| self.rcc.fdcan_clock()).flatten();
        let pins = PADS.iter().enumerate().fold(0, |bits, (n, pads)| {
            let wired = pads
                .iter()
                .all(|pads| pads.iter().any(|&(p, i)| self.alternate(p, i, AF)));
            bits | u32::from(wired) << n
        });
        let stamp = if self.can.ip.stamps_externally() {
            let mut counter = self.tim[TimId::Tim3 as usize].clone();
            counter.read(tim::reg::CNT, self.now) as u16
        } else {
            0
        };
        Supply {
            enabled,
            reset: self.rcc.link_reset(GATE),
            ratio: clock.map(|c| c.0),
            kernel_hz: clock.map_or(0, |c| c.1),
            pins,
            stamp,
        }
    }
    pub(crate) fn refresh_fdcan(&mut self) {
        let supply = self.fdcan_supply();
        self.can.ip.supply(self.now.0, supply);
        self.fdcan_changed();
    }
    pub(super) fn reset_fdcan(&mut self) {
        let supply = Supply {
            reset: true,
            ..Supply::default()
        };
        self.can.ip.supply(self.now.0, supply);
        self.can.triggers = 0;
        self.fdcan_changed();
    }
    pub(super) fn inherit_fdcan(&mut self, old: &mut Self) {
        self.can.ip.inherit(&mut old.can.ip);
        self.fdcan_changed();
    }
    pub(super) fn sync_fdcan(&mut self) {
        if self.can.ip.stamps_externally() {
            let supply = self.fdcan_supply();
            self.can.ip.supply(self.now.0, supply);
        }
        self.can.ip.service(self.now.0);
        self.fdcan_changed();
    }
    fn fdcan_changed(&mut self) {
        let pulses = self.can.ip.take_pulses();
        let selected = self.can.ip.trigger_inputs();
        let watched = TIMERS.iter().enumerate().fold(0, |mask, (n, &id)| {
            mask | u16::from(selected >> n & 1) << id as usize
        });
        self.can.lines_dirty = true;
        self.links_dirty = true;
        self.lines_dirty = true;
        self.deadline.set(None);
        if watched != self.can.watched {
            self.can.watched = watched;
            self.adc_changed();
            for (n, id) in TIMERS.into_iter().enumerate() {
                let high = self.tim[id as usize].trigger_levels() & 1 != 0;
                self.set_fdcan_trigger(n, high);
            }
        }
        if pulses != 0 {
            self.fdcan_pulses(pulses);
        }
    }
    /// RM0433 table 487 also lists ETH_PTP3 for the trigger time mark.
    fn fdcan_pulses(&mut self, pulses: u8) {
        let now = self.now;
        let tim5 = TimId::Tim5 as usize;
        let mut events = [false; 10];
        if pulses & PULSE_CYCLE != 0 {
            events[9] = true;
            if self.timer_requests.can_cycle(&mut self.tim, now) {
                self.invalidate_linked_timers();
            }
        }
        for (pulse, event, input) in [(PULSE_TRIGGER, 7, 1), (PULSE_MARK, 8, 2)] {
            if pulses & pulse == 0 {
                continue;
            }
            events[event] = true;
            if self.tim[tim5].input_route(0) != input {
                continue;
            }
            for level in [true, false] {
                self.timer_requests
                    .capture(tim5, &mut self.tim[tim5], 0, level, now);
            }
            if self.timer_requests.propagate(&mut self.tim, now) {
                self.invalidate_linked_timers();
            }
            self.timer_lines_dirty |= TimId::Tim5.irq_mask();
            self.timer_events.invalidate(1 << tim5);
        }
        self.hrtim_events(2, events);
    }
    fn set_fdcan_trigger(&mut self, input: usize, high: bool) {
        let bit = 1 << input;
        let levels = self.can.triggers & !bit | u8::from(high) << input;
        if levels != self.can.triggers {
            self.can.triggers = levels;
            self.can.ip.trigger(self.now.0, levels, levels);
        }
    }
    /// Pass the edges of TRGO, bit 0 for a rising and bit 1 for a falling one.
    pub(super) fn fdcan_timer(&mut self, timer: usize, edges: u8) {
        let Some(n) = TIMERS.iter().position(|&id| id as usize == timer) else {
            return;
        };
        if self.can.watched & (1 << timer) == 0 || edges == 0 {
            return;
        }
        if edges & 1 != 0 {
            self.set_fdcan_trigger(n, true);
        }
        if edges & 2 != 0 {
            self.set_fdcan_trigger(n, false);
        }
        self.fdcan_changed();
    }
    pub(super) fn fdcan_hrtim(&mut self) {
        if self.can.ip.trigger_inputs() >> HRTIM_DAC_TRG1 & 1 != 0 {
            self.set_fdcan_trigger(HRTIM_DAC_TRG1, true);
            self.set_fdcan_trigger(HRTIM_DAC_TRG1, false);
            self.fdcan_changed();
        }
    }
    pub(super) fn access_fdcan(&mut self, block: usize, o: u32, write: Option<u32>) -> u32 {
        self.refresh_fdcan();
        let result = self.can.ip.access(block, o, write);
        self.fdcan_changed();
        result.unwrap_or_else(|reason| {
            self.attention
                .set_unsupported_if_absent(|| format!("{reason} at FDCAN offset {o:#x}"));
            0
        })
    }
    pub(super) fn access_fdcan_ram(&mut self, o: u32, write: Option<(u32, u32)>) -> u32 {
        let value = self.can.ip.ram(o, write);
        if write.is_some() {
            self.fdcan_changed();
        }
        value
    }
}
