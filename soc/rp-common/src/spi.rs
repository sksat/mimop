//! RP2040 §2.19.2, RP2350 §9.4. FUNCSEL 1 repeats RX, CSn, SCK, TX.
use crate::io_bank::IoBank0;
use crate::pl022::Spi;
use mimop::board_io::{InputError, SpiResult, SpiTransfer};
use std::collections::VecDeque;

use mimop::components::{
    bus_wiring::PinWiring,
    i2c_target::{I2cComponent, I2cPort},
    spi_target::{SpiComponent, SpiLinks, SpiPort, SpiRoute},
};
use mimop::{
    bus_component::{
        BusComponentInfo, BusComponentSpec,
        BusSignal::{self, *},
    },
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Master {
    request: SpiTransfer,
    result: SpiResult,
    start: u64,
    due: u64,
    cycles: u64,
    phase: Phase,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
enum Phase {
    Start,
    Control,
    Turnaround,
    Data,
}
fn valid_wire(w: &[u8; 8]) -> bool {
    w.iter()
        .enumerate()
        .all(|(i, &p)| p < 48 && (RX[i / 4] << (i % 4)) & (1u64 << p) != 0)
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct SpiBus {
    ports: [SpiPort; 2],
    wire: Option<[u8; 8]>,
    host: [Option<Master>; 2],
    results: VecDeque<SpiResult>,
    components: Vec<(BusComponentSpec, u8)>,
}

impl RestoreState for SpiBus {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.wire.as_ref().is_some_and(|w| !valid_wire(w))
            || self.host.iter().enumerate().any(|(i, h)| {
                h.as_ref().is_some_and(|h| {
                    h.request.validate().is_err()
                        || usize::from(h.request.bus) != i
                        || h.result.words.len() >= h.request.words.len()
                })
            })
        {
            return Err(StateError::InvalidState("SPI master".into()));
        }
        for port in &self.ports {
            port.validate_restored()?;
            if port.components().iter().any(|d| d.route.is_none()) {
                return Err(StateError::InvalidState("SPI route".into()));
            }
        }
        self.validate_wired().map_err(StateError::InvalidState)
    }
    fn rebuild_caches(&mut self) {}
}

impl PinWiring for SpiBus {
    type Pad = u16;
    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.components
    }
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.components
    }
    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi { vec![1, 2] } else { vec![] }
    }
    fn pad(&self, name: &str) -> Option<(u16, String)> {
        let p = mimop::board_io::default_pin_by_name(name).filter(|&n| n < 30)?;
        Some((p.into(), format!("GP{p}")))
    }
    fn route_label(&self, p: u16, s: BusSignal, id: u8) -> Option<String> {
        let offset = match s {
            Dc | Rst | Bl => return Some("GPIO".into()),
            Sck => 2,
            Mosi => 3,
            Miso => 0,
            _ => return None,
        };
        (p % 4 == offset && ((p / 8) % 2 + 1) == u16::from(id)).then(|| "FUNCSEL 1".into())
    }
    fn route_error(&self, p: u16, s: BusSignal, id: u8) -> Option<String> {
        let linked = self.wired_spi_port(id).components().iter().any(|d| {
            let Some(r) = d.route else { return false };
            match s {
                Sck => r.sck == p && d.links.sck,
                Mosi => r.mosi == Some(p) && d.links.mosi,
                Miso => r.miso == Some(p) && d.links.miso,
                _ => true,
            }
        });
        (!linked).then(|| "check FUNCSEL and pad overrides".into())
    }
    fn pad_key(p: u16) -> u16 {
        p
    }
    fn wired_spi_port(&self, id: u8) -> &SpiPort {
        &self.ports[usize::from(id - 1)]
    }
    fn attach_spi_routed(
        &mut self,
        id: u8,
        model: SpiComponent,
        cs: Option<u16>,
        sck: u16,
        mosi: Option<u16>,
        miso: Option<u16>,
    ) {
        self.ports[usize::from(id - 1)].attach_routed(model, cs, SpiRoute { sck, mosi, miso });
    }
    fn wired_i2c_port(&self, _: u8) -> &I2cPort {
        unreachable!("no routed I2C instances")
    }
    fn attach_i2c_routed(&mut self, _: u8, _: I2cComponent, _: u16, _: u16) {
        unreachable!("no routed I2C instances")
    }
}

