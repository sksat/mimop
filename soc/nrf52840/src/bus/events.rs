use super::*;
use crate::ip::EVENTS_COMPARE;
const RADIO: u32 = 0x40001000;
const CCM_AAR: u32 = 0x4000f000;
const COMPARE0: u32 = TIMER[0] + EVENTS_COMPARE;
const RTC_COMPARE0: u32 = RTC[0] + EVENTS_COMPARE;
const RADIO_TXEN: u32 = RADIO;
const RADIO_RXEN: u32 = RADIO + 4;
const RADIO_DISABLE: u32 = RADIO + 0x10;
const RADIO_READY: u32 = RADIO + 0x100;
const RADIO_ADDRESS: u32 = RADIO + 0x104;
const RADIO_END: u32 = RADIO + 0x10c;
const RADIO_BCMATCH: u32 = RADIO + 0x128;
const AAR_START: u32 = CCM_AAR;
const CCM_KSGEN: u32 = CCM_AAR;
const CCM_CRYPT: u32 = CCM_AAR + 4;
const TIMER_CAPTURE1: u32 = TIMER[0] + 0x44;
const TIMER_CAPTURE2: u32 = TIMER[0] + 0x48;
const TIMER_CLEAR: u32 = TIMER[0] + 12;
const FIXED: [[u32; 2]; 12] = [
    [COMPARE0, RADIO_TXEN],
    [COMPARE0, RADIO_RXEN],
    [COMPARE0 + 4, RADIO_DISABLE],
    [RADIO_BCMATCH, AAR_START],
    [RADIO_READY, CCM_KSGEN],
    [RADIO_ADDRESS, CCM_CRYPT],
    [RADIO_ADDRESS, TIMER_CAPTURE1],
    [RADIO_END, TIMER_CAPTURE2],
    [RTC_COMPARE0, RADIO_TXEN],
    [RTC_COMPARE0, RADIO_RXEN],
    [RTC_COMPARE0, TIMER_CLEAR],
    [RTC_COMPARE0, TIMER[0]],
];
pub(super) fn channels(i: usize) -> usize {
    if i < 3 { 4 } else { 6 }
}
pub(super) fn valid(a: u32, task: bool) -> bool {
    if a == 0 {
        return true;
    }
    if !a.is_multiple_of(4) {
        return false;
    }
    let base = a & !4095;
    let o = a - base;
    if let Some(i) = TIMER.iter().position(|&b| b == base) {
        return if task {
            Timer::is_task(o, channels(i))
        } else {
            crate::ip::index(o, EVENTS_COMPARE, channels(i)).is_some()
        };
    }
    if let Some(i) = MASTER.iter().position(|&b| b == base) {
        return crate::ip::master::modes(i)
            .iter()
            .any(|&m| crate::ip::master::endpoint(m, o, task));
    }
    if UART.contains(&base) {
        return crate::ip::uart::endpoint(o, task, if base == UART[1] { 8 } else { 0 });
    }
    if RTC.contains(&base) {
        return if task {
            o <= 12
        } else {
            matches!(o, 0x100 | 0x104 | 0x140..=0x14c) && (base != RTC[0] || o != 0x14c)
        };
    }
    match base {
        devices::USBD => crate::usbd::endpoint(o, task),
        0x40020000 => !task && matches!(o,0x100..=0x11c|0x160..=0x16c),
        CLOCK_POWER => {
            if task {
                o <= 12
            } else {
                matches!(o, 0x100 | 0x104 | 0x108 | 0x11c..=0x124)
            }
        }
        GPIOTE => {
            if task {
                Gpiote::is_task(o)
            } else {
                matches!(o, 0x100..=0x11c | 0x17c)
            }
        }
        PPI => task && o < 48,
        _ => devices::endpoint(base, o, task),
    }
}
pub(super) fn emit(events: &mut Vec<u32>, base: u32, mut flags: u32) {
    while flags != 0 {
        events.push(base + 4 * flags.trailing_zeros());
        flags &= flags - 1
    }
}
impl Bus {
    pub fn outputs(&self) -> (u64, u64) {
        let [a, b] = &self.ports;
        let (mut mask, mut high) = self.gpiote.outputs();
        let (m, h) = self.pdm.clock_pin();
        mask |= m;
        high = (high & !m) | h;
        let (m, h) = self.qdec.output();
        mask |= m;
        high = (high & !m) | h;
        mask |= self.pwm_output.0;
        high = (high & !self.pwm_output.0) | self.pwm_output.1;
        if self.hwfc != 0 {
            for u in self.uart.iter() {
                let (m, h) = u.rts();
                mask |= m;
                high = (high & !m) | h
            }
        }
        for uart in self.uart.iter() {
            let (m, h) = uart.tx_line();
            mask |= m;
            high = (high & !m) | h;
        }
        for target in &self.master[..2] {
            if target.stretching() && target.pins[0] < 48 {
                mask |= 1 << target.pins[0];
                high &= !(1 << target.pins[0]);
            }
        }
        let (m, h) = self.master[3].control_lines();
        mask |= m;
        high = (high & !m) | h;
        let dir = u64::from(a.dir) | (u64::from(b.dir) << 32);
        let out = u64::from(a.out) | (u64::from(b.out) << 32);
        let (mut dir, mut out) = self.i2s.outputs(dir | mask, (out & !mask) | high);
        let (m, h, rx, _) = self.qspi_levels();
        dir = (dir & !rx) | m;
        out = (out & !m) | h;
        match self.clock.trace >> 16 {
            1 => {
                dir |= 1 << 32;
                out = (out & !(1 << 32)) | (u64::from(self.trace.high()) << 32);
            }
            2 => {
                let data = (1 << 11) | (1 << 12) | (1 << 32) | (1 << 41);
                dir = (dir & !data) | 128;
                out =
                    (out & !(data | 128)) | (((self.now >> (1 + (self.clock.trace & 3))) & 1) << 7);
            }
            _ => {}
        }
        (dir, out)
    }
    pub fn inputs(&mut self) {
        self.sync_twi(0);
        self.sync_twi(1);
        self.resolve();
        self.propagate()
    }
    pub(super) fn resolve(&mut self) {
        self.resolve_pins();
        if self.i2s.slave_running()
            && self
                .i2s
                .slave_edge(self.now, self.pads, &mut self.power.dma(&mut self.ram))
                .unwrap_or_else(|| {
                    self.failure = Some("I2S slave EasyDMA range".into());
                    false
                })
        {
            self.resolve_pins();
            self.finish_device(26, I2S);
        }
        if self.hwfc != 0 && self.uart_flow() {
            self.resolve_pins()
        }
    }
    fn resolve_pins(&mut self) {
        let (dir, out) = self.outputs();
        let mut drive = self.drive | self.pressed;
        let mut level = self.level & !self.pressed;
        let (_, _, m, h) = self.qspi_levels();
        level = (level & !m) | h;
        drive |= m;
        for uart in self.uart.iter() {
            let (m, h) = uart.rx_line();
            level |= h & !drive;
            drive |= m;
        }
        for &[a, b] in &self.serial_wires {
            for (src, dst) in [(a, b), (b, a)] {
                let bit = 1 << src;
                if (dir | self.drive) & bit != 0 {
                    drive |= 1 << dst;
                    level = (level & !(1 << dst))
                        | ((((out & dir) | (self.level & !dir)) >> src & 1) << dst);
                }
            }
        }
        let mut pads = 0;
        let mut detect = 0;
        for (i, port) in self.ports.iter_mut().enumerate() {
            let word = |v: u64| (v >> (32 * i)) as u32;
            let (levels, sense) = port.resolve(
                word(dir),
                word(out),
                word(drive),
                word(level),
                word(self.pullups),
            );
            pads |= u64::from(levels) << (32 * i);
            detect |= u8::from(sense) << i;
        }
        let flags = self
            .gpiote
            .edges(self.pads, pads, detect != 0 && self.detect == 0);
        emit(&mut self.events, GPIOTE + 0x100, flags);

        self.detect = detect;

        if pads != self.pads {
            self.select_edges(self.pads, pads);
            for m in self.master.iter_mut() {
                m.pads(pads)
            }
            self.pads = pads;
        }
    }
    pub(super) fn advance(&mut self, now: u64) {
        while let Some(d) = self.next_due.filter(|&d| d < now) {
            self.advance_to(d);
            if self.failure.is_some() {
                return;
            }
        }
        self.advance_to(now)
    }
    fn advance_to(&mut self, now: u64) {
        let elapsed = now - self.now;
        self.now = now;
        if self.clock.active[1] {
            for (i, r) in self.rtc.iter_mut().enumerate() {
                emit(&mut self.events, RTC[i] + 0x100, r.advance(elapsed, i));
            }
        }
        emit(
            &mut self.events,
            CLOCK_POWER + 0x100,
            self.clock.advance(now),
        );
        if self.timers.iter().any(|t| t.running) {
            for (i, timer) in self.timers.iter_mut().enumerate() {
                let matches = timer.advance(elapsed, channels(i));
                emit(&mut self.events, TIMER[i] + EVENTS_COMPARE, matches)
            }
        }
        if self.next_due == Some(now) {
            if self.device_due == Some(now) {
                if self.trace.sync_due == Some(now) {
                    self.trace.sync_due = None;
                    self.trace_sync();
                    self.schedule();
                }
                if self.trace.due == Some(now) {
                    self.swo_advance();
                }
                if self.mwu.due() == Some(now) {
                    self.watch_advance();
                }
                self.devices_advance(now);
                if self.usb_due == Some(now) {
                    self.advance_usb(now);
                }
                if self.nvmc.due == Some(now) {
                    self.complete_nvmc();
                }
            }
            if self.serial_due.contains(&Some(now)) {
                self.serial_advance()
            }
        }
        if self.ppi_due == Some(now) {
            self.ppi_due = None;
            self.schedule();
            let mut tasks = std::mem::take(&mut self.ppi_tasks);
            // Apply group enables last so overlapping disables cannot override them.
            tasks.sort_by_key(|&a| (PPI..PPI + 48).contains(&a) && a & 4 == 0);
            for task in tasks.drain(..) {
                if self.access(task, Some(1)).is_none() {
                    self.failure.get_or_insert_with(|| {
                        format!("unsupported PPI task {} {task:#010x}", name(task))
                    });
                    return;
                }
            }
            self.ppi_tasks = tasks;
        }
        self.propagate()
    }
    pub(super) fn propagate(&mut self) {
        if self.pofcon & 1 != 0 {
            self.check_supply();
        }
        for event in self.events.drain(..) {
            let base = event & !4095;
            if let Some(i) = TIMER.iter().position(|&b| b == base) {
                self.timers[i].shortcuts(1 << ((event - base - EVENTS_COMPARE) / 4));
            }
            self.ppi.route(event, &FIXED, &mut self.ppi_tasks);
            if self.ppi_tasks.len() > 4096 {
                self.failure = Some("PPI task overflow within one clock period".into());
                return;
            }
        }
        if !self.ppi_tasks.is_empty() && self.ppi_due.is_none() {
            self.ppi_due = Some((self.now & !3).saturating_add(4));
            self.schedule();
        }
    }
}

#[test]
fn usb_endpoint_kinds() {
    for o in [
        4, 0x20, 0x24, 0x28, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c,
    ] {
        assert!(valid(devices::USBD + o, true));
        assert!(!valid(devices::USBD + o, false));
    }
    for o in [
        0x100, 0x128, 0x12c, 0x130, 0x150, 0x154, 0x158, 0x15c, 0x160,
    ] {
        assert!(valid(devices::USBD + o, false));
        assert!(!valid(devices::USBD + o, true));
    }
    for o in [0x200, 0x60] {
        assert!(!valid(devices::USBD + o, true));
        assert!(!valid(devices::USBD + o, false));
    }
}
