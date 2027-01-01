use super::*;
use mimop::components::i2c_bus::{Event::*, Reply};

fn listener() -> AvrTwi {
    let mut t = AvrTwi::new();
    t.io_write(0xba, 0x21);
    t.io_write(0xbd, 3);
    assert_eq!(t.io_read(0xbd), Some(2));
    t.io_write(0xbc, 0xc5);
    t
}
fn check(t: &AvrTwi, status: u8) {
    assert_eq!(t.io_read(0xb9), Some(status));
    assert_ne!(t.io_read(0xbc).unwrap() & 0x80, 0);
    assert!(t.pending_irq());
}
#[test]
fn receiver() {
    for (addr, sla, data) in [(17, 0x60, 0x80), (0, 0x70, 0x90)] {
        for ack in [true, false] {
            let mut t = listener();
            assert_eq!(t.slave_event(Address(addr, false)), Reply::Ack);
            check(&t, sla);
            t.io_write(0xbc, if ack { 0xc5 } else { 0x85 });
            assert!(!t.pending_irq());
            assert_eq!(
                t.slave_event(Write(42)),
                if ack { Reply::Ack } else { Reply::Nack }
            );
            check(&t, data + if ack { 0 } else { 8 });
            assert_eq!(t.io_read(0xbb), Some(42));
            t.io_write(0xbc, 0xc5);
            t.slave_event(Stop);
            if ack {
                check(&t, 0xa0)
            } else {
                assert!(!t.twint())
            }
        }
    }
}
#[test]
fn matching_and_collision() {
    let mut t = listener();
    t.io_write(0xba, 0);
    t.io_write(0xbb, 3);
    assert_eq!(t.io_read(0xbb), Some(255));
    assert_eq!(t.io_read(0xbc), Some(0x4d));
    assert_eq!(t.slave_event(Address(0, false)), Reply::Nack);
    t.io_write(0xba, 0x21);
    assert_eq!(t.slave_event(Address(18, false)), Reply::Nack);
    t.io_write(0xbc, 0x85);
    assert_eq!(t.slave_event(Address(16, true)), Reply::Nack);
    t.io_write(0xbc, 0xc5);
    assert_eq!(t.slave_event(Address(16, true)), Reply::Ack);
    t.io_write(0xbb, 4);
    assert_eq!(t.io_read(0xbc), Some(0xc5));
}
#[test]
fn transmitter() {
    for (more, ack, status) in [
        (true, true, 0xb8),
        (true, false, 0xc0),
        (false, true, 0xc8),
        (false, false, 0xc0),
    ] {
        let mut t = listener();
        assert_eq!(t.slave_event(Address(16, true)), Reply::Ack);
        check(&t, 0xa8);
        t.io_write(0xbb, 42);
        t.io_write(0xbc, if more { 0xc5 } else { 0x85 });
        assert_eq!(t.slave_event(Read), Reply::Byte(42));
        t.slave_event(Ack(ack));
        check(&t, status);
    }
}
#[test]
fn exceptional_states() {
    for (winner, status) in [(0x20, 0x68), (0, 0x78), (0x21, 0xb0), (0x24, 0x38)] {
        let mut t = listener();
        t.io_write(0xbc, 0xe5);
        t.advance(16, &mut EmptyBus);
        t.arbitration_lost(Some(winner));
        check(&t, status);
    }
    let mut t = listener();
    t.bus_error();
    check(&t, 0);
    t.io_write(0xbc, 0xd5);
    assert_eq!(t.io_read(0xbc), Some(0x45));
    assert_eq!(t.status(), 0xf8);
}

#[test]
fn bitrate_and_prescaler_set_phase_lengths() {
    for (br, ps, period) in [
        (0, 0, 16),
        (72, 0, 160),
        (18, 1, 160),
        (10, 2, 336),
        (255, 3, 32656),
    ] {
        let mut t = AvrTwi::new();
        t.io_write(0xb8, br);
        t.io_write(0xb9, ps);
        for (ctrl, clocks, status) in [(0xa5, 1, 8), (0x85, 9, 0x20), (0x95, 1, 0xf8)] {
            if clocks == 9 {
                t.io_write(0xbb, 0x20);
            }
            t.io_write(0xbc, ctrl);
            assert_eq!(t.next_event_in(), period * clocks);
            assert!(!t.advance(period * clocks - 1, &mut EmptyBus));
            assert_eq!(t.io_read(0xb9), Some(0xf8 | ps));
            assert_eq!(t.tick(&mut EmptyBus), status != 0xf8);
            assert_eq!(t.io_read(0xb9), Some(status | ps));
        }
    }
}

