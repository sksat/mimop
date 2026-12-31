use mimop::components::i2c_target::I2cComponent;
use mimop::{board_io::I2cTransfer, state::SaveState, time::Tick};

#[test]
fn mid_transfer_restore_matches_steps() {
    let mut s = spinning();
    s.periph
        .i2c_bus
        .port(0)
        .attach(I2cComponent::eeprom24(80, 256, 8, 1));
    s.periph
        .i2c_bus
        .input(
            0,
            125,
            I2cTransfer {
                bus: 0,
                address: 80,
                write: vec![3],
                read: 2,
                restart: true,
                hz: 31,
            },
        )
        .unwrap();
    for split in [1, 43, 81, 127, 170, 220] {
        s.run_until(Tick(split));
        let snapshot = s.save_state().unwrap();
        let mut stepped = System::new();
        stepped.restore_state(&snapshot).unwrap();
        for _ in split..250 {
            stepped.step_one();
        }
        let mut batch = System::new();
        batch.restore_state(&snapshot).unwrap();
        batch.run_until(Tick(250));
        assert_eq!(batch.periph.i2c_bus.result().unwrap().bytes, [255, 255]);
        stepped.periph.i2c_bus.result().unwrap();
        assert!(
            stepped.save_state().unwrap() == batch.save_state().unwrap(),
            "split {split}"
        );
    }
}

fn example(name: &str, expected: &str) {
    let Some(elf) =
        mimop_testkit::firmware::build_rp2350_pio(env!("CARGO_MANIFEST_DIR"), BOARD, name)
    else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    if matches!(name, "slave_mem_i2c" | "scan10") {
        s.periph.i2c_bus.wire([4, 5, 6, 7]).unwrap()
    } else {
        s.periph
            .i2c_bus
            .port(0)
            .attach(I2cComponent::eeprom24(80, 256, 8, 1));
    }
    let mut output = Vec::new();
    for i in 1..=250 {
        s.run_until(Tick(i * 100000));
        output.extend(s.periph.uart0.drain_tx());
        if String::from_utf8_lossy(&output).contains(expected) {
            return;
        }
    }
    panic!(
        "{}: {} at {:?}, {:?}, {:?}",
        name,
        String::from_utf8_lossy(&output),
        s.current_tick,
        s.halt_reason(),
        s.periph.i2c_bus
    );
}

#[test]
fn sdk_slave_mem() {
    example("slave_mem_i2c", "Read  at 0x05: ', I2C slave! - 0x00'")
}
#[test]
fn sdk_bus_scan() {
    example("bus_scan", "50 @  .  .")
}

// RP2040 §§4.3.6, 4.3.8 and RP2350 §§12.2.6, 12.2.8.
#[test]
fn restored_contention_matches_random_step_windows() {
    let mut seed = 0x1234abcd_u32;
    for _ in 0..12 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut s = spinning();
        let p = &mut s.periph;
        p.i2c_bus.port(0).attach(I2cComponent::register_file(85));
        p.i2c_bus
            .input(
                0,
                1900,
                I2cTransfer {
                    bus: 0,
                    address: 85,
                    write: vec![2, seed as u8],
                    read: 0,
                    restart: false,
                    hz: 100,
                },
            )
            .unwrap();
        master(&mut s).write(0x6c, 1);
        master(&mut s).write(0x10, 2);
        master(&mut s).write(0x10, 512 | ((seed >> 8) & 255));
        let mut bus = std::mem::take(&mut s.periph.i2c_bus);
        bus.sync(0, 0, master(&mut s), &mut Default::default());
        s.periph.i2c_bus = bus;
        let split = 1 + u64::from(seed % 530);
        s.run_until(Tick(split));
        let mut stepped = System::new();
        stepped.restore_state(&s.save_state().unwrap()).unwrap();
        for _ in split..600 {
            stepped.step_one();
        }
        s.run_until(Tick(600));
        assert_eq!(s.current_tick, Tick(600));
        assert_eq!(
            master(&mut s).read(0x80) & 4096 != 0,
            (seed >> 8) as u8 > seed as u8
        );
        assert!(
            stepped.save_state().unwrap() == s.save_state().unwrap(),
            "split {split}"
        );
    }
}
#[test]
fn sdk_ten_bit_scan() {
    example("scan10", "found 255 only");
}

fn host(s: &mut System, now: u64, address: u8, write: Vec<u8>, read: u32) {
    s.periph
        .i2c_bus
        .input(
            now,
            100,
            I2cTransfer {
                bus: 0,
                address,
                write,
                read,
                restart: true,
                hz: 10,
            },
        )
        .unwrap();
}

fn finish_gated(s: &mut System, split: u64) -> mimop::board_io::I2cResult {
    s.run_until(Tick(split));
    let mut slow = System::new();
    slow.restore_state(&s.save_state().unwrap()).unwrap();
    for _ in split..600 {
        slow.step_one();
    }
    s.run_until(Tick(600));
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    s.periph.i2c_bus.result().unwrap()
}

#[test]
fn gated_host_eeprom() {
    let mut s = spinning();
    gate(&mut s);
    s.periph
        .i2c_bus
        .port(0)
        .attach(I2cComponent::eeprom24(80, 256, 8, 1));
    host(&mut s, 0, 80, vec![3, 42], 0);
    s.run_until(Tick(300));
    assert_eq!(s.periph.i2c_bus.result().unwrap().acks, [true; 3]);
    host(&mut s, 300, 80, vec![3], 1);
    s.run_until(Tick(800));
    assert_eq!(s.periph.i2c_bus.result().unwrap().bytes, [42]);
}

#[test]
fn gated_target_misses_address_or_data() {
    for (at, expected) in [(0, vec![false]), (120, vec![true, false])] {
        let mut s = spinning();
        master(&mut s).write(0, 0x20);
        master(&mut s).write(0x6c, 1);
        host(&mut s, 0, 85, vec![3], 0);
        s.run_until(Tick(at));
        gate(&mut s);
        assert_eq!(finish_gated(&mut s, 150).acks, expected);
        assert_eq!(master(&mut s).rx_level(), 0);
    }
}

#[test]
fn gated_joined_peer_and_component() {
    let mut s = spinning();
    gate(&mut s);
    for pin in 0..4 {
        route(&mut s, pin);
    }
    s.periph.i2c_bus.wire([0, 1, 2, 3]).unwrap();
    s.periph
        .i2c_bus
        .port(1)
        .attach(I2cComponent::register_file(80));
    peer(&mut s).write(0, 0x20);
    peer(&mut s).write(0x6c, 1);
    host(&mut s, 0, 85, vec![2], 0);
    s.run_until(Tick(250));
    assert_eq!(s.periph.i2c_bus.result().unwrap().acks, [true, true]);
    assert_eq!(peer(&mut s).rx_level(), 1);
    host(&mut s, 250, 80, vec![2], 0);
    assert_eq!(finish_gated(&mut s, 390).acks, [true, true]);
}
