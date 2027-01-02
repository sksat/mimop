use super::*;
use crate::ip::gpio::{
    GpioPort, GpioPortInstance,
    reg::{AFRH, AFRL, MODER},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Route {
    pins: [Option<u8>; 4],
    clk: bool,
    mck: bool,
    count: u16,
    locked: bool,
    fs: bool,
    pub(super) sd: bool,
}
impl Route {
    pub(super) fn observed(&self) -> bool {
        self.pins.iter().any(Option::is_some)
    }
    pub(super) fn mclk(&self) -> bool {
        self.pins[3].is_some()
    }
    pub(super) fn edge(&mut self, b: &Block, scale: u16) -> bool {
        if !self.observed() || b.protocol() == 1 {
            return true;
        }
        if self.mclk() {
            self.mck = !self.mck;
            self.count += 1;
            if self.count < scale {
                return false;
            }
            self.count = 0;
        }
        self.clk = !self.clk;
        self.clk != (b.rx() ^ (b.cfg[0] & 512 != 0))
    }
    fn publish<P: GpioPortInstance>(&self, gpio: &mut [GpioPort<P>], b: Option<&Block>) {
        for (n, key) in self.pins.iter().enumerate() {
            let Some(k) = key.map(usize::from) else {
                continue;
            };
            let Some(p) = gpio.get_mut(k / 16) else {
                continue;
            };
            let level = b.filter(|b| b.cfg[0] & EN != 0).and_then(|b| match n {
                0 => Some(self.clk),
                1 => Some(b.pins.fs),
                2 => (!b.pins.released).then_some(b.pins.sd),
                _ => Some(self.mck),
            });
            p.set_af_output(k % 16, level);
        }
    }
}
pub fn component_pad<P: GpioPortInstance>(
    table: &crate::pin_functions::Signals,
    port: &GpioPort<P>,
    key: u16,
    signal: mimop::bus_component::BusSignal,
    id: u8,
) -> Option<(u32, bool)> {
    use mimop::bus_component::BusSignal::*;
    let n = id.checked_sub(1)?;
    let suffix: &[u8] = match signal {
        Ck => b"SCK",
        Ws => b"FS",
        Sdin | Sdout => b"SD",
        Mck => b"MCLK",
        _ => return None,
    };
    let pin = usize::from(key % 16);
    let af=table.iter().find(|(k,_,names)| u16::from(*k)==key && names.iter().any(|name| {
        matches!(name.as_bytes(),[b'S',b'A',b'I',i,b'_',s @ ..,b'_',j] if *i==b'1'+n/2 && *j==b'A'+n%2 && s==suffix)
    }))?.1;
    Some((
        u32::from(af),
        port.config(MODER) >> (pin * 2) & 3 == 2
            && port.config(if pin < 8 { AFRL } else { AFRH }) >> (4 * (pin % 8)) & 15
                == u32::from(af),
    ))
}

impl Fabric {
    pub fn reroute<P: GpioPortInstance>(
        &mut self,
        gpio: &mut [GpioPort<P>],
        table: &crate::pin_functions::Signals,
        t: Tick,
    ) {
        for i in 0..self.devices.len() {
            for j in 0..2 {
                if self.devices[i]
                    .as_ref()
                    .is_some_and(|s| s.blocks[j].cfg[0] & EN != 0)
                {
                    self.route(i, j, gpio, table, t);
                }
            }
        }
    }
    pub fn route<P: GpioPortInstance>(
        &mut self,
        i: usize,
        j: usize,
        gpio: &mut [GpioPort<P>],
        table: &crate::pin_functions::Signals,
        t: Tick,
    ) {
        let Some(s) = &mut self.devices[i] else {
            return;
        };
        let b = &mut s.blocks[j];
        let rx = b.rx();
        if let Some(p) = &mut b.port {
            use mimop::bus_component::BusSignal::{Sdin, Sdout};
            p.refresh(|signal, key| {
                if matches!(signal, Sdin | Sdout) && (signal == Sdin) != rx {
                    return false;
                }
                gpio.get(usize::from(key / 16))
                    .and_then(|g| component_pad(table, g, key, signal, (2 * i + j + 1) as u8))
                    .is_some_and(|(_, ok)| ok)
            });
        }
        let c = &mut self.clocks[i][j];
        let mut pins = [None; 4];
        let pdm = j == 0 && s.pdm.cr & 1 != 0;
        if j == 0 {
            for k in s.pdm.clocks.iter().flatten().copied() {
                if let Some(p) = gpio.get_mut(usize::from(k / 16)) {
                    p.set_af_output(usize::from(k % 16), None);
                }
            }
            s.pdm.clocks = [None; 2];
            s.pdm.data = [None; 3];
        }
        if b.cfg[0] & EN != 0 {
            for &(key, af, names) in table {
                let k = usize::from(key);
                let Some(p) = gpio.get(k / 16) else { continue };
                let pin = k % 16;
                if p.config(MODER) >> (pin * 2) & 3 != 2
                    || p.config(if pin < 8 { AFRL } else { AFRH }) >> (4 * (pin % 8)) & 15
                        != u32::from(af)
                {
                    continue;
                }
                for name in names {
                    if pdm
                        && let [b'S', b'A', b'I', id, b'_', sig @ ..] = name.as_bytes()
                        && *id == b'1' + i as u8
                    {
                        match sig {
                            [b'C', b'K', n @ b'1'..=b'2']
                                if s.pdm.cr & (1 << (8 + n - b'1')) != 0 =>
                            {
                                s.pdm.clocks[usize::from(n - b'1')] = Some(key)
                            }
                            [b'D', n @ b'1'..=b'3'] => {
                                let index = usize::from(n - b'1');
                                s.pdm.data[index] = Some(key);
                                s.pdm.levels = (s.pdm.levels & !(1 << index))
                                    | (u8::from(p.pad_levels() & (1 << pin) != 0) << index);
                            }
                            _ => {}
                        }
                    }
                    let [b'S', b'A', b'I', id, b'_', sig @ .., b'_', side] = name.as_bytes() else {
                        continue;
                    };
                    if *id != b'1' + i as u8 || *side != b'A' + j as u8 {
                        continue;
                    }
                    let n = match sig {
                        b"SD" => 2,
                        _ if b.cfg[0] & 3072 != 0 || b.protocol() == 1 => continue,
                        b"SCK" => 0,
                        b"FS" => 1,
                        b"MCLK" if b.cfg[0] & (2 | 1 << 19) == 0 && b.protocol() == 0 => 3,
                        _ => continue,
                    };
                    pins[n] = Some(key);
                }
            }
        }
        if c.route.pins == pins {
            if pdm {
                self.drive(gpio);
            }
            return;
        }
        c.route.publish(gpio, None);
        let input = |n: usize| {
            pins[n].is_some_and(|k| gpio[usize::from(k / 16)].pad_levels() & (1 << (k % 16)) != 0)
        };
        // Changing SD alone cannot disturb CK, FS or a pending sample edge.
        if [0, 1, 3].iter().all(|&n| c.route.pins[n] == pins[n])
            && c.route.observed()
            && pins.iter().any(Option::is_some)
        {
            c.route.pins = pins;
            c.route.sd = b.rx() && input(2);
            self.drive(gpio);
            return;
        }
        c.route = Route {
            pins,
            sd: b.rx() && input(2),
            clk: b.cfg[0] & 2 != 0 && input(0),
            ..Default::default()
        };
        c.phase = 0;
        c.due = None;
        c.schedule(b, t);
        self.drive(gpio);
    }
    pub(super) fn release<P: GpioPortInstance>(&self, i: usize, gpio: &mut [GpioPort<P>]) {
        for c in &self.clocks[i] {
            c.route.publish(gpio, None);
        }
        for &key in self.devices[i].iter().flat_map(|s| &s.pdm.clocks).flatten() {
            if let Some(port) = gpio.get_mut(usize::from(key / 16)) {
                port.set_af_output(usize::from(key % 16), None);
            }
        }
    }
    fn drive<P: GpioPortInstance>(&self, gpio: &mut [GpioPort<P>]) {
        for (i, dev) in self.devices.iter().enumerate() {
            let Some(s) = dev else { continue };
            for &key in s.pdm.clocks.iter().flatten() {
                if let Some(port) = gpio.get_mut(usize::from(key / 16)) {
                    port.set_af_output(
                        usize::from(key % 16),
                        (self.enabled[i] && s.blocks[0].cfg[0] & EN != 0).then_some(s.pdm.high),
                    );
                }
            }
            for (j, b) in s.blocks.iter().enumerate() {
                let mut r = self.clocks[i][j].route.clone();
                if !r.observed() {
                    continue;
                }
                if b.rx() {
                    r.pins[2] = None;
                }
                if b.cfg[0] & 2 != 0 {
                    r.pins[0] = None;
                    // The AC’97 link controller supplies FS even with an external bit clock.
                    if b.protocol() != 2 {
                        r.pins[1] = None;
                    }
                }
                r.publish(gpio, self.enabled[i].then_some(b));
            }
        }
    }
    pub fn sync_gpio<P: GpioPortInstance>(&mut self, now: Tick, gpio: &mut [GpioPort<P>]) {
        if self.next_event().is_some_and(|t| t <= now) {
            self.sync(now);
            self.drive(gpio);
        }
    }
    pub fn kernel_cycle<P: GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &mut [GpioPort<P>],
        t: Tick,
    ) -> bool {
        if !self.enabled[i] {
            return false;
        }
        let mut changed = false;
        for j in 0..2 {
            let c = &mut self.clocks[i][j];
            let Some(d) = &self.devices[i] else { continue };
            let b = &d.blocks[j];
            if c.ratio != EXTERNAL_CLOCK || b.cfg[0] & (EN | 2 | 3072) != EN {
                continue;
            }
            let (period, edges) = c.factors(b);
            let period = u128::from(period);
            c.phase = c.phase % period + edges;
            while self.clocks[i][j].phase >= period {
                let c = &mut self.clocks[i][j];
                c.phase -= period;
                let b = &self.devices[i].as_ref().unwrap().blocks[j];
                if c.route.edge(b, c.scale) {
                    let sd = c.route.sd;
                    self.strobe(i, j, sd, t);
                }
                changed = true;
            }
        }
        if changed {
            self.drive(gpio);
        }
        changed
    }

    pub fn external<P: GpioPortInstance>(
        &mut self,
        key: usize,
        gpio: &mut [GpioPort<P>],
        t: Tick,
    ) -> bool {
        for i in 0..4 {
            if !self.enabled[i] {
                continue;
            }
            if let Some(s) = &mut self.devices[i]
                && let Some(index) = s
                    .pdm
                    .data
                    .iter()
                    .position(|k| k.map(usize::from) == Some(key))
            {
                let level = gpio[key / 16].pad_levels() & (1 << (key % 16)) != 0;
                s.pdm.levels = (s.pdm.levels & !(1 << index)) | (u8::from(level) << index);
            }
            for j in 0..2 {
                let Some(dev) = &mut self.devices[i] else {
                    continue;
                };
                let b = &mut dev.blocks[j];
                if b.cfg[0] & EN == 0 {
                    continue;
                }
                let r = &mut self.clocks[i][j].route;
                let Some(n) = r.pins.iter().position(|k| k.map(usize::from) == Some(key)) else {
                    continue;
                };
                let level = gpio[key / 16].pad_levels() & (1 << (key % 16)) != 0;
                if n == 2 && b.rx() {
                    r.sd = level;
                }
                if n != 0 || b.cfg[0] & 2 == 0 || level == r.clk {
                    continue;
                }
                r.clk = level;
                if level == (b.rx() ^ (b.cfg[0] & 512 != 0)) {
                    continue;
                }
                if b.protocol() != 2
                    && let Some(fs) = r.pins[1]
                {
                    let active = (gpio[usize::from(fs / 16)].pad_levels() & (1 << (fs % 16)) != 0)
                        == (b.cfg[2] & (1 << 17) != 0);
                    let start = active && !r.fs;
                    r.fs = active;
                    let before = b.cfg[2] & (1 << 18) != 0;
                    if r.locked {
                        // An early FS must not displace the current frame (RM0433 §51.4.14).
                        let expected = if before {
                            b.bit + 1 == b.length()
                        } else {
                            b.bit == 0
                        };
                        if start != expected {
                            b.flags |= if start { 1 << 5 } else { 1 << 6 };
                        }
                    } else {
                        if !start {
                            continue;
                        }
                        r.locked = true;
                        if before {
                            return false;
                        }
                    }
                }
                let sd = r.sd;
                self.strobe(i, j, sd, t);
                self.drive(gpio);
                return true;
            }
        }
        false
    }
}