// SPI0 occupies GPIO0..7,16..23,... and SPI1 the other octets.
const RX: [u64; 2] = [0x0011_0011_0011, 0x1100_1100_1100];
pub fn outputs(io: &IoBank0, a: &Spi, b: &Spi) -> (u64, u64) {
    let mask = io.func_mask(1);
    if mask == 0 {
        return (0, 0);
    }
    let mut out = 0;
    let mut oe = 0;
    for (rx, spi) in RX.into_iter().zip([a, b]) {
        let active = spi.shifting();
        if spi.is_enabled() || active {
            if spi.is_slave() {
                if spi.slave_driving() {
                    oe |= rx << 3;
                }
            } else {
                let (clock, fss, data) = spi.signals();
                oe |= rx * 6;
                if data {
                    oe |= rx << 3;
                }
                if clock {
                    out |= rx << 2;
                }
                if fss {
                    out |= rx << 1;
                }
            }
            if spi.tx_msb() {
                out |= rx << 3
            }
        }
    }
    (out & mask, oe & mask)
}

impl SpiBus {
    /// RX, FSS, SCK, TX on SPI0, then the same four pins on SPI1.
    pub fn wire(&mut self, pins: [u8; 8]) -> Result<(), String> {
        if !valid_wire(&pins) || self.host.iter().any(Option::is_some) || self.has_components() {
            return Err("invalid or occupied SPI wiring".into());
        }
        self.wire = Some(pins);
        Ok(())
    }
    pub fn input(&mut self, now: u64, x: SpiTransfer) -> Result<(), InputError> {
        x.validate()?;
        let slot = self
            .host
            .get_mut(x.bus as usize)
            .ok_or_else(|| InputError::InvalidArgument("invalid RP SPI bus".into()))?;
        if self.wire.is_some() || slot.is_some() {
            return Err(InputError::Unsupported("SPI bus occupied".into()));
        }
        *slot = Some(Master {
            result: SpiResult {
                bus: x.bus,
                ..Default::default()
            },
            request: x,
            start: now,
            due: now,
            cycles: 0,
            phase: Phase::Start,
        });
        Ok(())
    }
    pub fn result(&mut self) -> Option<SpiResult> {
        self.results.pop_front()
    }
    pub fn running_due(&self, spis: [&Spi; 2], stopped: [bool; 2], stable: Option<u64>) -> u64 {
        spis.into_iter()
            .enumerate()
            .filter(|(i, _)| !stopped[*i])
            .map(|(_, spi)| spi.next_event(stable))
            .chain([self.due()])
            .min()
            .unwrap_or(u64::MAX)
    }
    pub fn defer(&mut self, spis: [&mut Spi; 2], stopped: [bool; 2], n: u64) {
        for (i, spi) in spis.into_iter().enumerate() {
            if stopped[i] {
                spi.defer(n);
            }
        }
    }
    pub fn due(&self) -> u64 {
        self.host
            .iter()
            .flatten()
            .map(|h| h.due)
            .min()
            .unwrap_or(u64::MAX)
    }
    fn external(&mut self, index: usize, s: &mut Spi, stopped: bool, now: u64, sys: u64, hz: u64) {
        let Some(h) = self.host[index].as_mut() else {
            return;
        };
        if now < h.due {
            return;
        }
        let rate = u64::from(h.request.hz);
        let word = h.request.words[h.result.words.len()];
        if matches!(h.phase, Phase::Data) {
            h.result
                .words
                .push(if stopped { None } else { s.finish_slave(word) });
            if h.result.words.len() == h.request.words.len() {
                self.results
                    .push_back(self.host[index].take().unwrap().result);
                return;
            }
            h.phase = Phase::Start;
        }
        let clocks = match h.phase {
            Phase::Control => {
                if !stopped {
                    s.control(word);
                }
                h.phase = Phase::Turnaround;
                1
            }
            Phase::Turnaround => {
                if !stopped {
                    s.turnaround();
                }
                h.phase = Phase::Data;
                s.frame_bits()
            }
            Phase::Start => {
                if !stopped {
                    s.select_slave(rate, hz);
                }
                if s.frame_format() == 2 {
                    h.phase = Phase::Control;
                    8
                } else {
                    h.phase = Phase::Data;
                    let extra = if s.frame_format() == 1 {
                        h.cycles == 0
                    } else {
                        h.cycles != 0 && !s.clock_phase()
                    };
                    s.frame_bits() + u32::from(extra)
                }
            }
            Phase::Data => unreachable!(),
        };
        h.cycles = h.cycles.saturating_add(u64::from(clocks));
        h.due = h
            .start
            .saturating_add(h.cycles.saturating_mul(sys).div_ceil(rate));
    }
    pub fn sync(
        &mut self,
        io: &IoBank0,
        levels: u64,
        a: &mut Spi,
        b: &mut Spi,
        now: u64,
        sys: u64,
        hz: u64,
    ) {
        self.sync_clocked(io, levels, a, b, now, sys, hz, [false; 2]);
    }
    pub fn sync_clocked(
        &mut self,
        io: &IoBank0,
        levels: u64,
        a: &mut Spi,
        b: &mut Spi,
        now: u64,
        sys: u64,
        hz: u64,
        stopped: [bool; 2],
    ) {
        if let Some(w) = self.wire
            && !stopped.contains(&true)
            && a.is_slave() != b.is_slave()
        {
            let (m, s, i) = if a.is_slave() { (b, a, 4) } else { (a, b, 0) };
            let j = i ^ 4;
            let selected = io.func_mask(1);
            let linked = w.iter().all(|p| selected & (1u64 << p) != 0);
            let transfer = |tx: usize, rx: usize, word: u16| {
                let src = 1u64 << w[tx];
                let dst = 1u64 << w[rx];
                let level = |bit: bool| {
                    let (out, oe) = io.drive(if bit { src } else { 0 }, src);
                    let (out, oe) = io.pads.drive(out, oe);
                    let input = if oe & src == 0 {
                        levels
                    } else if out & src != 0 {
                        dst
                    } else {
                        0
                    };
                    io.inputs(input) & dst != 0
                };
                (if level(false) { !word } else { 0 }) | if level(true) { word } else { 0 }
            };
            let ready = linked && transfer(i + 1, j + 1, 1) == 1 && transfer(i + 2, j + 2, 1) == 1;
            let phase = m.microwire_phase();
            let mut finished = false;
            m.sync(now, sys, hz, |word, _| {
                finished = true;
                let tx = s.finish_slave(transfer(i + 3, j, word));
                tx.map_or_else(
                    || {
                        if io.inputs(levels) & (1 << w[i]) != 0 {
                            u16::MAX
                        } else {
                            0
                        }
                    },
                    |v| transfer(j + 3, i, v),
                )
            });
            if phase != m.microwire_phase() {
                match m.microwire_phase() {
                    Some((16, word)) => s.control(transfer(i + 3, j, word)),
                    Some((18, _)) => s.turnaround(),
                    _ => (),
                }
            }
            if m.shifting() && (finished || !s.selected()) && s.is_enabled() && ready {
                if m.frame_format() != s.frame_format()
                    || m.frame_bits() != s.frame_bits()
                    || (m.frame_format() == 0
                        && (m.clock_phase() != s.clock_phase()
                            || m.clock_polarity() != s.clock_polarity()))
                {
                    m.unsupported = Some("unsupported: mismatched PL022 wire formats".into());
                } else if let Some(div) = m.bit_cycles() {
                    s.select_slave(hz / u64::from(div), hz);
                }
            }
            s.sync(now, sys, hz, |_, _| 0);
            return;
        }
        for (index, s) in [a, b].into_iter().enumerate() {
            self.external(index, s, stopped[index], now, sys, hz);
            if stopped[index] {
                continue;
            }
            let micro = s.frame_format() == 2;
            let width = s.frame_bits() as u8;
            s.sync(now, sys, hz, |tx, bits| {
                let value = self.exchange(index, io, levels, tx, bits);
                if micro {
                    self.exchange(index, io, levels, 0, width)
                } else {
                    value
                }
            });
        }
    }
    pub fn attach(&mut self, spec: &BusComponentSpec) -> Result<usize, String> {
        self.attach_wired(spec)
    }
    pub fn info(&self) -> Vec<BusComponentInfo> {
        let mut info = self.wired_info();
        for (d, (_, id)) in info.iter_mut().zip(&self.components) {
            d.instance = format!("SPI{}", id - 1);
        }
        info
    }
    fn displays(&self) -> impl Iterator<Item = &mimop::components::st7789::Display> {
        self.ports
            .iter()
            .flat_map(|p| p.components())
            .filter_map(|d| match &d.model {
                SpiComponent::St7789(lcd) => Some(lcd.as_ref()),
                _ => None,
            })
    }
    pub fn framebuffer(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        self.displays().next().map(|d| d.frame())
    }
    pub fn unsupported(&self) -> Option<&String> {
        self.displays().find_map(|d| d.unsupported.as_ref())
    }
    pub fn has_components(&self) -> bool {
        !self.components.is_empty()
    }
    // RP2040 §2.19.2, RP2350 §9.4. PIO and PWM can change control
    // pins inside a window. Only the final BL level is observable.
    pub fn needs_precise_gpio(&self, io: &IoBank0, pio2: bool) -> bool {
        use crate::io_bank::{FUNCSEL_PIO0, FUNCSEL_PIO1, FUNCSEL_PIO2, FUNCSEL_PWM};
        let dynamic = |pin: u16| {
            let func = io.funcsel(pin.into());
            matches!(func, FUNCSEL_PWM | FUNCSEL_PIO0 | FUNCSEL_PIO1)
                || (pio2 && func == FUNCSEL_PIO2)
        };
        self.ports.iter().flat_map(|p| p.components()).any(|d| {
            d.cs.is_some_and(dynamic)
                || match &d.model {
                    SpiComponent::St7789(lcd) => {
                        let [dc, rst, _] = lcd.pins;
                        dynamic(dc) || dynamic(rst)
                    }
                    _ => false,
                }
        })
    }
    pub fn pads(&mut self, io: &IoBank0, levels: u64) {
        if self.components.is_empty() {
            return;
        }
        let (zero, oe) = io.drive(0, u64::MAX);
        let (one, _) = io.drive(u64::MAX, u64::MAX);
        let pins = io.func_mask(1);
        let driven = pins & oe & !(io.pads.od | io.pads.iso);
        for port in &mut self.ports {
            port.refresh_links(|r| SpiLinks {
                sck: driven & (one ^ zero) & (1 << r.sck) != 0,
                mosi: r.mosi.is_some_and(|p| driven & (1 << p) != 0),
                miso: r.miso.is_some_and(|p| pins & io.pads.ie & (1 << p) != 0),
            });
            for i in 0..port.components().len() {
                if let Some(SpiComponent::St7789(d)) = port.component_mut(i) {
                    d.pads(levels);
                }
                if let Some(p) = port.components()[i].cs {
                    port.set_cs_level(p, levels & (1 << p) != 0);
                }
            }
        }
    }
    pub fn exchange(&mut self, index: usize, io: &IoBank0, levels: u64, tx: u16, bits: u8) -> u16 {
        let port = &mut self.ports[index];
        let (low, oe) = io.drive(0, 0);
        let (_, oe) = io.pads.drive(low, oe);
        let (high, _) = io.drive(u64::MAX, 0);
        let mut driven = 0u64;
        let rx = port.exchange_routed(
            tx,
            bits,
            |r, word| {
                if let Some(p) = r.mosi {
                    let bit = 1u64 << p;
                    match (low & bit != 0, high & bit != 0) {
                        (false, true) => word,
                        (true, false) => !word,
                        (v, _) => {
                            if v {
                                u16::MAX
                            } else {
                                0
                            }
                        }
                    }
                } else {
                    word
                }
            },
            |p| driven |= 1u64 << p,
        );
        let mut pins = io.func_mask(1) & RX[index];
        let mut result = 0;
        // Multiple pads assigned to one peripheral input are ORed after INOVER.
        while pins != 0 {
            let p = pins.trailing_zeros();
            pins &= pins - 1;
            let bit = 1u64 << p;
            let word = if driven & !oe & bit != 0 {
                rx
            } else if levels & bit != 0 {
                u16::MAX
            } else {
                0
            };
            if io.inputs(0) & bit != 0 {
                result |= !word;
            }
            if io.inputs(u64::MAX) & bit != 0 {
                result |= word;
            }
        }
        result & (u16::MAX >> (16 - bits))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_dynamic_control_pins_prevent_windows() {
        let mut w = SpiBus::default();
        w.attach(
            &"st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21,width=2,height=2"
                .parse()
                .unwrap(),
        )
        .unwrap();
        let mut io = IoBank0::new(0x40028000, 48);
        for pin in [16, 17, 20, 21] {
            let ctrl = 0x40028004 + 8 * pin;
            for func in [4, 5, 6, 7, 8] {
                io.write(ctrl, func);
                assert_eq!(w.needs_precise_gpio(&io, true), pin != 21 && func != 5);
            }
            io.write(ctrl, 5);
        }
    }

    #[test]
    fn routes_overrides_and_cs_edges() {
        let mut w = SpiBus::default();
        w.attach(
            &"spi-echo,sck=GP18,mosi=GP19,miso=GP16,cs=GP17"
                .parse()
                .unwrap(),
        )
        .unwrap();
        let mut io = IoBank0::new(0x40014000, 30);
        let ctrl = |n: u32| 0x40014004 + 8 * n;
        for pin in [16, 18, 19] {
            io.write(ctrl(pin), 1);
        }
        let send = |w: &mut SpiBus, io: &IoBank0, x| {
            w.pads(io, 0);
            w.exchange(0, io, 0, x, 8)
        };
        w.pads(&io, 1 << 16);
        assert_eq!(w.exchange(0, &io, 1 << 16, 42, 8), 0);
        assert_eq!(send(&mut w, &io, 23), 42);
        io.write(ctrl(16), 1 | (1 << 16));
        assert_eq!(send(&mut w, &io, 1), 232);
        io.write(ctrl(16), 1);
        w.pads(&io, 1 << 17);
        assert_eq!(send(&mut w, &io, 2), 0);
        io.write(ctrl(18), 1 | (2 << 12));
        assert_eq!(send(&mut w, &io, 3), 0);
        io.write(ctrl(18), 1);
        io.write(ctrl(19), 1 | (1 << 8));
        assert_eq!(send(&mut w, &io, 4), 2);
        assert_eq!(send(&mut w, &io, 0), 251);
        io.write(ctrl(18), 5);
        w.pads(&io, 0);
        io.pads.configure(16, 0x48, 0, 0, 0);
        assert_eq!(w.exchange(0, &io, io.pads.floating(0), 0, 8), 255);
        io.pads.external(1 << 16, 0);
        assert_eq!(w.exchange(0, &io, io.pads.floating(0), 0, 8), 0);
        assert!(
            w.attach(&"spi-echo,sck=GP10,mosi=GP19".parse().unwrap())
                .is_err()
        );
    }
}

#[cfg(test)]
mod serial_contract {
    use super::*;

