//! RP2040 §2.19.2, RP2350 §9.4. FUNCSEL 1 repeats RX, CSn, SCK, TX.
use crate::io_bank::IoBank0;
use crate::pl022::Spi;
use mimop_components::{
    bus_wiring::PinWiring,
    i2c_target::{I2cComponent, I2cPort},
    spi_target::{SpiComponent, SpiLinks, SpiPort, SpiRoute},
};
use mimop_core::{
    bus_component::{
        BusComponentInfo, BusComponentSpec,
        BusSignal::{self, *},
    },
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct SpiBus {
    ports: [SpiPort; 2],
    components: Vec<(BusComponentSpec, u8)>,
}

impl RestoreState for SpiBus {
    fn validate_restored(&self) -> Result<(), StateError> {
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
        let p = mimop_core::board_io::default_pin_by_name(name).filter(|&n| n < 30)?;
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
            oe |= rx * 14;
            if spi.clock_polarity() != active {
                out |= rx << 2
            }
            if !active {
                out |= rx << 1
            }
            if spi.tx_msb() {
                out |= rx << 3
            }
        }
    }
    (out & mask, oe & mask)
}

impl SpiBus {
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
    fn displays(&self) -> impl Iterator<Item = &mimop_components::st7789::Display> {
        self.ports
            .iter()
            .flat_map(|p| p.components())
            .filter_map(|d| match &d.model {
                SpiComponent::St7789(lcd) => Some(lcd.as_ref()),
                _ => None,
            })
    }
    pub fn framebuffer(&self) -> Option<mimop_core::board_io::Framebuffer<'_>> {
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
