//! USART0 on its pins: RXD (D0), TXD (D1) and XCK (D4).
use mimop::{
    board::Board,
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_arduino_uno::ArduinoUno;

const DDRD: u8 = 0x2a;
const UCSRA: u8 = 0xc0;
const UCSRB: u8 = 0xc1;
const UCSRC: u8 = 0xc2;
const UBRRL: u8 = 0xc4;
const UDR: u8 = 0xc6;

const RXD: u32 = 0;
const TXD: u32 = 1;
const XCK: u32 = 4;
/// CPU ticks per clock.
const CLOCK: u64 = 1;

/// Assemble the few instructions that these programs need.
#[derive(Default)]
struct Program(Vec<u16>);
impl Program {
    fn set(&mut self, address: u8, value: u8) -> &mut Self {
        let value = u16::from(value);
        self.0.push(0xe000 | (value & 0xf0) << 4 | value & 0xf); // LDI r16
        self.0.extend([0x9300, address.into()]); // STS address, r16
        self
    }
    /// Wait for a flag of UCSR0A.
    fn wait(&mut self, bit: u16) -> &mut Self {
        self.0.extend([0x9110, UCSRA.into(), 0xff10 | bit, 0xcffc]); // LDS; SBRS r17; RJMP
        self
    }
    /// Store UCSR0A and UDR0.
    fn receive(&mut self, to: u16) -> &mut Self {
        self.wait(7);
        self.0.extend([0x9110, UCSRA.into(), 0x9310, to]);
        self.0.extend([0x9110, UDR.into(), 0x9310, to + 1]);
        self
    }
    fn board(&self) -> ArduinoUno {
        let mut words = self.0.clone();
        words.push(0xcfff);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut board = ArduinoUno::new();
        board.soc_mut().load_flash(0, &bytes);
        board
    }
}

fn sram(board: &ArduinoUno, at: u32, len: u32) -> Vec<u8> {
    (at..at + len)
        .map(|a| board.soc().bus.peek_u8(a).unwrap())
        .collect()
}

/// Changes of a pin of port D while the board steps.
fn edges(board: &mut ArduinoUno, pin: u32, until: u64) -> Vec<(u64, bool)> {
    let mut edges = vec![(0, board.gpio_pad_levels().unwrap() >> (15 + pin) & 1 != 0)];
    while board.current_tick().0 < until {
        board.step_one();
        let end = (board.current_tick().0, board.gpio_pad_levels().unwrap(), 0);
        for &(at, pads, _) in board.gpio_step_edges().iter().chain([&end]) {
            let level = pads >> (15 + pin) & 1 != 0;
            if edges.last().unwrap().1 != level {
                edges.push((at, level));
            }
        }
    }
    edges
}

fn drive(board: &mut ArduinoUno, pin: u32, level: bool) {
    board.drive_gpio(15 + pin as u8, Some(level)).unwrap();
}

#[test]
fn a_frame_is_visible_on_txd() {
    let mut p = Program::default();
    p.set(UBRRL, 1).set(UCSRC, 0x2e).set(UCSRB, 0x18); // even parity, two stop bits
    p.set(UDR, 0b0011_0101).set(UDR, 0x00);
    let mut board = p.board();
    let edges = edges(&mut board, TXD, 1500);
    let start = edges
        .iter()
        .position(|&(at, level)| at > 0 && !level)
        .unwrap();
    assert!(edges[start - 1].1, "TXD idles high");
    let first = edges[start].0;
    let bits: Vec<_> = edges[start..]
        .iter()
        .map(|&(at, level)| ((at - first) / (32 * CLOCK), level))
        .collect();
    assert!(edges[start..].iter().all(|(at, _)| (at - first) % 32 == 0));
    // start, 1 0 1 0 1 1 0 0, parity 0, stop, stop; start, 0 ×8, parity 0, stop, stop
    let expected = [
        (0, false),
        (1, true),
        (2, false),
        (3, true),
        (4, false),
        (5, true),
        (7, false),
        (10, true),
        (12, false),
        (22, true),
    ];
    assert_eq!(bits, expected);
    assert_eq!(board.drain_uart_tx(0), [0b0011_0101, 0]);
}

/// Send a frame of eight data bits with even parity.
fn send(board: &mut ArduinoUno, byte: u8, parity: bool, stop: bool, bit: u64) {
    let levels = (0..8).map(|i| byte >> i & 1 != 0);
    let start = board.current_tick().0;
    let frame = std::iter::once(false).chain(levels).chain([parity, stop]);
    for (i, level) in frame.enumerate() {
        drive(board, RXD, level);
        board.run_until(Tick(start + bit * (i as u64 + 1)));
    }
    drive(board, RXD, true);
    board.run_until(Tick(start + bit * 12));
}

#[test]
fn a_signal_on_rxd_is_received() {
    for (u2x, bit) in [(0, 32), (2, 16)] {
        let mut p = Program::default();
        p.set(UCSRA, u2x)
            .set(UBRRL, 1)
            .set(UCSRC, 0x26)
            .set(UCSRB, 0x10);
        p.receive(0x200).receive(0x202).receive(0x204);
        let mut board = p.board();
        drive(&mut board, RXD, true);
        board.run_until(Tick(40));
        send(&mut board, 0x53, false, true, bit);
        let mut board = board.fork().unwrap();
        send(&mut board, 0x53, true, true, bit);
        send(&mut board, 0x01, true, false, bit);
        board.run_until(Tick(2000));
        let ok = 0xa0 | u2x;
        let expected = [ok, 0x53, ok | 1 << 2, 0x53, ok | 1 << 4, 0x01];
        assert_eq!(sram(&board, 0x200, 6), expected, "U2X {u2x}");
    }
}

#[test]
fn a_synchronous_master_clocks_its_partner() {
    for polarity in [0, 1] {
        let mut p = Program::default();
        p.set(DDRD, 1 << XCK)
            .set(UBRRL, 3)
            .set(UCSRC, 0x46 | polarity);
        p.set(UCSRB, 0x18);
        p.0.extend([0; 20]); // the line idles for two bits
        p.set(UDR, 0xa6).receive(0x200);
        let mut board = p.board();
        drive(&mut board, RXD, true);
        // Connect TXD to RXD through the host, and watch both outputs.
        let mut clock = vec![];
        let mut samples = vec![];
        let (mut xck, mut txd) = (false, true);
        while board.current_tick().0 < 400 {
            board.step_one();
            let end = (board.current_tick().0, board.gpio_pad_levels().unwrap(), 0);
            let edges: Vec<_> = board
                .gpio_step_edges()
                .iter()
                .copied()
                .chain([end])
                .collect();
            for (at, pads, _) in edges {
                let level = pads >> (15 + XCK) & 1 != 0;
                let data = pads >> (15 + TXD) & 1 != 0;
                if level != xck {
                    clock.push(at);
                    // UCPOL0 = 0 samples at the falling edge.
                    if level == (polarity == 1) {
                        samples.push(txd);
                    }
                }
                (xck, txd) = (level, data);
            }
            drive(&mut board, RXD, txd);
        }
        let steady = &clock[2..];
        assert!(steady.windows(2).all(|w| w[1] - w[0] == 4), "{clock:?}");
        let idle = samples.iter().position(|&bit| bit).unwrap();
        let start = idle + samples[idle..].iter().position(|bit| !bit).unwrap();
        let byte = (0..8).fold(0u8, |b, i| b | u8::from(samples[start + 1 + i]) << i);
        assert_eq!(byte, 0xa6, "{start} {clock:?} {samples:?}");
        assert!(samples[start + 9]);
        assert_eq!(sram(&board, 0x201, 1), [0xa6], "UCPOL0 {polarity}");
    }
}

#[test]
fn an_external_clock_moves_both_directions() {
    let mut p = Program::default();
    p.set(UCSRC, 0x46)
        .set(UCSRB, 0x18)
        .set(UDR, 0x3c)
        .receive(0x200);
    let mut board = p.board();
    drive(&mut board, RXD, true);
    drive(&mut board, XCK, false);
    board.run_until(Tick(100));
    assert!(board.drain_uart_tx(0).is_empty(), "no clock, no data");
    let byte = 0xc5u8;
    let frame = (0..11).map(|i| match i {
        0 => true,
        1 => false,
        2..=9 => byte >> (i - 2) & 1 != 0,
        _ => true,
    });
    let mut sent = vec![];
    let mut at = board.current_tick().0;
    for bit in frame {
        drive(&mut board, RXD, bit);
        drive(&mut board, XCK, true);
        at += 4;
        board.run_until(Tick(at));
        // The data changes two clocks behind the rising edge.
        sent.push(board.gpio_pad_levels().unwrap() >> (15 + TXD) & 1 != 0);
        drive(&mut board, XCK, false);
        at += 4;
        board.run_until(Tick(at));
        board = board.fork().unwrap();
    }
    board.run_until(Tick(at + 40));
    let expected: Vec<_> = (0..11)
        .map(|i| match i {
            0 => false,
            1..=8 => 0x3c >> (i - 1) & 1 != 0,
            _ => true,
        })
        .collect();
    assert_eq!(sent, expected);
    assert_eq!(sram(&board, 0x201, 1), [byte]);
    assert_eq!(board.drain_uart_tx(0), [0x3c]);
}

#[test]
fn master_spi_mode_reads_a_flash_chip() {
    let mut p = Program::default();
    p.set(UBRRL, 0).set(0x24, 0x04).set(0x25, 0x04); // CS on D10
    p.set(DDRD, 1 << XCK).set(UCSRC, 0xc0).set(UCSRB, 0x18);
    p.set(0x25, 0);
    for byte in [0x9f, 0, 0, 0] {
        p.wait(5).set(UDR, byte);
    }
    // Three bytes fit into the receiver, and the fourth is the last one.
    for i in 0..4 {
        p.receive(0x200 + 2 * i);
    }
    p.wait(6);
    let mut board = p.board();
    let spec = "w25q16,sck=D4,mosi=D1,miso=D0,cs=D10";
    board.attach_bus_component(&spec.parse().unwrap()).unwrap();
    board.run_until(Tick(30));
    let mut board = board.fork().unwrap();
    board.run_until(Tick(400));
    let received: Vec<_> = sram(&board, 0x200, 8).chunks(2).map(|c| c[1]).collect();
    assert_eq!(received, [0, 0xef, 0x40, 0x15]);
    let info = &board.bus_components()[0];
    assert!(info.routed, "{info:?}");
    assert_eq!(info.instance, "USART0");
    assert!(board.drain_uart_tx(0).is_empty());
}

#[test]
fn master_spi_mode_sends_bytes_without_gaps() {
    for (mode, first_sample) in [(0xc0, 2), (0xc2, 4), (0xc1, 2), (0xc3, 4)] {
        let mut p = Program::default();
        p.set(DDRD, 1 << XCK).set(UCSRC, mode | 4).set(UBRRL, 1);
        p.set(UCSRB, 0x08).set(UDR, 0x61).set(UDR, 0x0f);
        let mut board = p.board();
        let mut stepped = board.fork().unwrap();
        let clock = edges(&mut stepped, XCK, 300);
        let idle = mode & 1 != 0;
        let first = clock.iter().position(|&(_, level)| level == idle).unwrap() + 1;
        let clock = &clock[first..];
        assert_eq!(clock.len(), 32, "{clock:?}");
        assert!(clock.windows(2).all(|w| w[1].0 - w[0].0 == 2));
        let data = edges(&mut board, TXD, 300);
        let start = clock[0].0 - 2;
        let level = |at| data.iter().rev().find(|edge| edge.0 <= at).unwrap().1;
        // UDORD0 sends the lowest bit first.
        for (i, byte) in [0x61u8, 0x0f].into_iter().enumerate() {
            for bit in 0..8 {
                let at = start + first_sample + 4 * (8 * i as u64 + bit);
                // The level that the partner sees just before the sampling edge.
                assert_eq!(level(at - 1), byte >> bit & 1 != 0, "{mode:#x} {i} {bit}");
            }
        }
    }
}