// DS40002061B §22.8 and §22.7, slave receiver and transmitter status tables.
#[test]
fn simultaneous_masters() {
    for (address, read, status) in [(16, 0, 0x68), (0, 0, 0x78), (16, 1, 0xb0), (18, 0, 0x38)] {
        for host_first in [false, true] {
            let mut t = listener();
            let host = |t: &mut AvrTwi| {
                t.i2c_transfer(mimop::board_io::I2cTransfer {
                    bus: 0,
                    address,
                    read,
                    write: vec![],
                    restart: false,
                    hz: 100_000,
                })
                .unwrap()
            };
            if host_first {
                host(&mut t);
            }
            t.io_write(0xbc, 0xe5);
            if !host_first {
                host(&mut t);
            }
            t.advance(t.next_event_in(), &mut EmptyBus);
            check(&t, 8);
            t.io_write(0xbb, 0x80);
            t.io_write(0xbc, 0xc5);
            t.advance(3, &mut EmptyBus);
            let mut sys = crate::system::Atmega328pSystem::new();
            sys.twi = t;
            let mut t = sys.fork().unwrap().twi;
            t.advance(t.next_event_in(), &mut EmptyBus);
            check(&t, status);
        }
    }
}

// DS40002061B §22.8. The losing data byte never reaches the target.
#[test]
fn data_arbitration() {
    for (avr, host, lost) in [(0x80, 0x7f, true), (0x7f, 0x80, false)] {
        let mut t = listener();
        let mut target = MemSlave::new(42, vec![0; 256]);
        t.io_write(0xbc, 0xe5);
        t.i2c_transfer(mimop::board_io::I2cTransfer {
            bus: 0,
            address: 42,
            write: vec![host],
            read: 0,
            restart: false,
            hz: 100000,
        })
        .unwrap();
        for (byte, status) in [(84, 8), (avr, 0x18)] {
            t.advance(t.next_event_in(), &mut target);
            check(&t, status);
            t.io_write(0xbb, byte);
            t.io_write(0xbc, 0xc5);
        }
        t.advance(t.next_event_in(), &mut target);
        check(&t, if lost { 0x38 } else { 0x28 });
        assert_eq!(target.written, [0x7f]);
    }
}

// DS40002061B §22.4, Fig 22-7. The slow master loses on the MSB.
#[test]
fn synchronized_until_first_difference() {
    let mut t = listener();
    t.io_write(0xb8, 72);
    t.io_write(0xbc, 0xe5);
    t.i2c_transfer(mimop::board_io::I2cTransfer {
        bus: 0,
        address: 16,
        write: vec![1],
        read: 0,
        restart: false,
        hz: 400_000,
    })
    .unwrap();
    assert_eq!(t.next_event_in(), 100);
    t.advance(100, &mut EmptyBus);
    t.io_write(0xbb, 0x80);
    t.io_write(0xbc, 0xc5);
    assert_eq!(t.next_event_in(), 100 + 8 * 40);
    t.advance(420, &mut EmptyBus);
    check(&t, 0x68);
    t.io_write(0xbc, 0xc5);
    assert_eq!(t.next_event_in(), 360);
}

// DS40002061B §22.4. A receiver sending NACK loses to one sending ACK.
#[test]
fn simultaneous_readers() {
    struct Target(Vec<bool>);
    impl I2cBus for Target {
        fn on_address_read(&mut self, _: u8) -> TwiResponse {
            TwiResponse::Ack
        }
        fn on_address_write(&mut self, _: u8) -> TwiResponse {
            unreachable!()
        }
        fn on_data_write(&mut self, _: u8) -> TwiResponse {
            unreachable!()
        }
        fn on_data_read(&mut self, ack: bool) -> u8 {
            self.0.push(ack);
            42
        }
    }
    let mut t = AvrTwi::new();
    let mut target = Target(vec![]);
    for read in [1, 2] {
        t.i2c_transfer(mimop::board_io::I2cTransfer {
            bus: 0,
            address: 42,
            write: vec![],
            read,
            restart: false,
            hz: 100_000,
        })
        .unwrap();
    }
    t.advance(10000, &mut target);
    assert_eq!(target.0, [true, false]);
    assert_eq!(t.take_i2c_result().unwrap().bytes, [42]);
    assert_eq!(t.take_i2c_result().unwrap().bytes, [42, 42]);
}

// DS80000855 TWI setup after ACK, DS40002061B slave transmitter status 0xA8.
#[test]
fn setup_after_ack() {
    use crate::{errata::REGISTRY, system::Atmega328pSystem};
    use mimop::{errata::*, state::SaveState, time::Tick};
    for on in [true, false] {
        for delay in [false, true] {
            let mut s =
                Atmega328pSystem::with_errata(ErrataConfig::new(REGISTRY.default).with_override(
                    "ATMEGA328P-TWI-SETUP",
                    if on {
                        Override::ForceOn
                    } else {
                        Override::ForceOff
                    },
                ))
                .unwrap();
            let mut program = vec![0x9300u16, 0xbb];
            if delay {
                program.push(0)
            }
            program.extend([0x9310, 0xbc, 0xcfff]);
            s.load_flash(
                0,
                &program
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            );
            s.cpu.r[16] = 42;
            s.cpu.r[17] = 0xc5;
            s.twi = listener();
            assert_eq!(s.twi.slave_event(Address(16, true)), Reply::Ack);
            s.step_one();
            let mut b = Atmega328pSystem::new();
            b.restore_state(&s.save_state().unwrap()).unwrap();
            b.run_until(Tick(10));
            while s.current_tick < Tick(10) {
                s.step_one();
            }
            assert_eq!(s.silicon.warned, on && !delay);
            assert_eq!(s.save_state().unwrap(), b.save_state().unwrap());
        }
    }
}