    // RP2040 §§4.4.3.8–14, SSPCR1.SOD, SSPSR, SSPRIS.
    #[test]
    fn wired_formats_and_slave_clock_limit() {
        let mut io = IoBank0::new(0, 30);
        for pin in [0, 1, 2, 3, 8, 9, 10, 11] {
            io.write(4 + pin * 8, 1);
        }
        for format in [0, 1, 2] {
            let mut bus = SpiBus::default();
            bus.wire([0, 1, 2, 3, 8, 9, 10, 11]).unwrap();
            let (mut m, mut s) = (Spi::new(), Spi::new());
            for spi in [&mut m, &mut s] {
                spi.write(0, format << 4 | 11);
                spi.write(16, 12);
            }
            m.write(4, 2);
            s.write(4, 6);
            m.write(8, 0xabc);
            s.write(8, 0x456);
            let end = 12 * [12, 13, 21][format as usize] + if format == 2 { 6 } else { 0 };
            for t in 0..=end {
                bus.sync(&io, 0, &mut m, &mut s, t, 120, 120);
                if format == 1 && t < end {
                    assert_eq!(outputs(&io, &m, &s).0 & 2 != 0, t < 12);
                }
                if format == 2 {
                    assert_eq!(s.rx_available(), t >= 96);
                    assert_eq!(outputs(&io, &m, &s).0 & 2 != 0, t == end);
                    assert_eq!(s.slave_driving(), (108..end).contains(&t));
                }
                assert_eq!(m.rx_available(), t == end);
            }
            assert_eq!(s.read_dr(), if format == 2 { 0xbc } else { 0xabc });
            assert_eq!(m.read_dr(), 0x456);
            s.select_slave(11, 120);
            assert!(s.unsupported.is_some());
        }
    }
    #[test]
    fn gated_external_clock() {
        let mut bus = SpiBus::default();
        let mut s = Spi::new();
        s.write(0, 7);
        s.write(4, 6);
        s.write(8, 42);
        bus.input(
            0,
            SpiTransfer {
                bus: 0,
                hz: 10,
                words: vec![1, 2],
            },
        )
        .unwrap();
        let mut other = Spi::new();
        for t in 0..=204 {
            let stopped = [t >= 1, false];
            bus.defer([&mut s, &mut other], stopped, 1);
            bus.sync_clocked(
                &IoBank0::new(0, 30),
                0,
                &mut s,
                &mut other,
                t,
                120,
                120,
                stopped,
            );
        }
        assert_eq!(bus.result().unwrap().words, [None, None]);
        assert!(!s.rx_available());
    }
    #[test]
    fn external_overrun_underrun_and_sod() {
        for sod in [0, 8] {
            let mut bus = SpiBus::default();
            let mut s = Spi::new();
            s.write(0, 7);
            s.write(4, 6 | sod);
            s.write(8, 42);
            bus.input(
                0,
                SpiTransfer {
                    bus: 0,
                    hz: 10,
                    words: (0..9).collect(),
                },
            )
            .unwrap();
            let mut other = Spi::new();
            for t in 0..=960 {
                bus.sync(&IoBank0::new(0, 30), 0, &mut s, &mut other, t, 120, 120);
            }
            let result = bus.result().unwrap();
            assert_eq!(result.words[0], (sod == 0).then_some(42));
            assert_eq!(result.words[1..], [None; 8]);
            assert_eq!(s.ris() & 1, 1);
            for i in 0..8 {
                assert_eq!(s.read_dr(), i);
            }
        }
    }
}
