//! SPI components on the pins of the UNO, and a master outside the board.
use mimop::{
    board::Board,
    board_io::{BoardInput, BoardSignals, SpiTransfer},
    state::SaveState,
    time::Tick,
};
use mimop_arduino_uno::ArduinoUno;

const DDRB: u8 = 0x04;
const PORTB: u8 = 0x05;
const DDRD: u8 = 0x0a;
const PORTD: u8 = 0x0b;
const SPCR: u8 = 0x2c;
const SPSR: u8 = 0x2d;
const SPDR: u8 = 0x2e;

/// Assemble the few instructions that these programs need.
#[derive(Default)]
struct Program(Vec<u16>);
impl Program {
    fn out(&mut self, io: u8, value: u8) -> &mut Self {
        let value = u16::from(value);
        let io = u16::from(io);
        self.0.push(0xe000 | (value & 0xf0) << 4 | value & 0xf); // LDI r16
        self.0.push(0xb900 | (io & 0x30) << 5 | io & 0xf); // OUT io, r16
        self
    }
    fn wait(&mut self) -> &mut Self {
        self.0.extend([0xb51d, 0xff17, 0xcffd]); // IN r17, SPSR; SBRS r17, 7; RJMP
        self
    }
    /// Exchange one byte and store the answer.
    fn exchange(&mut self, value: u8, to: u16) -> &mut Self {
        self.out(SPDR, value).wait();
        self.0.extend([0xb52e, 0x9320, to]); // IN r18, SPDR; STS to, r18
        self
    }
    fn load(&self, board: &mut ArduinoUno) {
        let mut words = self.0.clone();
        words.push(0xcfff);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        board.soc_mut().load_flash(0, &bytes);
    }
}

fn sram(board: &ArduinoUno, at: u32, len: u32) -> Vec<u8> {
    (at..at + len)
        .map(|a| board.soc().bus.peek_u8(a).unwrap())
        .collect()
}

#[test]
fn a_flash_chip_answers_with_its_id() {
    let mut board = ArduinoUno::new();
    board
        .attach_bus_component(&"w25q16,sck=D13,mosi=D11,miso=D12,cs=D10".parse().unwrap())
        .unwrap();
    assert!(!board.bus_components()[0].routed);
    let mut p = Program::default();
    p.out(PORTB, 0x04).out(DDRB, 0x2c).out(SPCR, 0x50);
    p.exchange(0x9f, 0x200); // CS is high
    p.out(PORTB, 0);
    for (i, byte) in [0x9f, 0, 0, 0].into_iter().enumerate() {
        p.exchange(byte, 0x201 + i as u16);
    }
    p.out(PORTB, 0x04);
    p.load(&mut board);

    let mut stepped = board.fork().unwrap();
    let mut rises = vec![];
    let mut sck = false;
    while stepped.current_tick().0 < 1000 {
        stepped.step_one();
        let end = (
            stepped.current_tick().0,
            stepped.gpio_pad_levels().unwrap(),
            0,
        );
        for &(at, pads, _) in stepped.gpio_step_edges().iter().chain([&end]) {
            let level = pads >> 5 & 1 != 0;
            if level && !sck {
                rises.push(at);
            }
            sck = level;
        }
    }
    assert_eq!(rises.len(), 5 * 8);
    assert!(rises[..8].windows(2).all(|w| w[1] - w[0] == 4), "{rises:?}");
    board.run_until(Tick(500));
    let bytes = board.save_state().unwrap();
    board.restore_state(&bytes).unwrap();
    board.run_until(stepped.current_tick());
    for board in [&board, &stepped] {
        assert_eq!(sram(board, 0x200, 5), [0, 0, 0xef, 0x40, 0x15]);
        let info = &board.bus_components()[0];
        assert!(info.routed, "{info:?}");
        assert_eq!(info.selected, Some(false));
        assert_eq!(info.instance, "SPI0");
    }
}

#[test]
fn a_display_shows_what_the_firmware_draws() {
    let mut board = ArduinoUno::new();
    let spec = "st7789,sck=D13,mosi=D11,dc=D9,cs=D10,rst=D8,bl=D7,width=240,height=240";
    board.attach_bus_component(&spec.parse().unwrap()).unwrap();
    let mut p = Program::default();
    p.out(DDRB, 0x2f).out(DDRD, 0x80).out(SPCR, 0x50);
    p.out(SPSR, 1)
        .out(PORTB, 0)
        .out(PORTB, 0x01)
        .out(PORTD, 0x80);
    let command = |p: &mut Program, command: u8, data: &[u8]| {
        p.out(PORTB, 0x01).exchange(command, 0x200).out(PORTB, 0x03);
        for &byte in data {
            p.exchange(byte, 0x200);
        }
    };
    command(&mut p, 0x11, &[]);
    command(&mut p, 0x3a, &[0x55]);
    command(&mut p, 0x29, &[]);
    command(&mut p, 0x2a, &[0, 0, 0, 1]);
    command(&mut p, 0x2b, &[0, 0, 0, 0]);
    command(&mut p, 0x2c, &[0xf8, 0x00, 0x07, 0xe0]);
    p.load(&mut board);
    board.run_until(Tick(20_000));
    let screen = board.framebuffer().unwrap();
    assert_eq!((screen.width, screen.height), (240, 240));
    assert_eq!(screen.rgb888[..6], [0xff, 0, 0, 0, 0xff, 0]);
    assert!(screen.display_on && screen.backlight);
    assert!(board.bus_components()[0].routed);
}

#[test]
fn a_slave_answers_a_master_outside_the_board() {
    let mut board = ArduinoUno::new();
    let mut p = Program::default();
    p.out(DDRB, 0x10).out(SPCR, 0x40).out(SPDR, 0xa5);
    for i in 0..3 {
        p.wait();
        p.0.extend([0xb52e, 0xbd2e, 0x9320, 0x200 + i]); // the next answer is this byte
    }
    p.load(&mut board);
    board.run_until(Tick(20));
    let request = SpiTransfer {
        bus: 0,
        words: vec![0x12, 0x34, 0x56],
        hz: 500_000,
    };
    let mut wrong = request.clone();
    wrong.bus = 1;
    assert!(board.spi_transfer(wrong).is_err());
    board.spi_transfer(request.clone()).unwrap();
    assert!(board.spi_transfer(request).is_err(), "busy");
    board.run_until(Tick(300));
    let mut board = board.fork().unwrap();
    board.run_until(Tick(20 + 25 * 32));
    let result = board.take_spi_result().expect("the transfer has ended");
    assert_eq!(result.words, [Some(0xa5), Some(0x12), Some(0x34)]);
    assert_eq!(sram(&board, 0x200, 3), [0x12, 0x34, 0x56]);
}

#[test]
fn only_the_spi_pins_carry_a_component() {
    let mut board = ArduinoUno::new();
    for spec in [
        "w25q16,sck=D11,mosi=D13,miso=D12,cs=D10",
        "w25q16,sck=D13,mosi=D12,miso=D11,cs=D10",
    ] {
        assert!(board.attach_bus_component(&spec.parse().unwrap()).is_err());
    }
}
