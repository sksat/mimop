use super::*;
use crate::components::spi_target::SpiLinks;

#[derive(Default)]
struct Board {
    wired: Vec<(BusComponentSpec, u8)>,
    spi: [SpiPort; 2],
    i2c: I2cPort,
}

impl PinWiring for Board {
    type Pad = u16;

    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.wired
    }

    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.wired
    }

    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi { vec![1, 2] } else { vec![1] }
    }

    fn pad(&self, name: &str) -> Option<(u16, String)> {
        let pad = match name {
            "CLK" => 1,
            _ => name.strip_prefix('P')?.parse().ok()?,
        };
        Some((pad, format!("P{pad}")))
    }

    fn route_error(&self, _: u16, signal: BusSignal, _: u8) -> Option<String> {
        matches!(signal, Miso | Sda).then(|| "disconnected".into())
    }
    fn route_label(&self, pad: u16, _: BusSignal, id: u8) -> Option<String> {
        (pad / 10 + 1 == u16::from(id)).then(|| "AF1".into())
    }

    fn pad_key(pad: u16) -> u16 {
        pad
    }

    fn wired_spi_port(&self, id: u8) -> &SpiPort {
        &self.spi[usize::from(id - 1)]
    }

    fn wired_i2c_port(&self, id: u8) -> &I2cPort {
        assert_eq!(id, 1);
        &self.i2c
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
        self.spi[usize::from(id - 1)].attach_routed(model, cs, SpiRoute { sck, mosi, miso });
    }

    fn attach_i2c_routed(&mut self, id: u8, model: I2cComponent, scl: u16, sda: u16) {
        assert_eq!(id, 1);
        self.i2c.attach_routed(model, I2cRoute { scl, sda });
    }
}

#[test]
fn routed_peers_are_numbered_per_bus_and_controller() {
    let mut board = Board::default();
    board.i2c.attach(I2cComponent::register_file(0x30));
    for (index, spec) in [
        "spi-echo,sck=CLK,mosi=P2,cs=P3",
        "24c02,scl=P5,sda=P6",
        "spi-loopback,sck=P11,miso=P12",
        "spi-regs,sck=P1,miso=P7,cs=P4",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(board.attach_wired(&spec.parse().unwrap()), Ok(index));
        if index == 0 {
            board.spi[0].attach(SpiComponent::Loopback, None);
        }
    }
    board.spi[0].refresh_links(|_| SpiLinks {
        sck: true,
        mosi: true,
        miso: false,
    });
    board.spi[0].set_cs_level(4, false);
    board.i2c.refresh_links(|_| false);
    board.validate_wired().unwrap();

    let info = board.wired_info();
    assert_eq!(info[0].spec.pin(Sck), Some("P1"));
    assert_eq!(info[0].instance, "SPI1");
    assert_eq!((info[0].routed, info[0].selected), (true, Some(false)));
    assert_eq!(info[1].instance, "I2C1");
    assert_eq!((info[1].routed, info[1].selected), (false, None));
    assert_eq!(info[0].signals.len(), 2);
    assert!(info[1].signals[0].linked);
    assert!(!info[1].signals[1].linked);
    assert_eq!(info[2].instance, "SPI2");
    assert_eq!((info[3].routed, info[3].selected), (false, Some(true)));
}

#[test]
fn restored_specs_must_match_canonical_routes_and_models() {
    let mut board = Board::default();
    board
        .attach_wired(&"spi-echo,sck=P1,mosi=P2,cs=P3".parse().unwrap())
        .unwrap();
    board
        .attach_wired(&"24c02,scl=P5,sda=P6".parse().unwrap())
        .unwrap();
    board.validate_wired().unwrap();
    for (index, spec) in [
        (0, "spi-echo,sck=CLK,mosi=P2,cs=P3"),
        (0, "spi-echo,sck=P1,mosi=P2,cs=P4"),
        (0, "spi-echo,sck=P1,mosi=P7,cs=P3"),
        (0, "spi-regs,sck=P1,mosi=P2,cs=P3"),
        (1, "24c32,scl=P5,sda=P6"),
        (1, "24c02@0x51,scl=P5,sda=P6"),
    ] {
        let original = std::mem::replace(&mut board.wired[index].0, spec.parse().unwrap());
        assert_eq!(
            board.validate_wired(),
            Err(format!("inconsistent bus component {index}"))
        );
        board.wired[index].0 = original;
    }
    board.wired[0].1 = 0;
    assert_eq!(
        board.validate_wired(),
        Err("inconsistent bus component 0".into())
    );
    board.wired.pop();
    assert_eq!(board.validate_wired(), Err("bus component count".into()));
}
