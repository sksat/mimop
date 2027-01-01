use mimop_ch32x035::*;
fn firmware(name: &str) -> Option<System> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        mimop_testkit::toolchain::require_toolchain_or_skip("missing ch32-hal");
        return None;
    }
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let out = std::process::Command::new("sh")
            .arg("tests/firmware/check.sh")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    });
    let elf = std::fs::read(
        root.join("target/riscv32imc-unknown-none-elf/debug")
            .join(name),
    )
    .unwrap();
    Some(System::load(&elf).unwrap())
}

#[test]
fn blinky() {
    let Some(mut s) = firmware("blinky") else {
        return;
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let elf = std::fs::read(root.join("target/riscv32imc-unknown-none-elf/debug/blinky")).unwrap();
    let mut bad = elf.clone();
    bad[24] = 1;
    assert!(System::load(&bad).is_err());
    bad = elf.clone();
    bad[18] = 40;
    assert!(System::load(&bad).is_err());

    let fixture: toml::Table = include_str!("firmware/expected.toml").parse().unwrap();
    let expected = &fixture["blinky"];
    let mut stepped = s.clone();
    for _ in 0..250000 {
        stepped.step_one().unwrap();
    }
    s.run_until(stepped.now).unwrap();
    assert_eq!(s, stepped);
    let checkpoint = s.save();
    s.run_until(3_000_000).unwrap();
    let mut replay = System::restore(checkpoint);
    for end in (1_500_000..3_000_000).step_by(777) {
        replay.run_until(end).unwrap();
    }
    replay.run_until(3_000_000).unwrap();
    assert_eq!(s, replay);
    s.run_until(210_000_000).unwrap();
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 12 && e.state.output_enabled)
        .map(|e| (e.tick, e.state.high))
        .collect();
    // Enabling the output low precedes the first level transition.
    assert_eq!(edges.first().map(|e| e.1), Some(false));
    let edges = &edges[1..];
    eprintln!("{edges:?}");
    while stepped.now < 210_000_000 {
        stepped.step_one().unwrap()
    }
    assert_eq!(s, stepped);
    assert_eq!(
        edges.iter().map(|e| e.1).collect::<Vec<_>>(),
        expected["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_bool().unwrap())
            .collect::<Vec<_>>(),
        "{edges:?}"
    );
    for pair in edges.windows(2) {
        assert!(
            (pair[1].0 - pair[0].0)
                .abs_diff(expected["interval_ticks"].as_integer().unwrap() as u64)
                < 48000,
            "{edges:?}"
        );
    }
}

#[test]
fn exti_firmware() {
    let Some(mut s) = firmware("exti") else {
        return;
    };
    s.run_until(1_000_000).unwrap();
    for high in [true, false] {
        s.drive_pad(PortId::C, 3, if high { Drive::High } else { Drive::Low })
            .unwrap();
        s.run_until(s.now + 500_000).unwrap();
        assert_eq!(
            s.pad(PortId::B, 12).unwrap(),
            Pad {
                high,
                output_enabled: true
            }
        );
    }
}

fn decode_tx(s: &System) -> Vec<(u64, u8)> {
    decode_pin(s, PortId::C, 17)
}
fn decode_pin(s: &System, port: PortId, pin: usize) -> Vec<(u64, u8)> {
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == port && e.pin == pin && e.state.output_enabled)
        .collect();
    let mut data = vec![];
    let mut next = 0;
    for edge in &edges {
        if edge.tick < next || edge.state.high {
            continue;
        }
        let period = edge.uart_bit_ticks.unwrap_or(417);
        let sample = |i: u64| {
            edges
                .iter()
                .rev()
                .find(|e| e.tick <= edge.tick + period * i + period / 2)
                .unwrap()
                .state
                .high
        };
        let byte = (0..8).fold(0, |v, i| v | ((sample(i + 1) as u8) << i));
        assert!(sample(9));
        data.push((edge.tick, byte));
        next = edge.tick + period * 10;
    }
    data
}

#[test]
fn uart_firmware() {
    let Some(mut echo) = firmware("uart_echo") else {
        return;
    };
    echo.drive_pad(PortId::C, 16, Drive::High).unwrap();
    echo.run_until(605_000).unwrap();
    echo = System::from_state(&echo.save_state().unwrap()).unwrap();
    echo.run_until(1_000_000).unwrap();
    let tx = |s: &System| decode_tx(s).iter().map(|e| e.1).collect::<Vec<_>>();
    assert_eq!(tx(&echo), b"ready!\r\n");
    for byte in b"azA1\r" {
        let frame = (*byte as u16) << 1 | 1 << 9;
        for bit in 0..10 {
            echo.drive_pad(
                PortId::C,
                16,
                if frame & (1 << bit) == 0 {
                    Drive::Low
                } else {
                    Drive::High
                },
            )
            .unwrap();
            echo.run_until(echo.now + 417).unwrap();
        }
        echo.run_until(echo.now + 20000).unwrap();
    }
    assert_eq!(tx(&echo), b"ready!\r\nAZA1\r\n");
    let mut uart = firmware("uart_tx").unwrap();
    uart.run_until(148_000_000).unwrap();
    assert_eq!(tx(&uart), b"Hello from ch32-hal\r\n".repeat(3));
    let frames = decode_tx(&uart);
    for pair in frames
        .as_chunks::<{ b"Hello from ch32-hal\r\n".len() }>()
        .0
        .windows(2)
    {
        assert!((pair[1][0].0 - pair[0][0].0).abs_diff(48_000_000) < 150_000);
    }
}

#[test]
fn pwm() {
    let Some(mut s) = firmware("blinky_pwm") else {
        return;
    };
    let mut log = Vec::new();
    for tick in (10000..=2500000).step_by(10000) {
        s.run_until(tick).unwrap();
        if let Some(bytes) = s.take_sdi() {
            log.extend(bytes)
        }
    }
    assert!(String::from_utf8(log).unwrap().contains("max duty"));
    let rising: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 12 && e.state.high)
        .map(|e| e.tick)
        .collect();
    assert!(rising.len() > 10, "{rising:?}");
    assert_eq!(rising[5] - rising[4], 48000);
}

#[test]
fn hardware_i2c() {
    use mimop::components::i2c_target::I2cComponent;
    let Some(mut s) = firmware("hardware_i2c") else {
        return;
    };
    s.i2c1().attach(I2cComponent::register_file(0x50));
    s.run_until(1000000).unwrap();
    let I2cComponent::RegisterFile { regs, .. } = &s.i2c1().components()[0] else {
        panic!()
    };
    assert_eq!(regs[3], 42);
    assert_eq!(s.peek(0x20003000, 1), Some(42));
}

#[test]
fn lcd() {
    let Some(mut s) = firmware("spi-lcd-st7735") else {
        return;
    };
    for tick in (50000..=30000000).step_by(50000) {
        s.run_until(tick).unwrap();
        s.take_sdi();
        if s.spi_frames() > 10 {
            return;
        }
    }
    panic!("no LCD traffic");
}

#[test]
fn adc() {
    let Some(mut s) = firmware("adc") else { return };
    s.set_adc_mv(0, 1650).unwrap();
    s.run_until(200000).unwrap();
    assert_eq!(s.peek(0x20003000, 2), Some(2048));
}

#[test]
fn flash() {
    let Some(mut s) = firmware("flash") else {
        return;
    };
    s.run_until(26_000_000).unwrap();
    for addr in [0x8000, 0x08008000] {
        for i in 0..256 {
            assert_eq!(s.peek(addr + i, 1), Some(255));
            assert_eq!(s.peek(addr + 256 + i, 1), Some(i as u64));
        }
    }
}

#[test]
fn watchdogs() {
    let Some(mut s) = firmware("watchdogs") else {
        return;
    };
    s.run_until(600000).unwrap();
    assert_eq!(s.peek(0x20003000, 4).unwrap() >> 29 & 3, 3);
}

#[test]
fn uart_format() {
    let Some(mut s) = firmware("uart_format") else {
        return;
    };
    s.run_until(200000).unwrap();
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 10 && e.uart_bit_ticks.is_some())
        .collect();
    let falling: Vec<_> = edges.iter().filter(|e| !e.state.high).collect();
    assert_eq!(falling.len(), 2);
    let bit = falling[0].uart_bit_ticks.unwrap();
    let gap = falling[1].tick - falling[0].tick;
    assert!((12 * bit..13 * bit).contains(&gap));
    assert!(
        edges
            .iter()
            .any(|e| e.state.high && e.tick == falling[0].tick + 8 * bit)
    );
}

#[test]
fn capture_dma() {
    use mimop::components::{i2c_target::I2cComponent, spi_target::SpiComponent};
    let Some(mut s) = firmware("capture_dma") else {
        return;
    };
    s.spi1().attach(SpiComponent::Loopback, None);
    s.i2c1().attach(I2cComponent::register_file(0x50));
    s.run_until(500000).unwrap();
    s.drive_pad(PortId::B, 9, Drive::High).unwrap();
    s.run_until(550000).unwrap();
    assert_eq!(s.peek(0x20003000, 4), Some(0x2c21160b));
    assert_eq!(s.peek(0x20003004, 4), Some(0x2c21160b));
    assert_ne!(s.peek(0x20003008, 4), Some(0));
    assert_eq!(s.peek(0x2000300c, 4), Some(0xfedc89ab));
}

#[test]
fn xw() {
    let Some(mut s) = firmware("xw") else { return };
    s.run_until(200000).unwrap();
    assert_eq!(s.peek(0x20003000, 4), Some(0xab));
    assert_eq!(s.peek(0x20003004, 4), Some(0x89ab));
}

// CH32X035 RM §§12.2.3, 12.4.1, 12.4.13.
#[test]
fn repeated_down_pulse_and_encoder() {
    let Some(mut s) = firmware("timer_modes") else {
        return;
    };
    s.run_until(200_000).unwrap();
    assert_eq!(s.peek(0x20003000, 2), Some(127));
    assert_eq!(s.peek(0x20003002, 2).unwrap() & 1, 1);
    // RM table 12-2. Only the repetition update reaches TIM2.
    assert_eq!(s.peek(0x20003010, 2), Some(1));
    assert_eq!(s.peek(0x20003014, 2), Some(127));
    // RM §9.2.3. TIM1_UP on DMA1 channel 5.
    assert_eq!(s.peek(0x2000300c, 2), Some(127));
    // RM §§12.4.9, 12.4.18.
    assert_eq!(s.peek(0x20003006, 2), Some(0x8003));
    assert_eq!(s.peek(0x20003008, 2), Some(4));
    // RM table 12-1. Resume between quadrature transitions.
    s.drive_pad(PortId::B, 9, Drive::High).unwrap();
    s.step_one().unwrap();
    let mut replay = System::from_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..16 {
        s.step_one().unwrap();
    }
    replay.run_until(s.now).unwrap();
    let mut seed = 0x312bu32;
    for (pin, d) in [(10, Drive::High), (9, Drive::Low), (10, Drive::Low)] {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        s.drive_pad(PortId::B, pin, d).unwrap();
        replay.drive_pad(PortId::B, pin, d).unwrap();
        for _ in 0..100 + seed % 512 {
            s.step_one().unwrap();
        }
        replay.run_until(s.now).unwrap();
        assert_eq!(s, replay);
    }
    assert_eq!(s.peek(0x20003004, 2), Some(4));
}

// CH32X035 RM §§9.2.1–2, 9.3.3.
#[test]
fn dma_copy() {
    let Some(mut s) = firmware("dma_copy") else {
        return;
    };
    s.run_until(200_000).unwrap();
    for (i, word) in [0x98765432, 0x12345678, 0xdeadbeef, 0x87654321]
        .into_iter()
        .enumerate()
    {
        assert_eq!(s.peek(0x20003000 + 4 * i as u32, 4), Some(word));
    }
}

// CH32X035 RM §§10.2.2–4. DMA receives regular ranks only.
#[test]
fn adc_scan() {
    let Some(mut s) = firmware("adc_scan") else {
        return;
    };
    s.set_adc_mv(0, 1650).unwrap();
    s.set_adc_mv(1, 3300).unwrap();
    s.run_until(200000).unwrap();
    assert_eq!(s.peek(0x20003000, 4), Some(0x08000fff));
    assert_eq!(s.peek(0x20003004, 4), Some(0x08000fff));
    assert_eq!(s.peek(0x20003008, 4), Some(1489));
}

// CH32X035 RM §§9.2.3, 16.2, 16.3. Hardware NSS selects one circular DMA burst.
#[test]
fn spi_slave() {
    use mimop::board_io::{BoardInput, SpiTransfer};
    struct Test;
    impl board::Wiring for Test {
        const ID: &'static str = "test";
        const LED_PIN: u8 = 4;
    }
    let Some(mut s) = firmware("spi_slave") else {
        return;
    };
    s.drive_pad(PortId::A, 4, Drive::Low).unwrap();
    s.run_until(200000).unwrap();
    s.drive_pad(PortId::A, 4, Drive::Floating).unwrap();
    s.run_until(210000).unwrap();
    let mut b = board::Board::<Test>::new();
    *b.soc_mut() = s;
    b.spi_transfer(SpiTransfer {
        bus: 1,
        words: vec![9, 8, 7, 6],
        hz: 100000,
    })
    .unwrap();
    b.soc_mut().run_until(211000).unwrap();
    let mut r = System::from_state(&b.soc_mut().save_state().unwrap()).unwrap();
    let mut seed = 189u32;
    for _ in 0..150 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let s = b.soc_mut();
        for _ in 0..1 + seed % 256 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(*s, r);
    }
    assert_eq!(
        b.take_spi_result().unwrap().words,
        vec![Some(1), Some(2), Some(3), Some(4)]
    );
    assert_eq!(b.soc_mut().peek(0x20003000, 4), Some(0x06070809));
}

// CH32X035 RM §§15.3–5, 15.9.3–7.
#[test]
fn i2c_slave() {
    use mimop::board_io::{BoardInput, I2cTransfer};
    struct Test;
    impl board::Wiring for Test {
        const ID: &'static str = "test";
        const LED_PIN: u8 = 4;
    }
    let Some(mut s) = firmware("i2c_slave") else {
        return;
    };
    s.run_until(200000).unwrap();
    let mut b = board::Board::<Test>::new();
    *b.soc_mut() = s;
    for address in [0x37, 0x38, 0] {
        b.i2c_transfer(I2cTransfer {
            bus: 1,
            address,
            write: vec![9, address],
            read: 0,
            hz: 100000,
            restart: false,
        })
        .unwrap();
        for _ in 0..7000 {
            b.soc_mut().step_one().unwrap();
        }
        let mut r = System::from_state(&b.soc_mut().save_state().unwrap()).unwrap();
        let mut seed = 189u32;
        for _ in 0..100 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let s = b.soc_mut();
            for _ in 0..1 + seed % 256 {
                s.step_one().unwrap();
            }
            r.run_until(s.now).unwrap();
            assert_eq!(*s, r);
        }
        assert_eq!(b.take_i2c_result().unwrap().acks, vec![true; 3]);
        assert_eq!(
            b.soc_mut().peek(0x20003000, 2),
            Some(9 + 256 * u64::from(address))
        );
    }
    b.i2c_transfer(I2cTransfer {
        bus: 1,
        address: 0x37,
        write: vec![],
        read: 2,
        hz: 100000,
        restart: false,
    })
    .unwrap();
    let end = b.soc_mut().now + 25000;
    b.soc_mut().run_until(end).unwrap();
    assert_eq!(b.take_i2c_result().unwrap().bytes, [0x12, 0x34]);
    // RM §15.9.1. POS delays PEC until the second byte.
    b.i2c_transfer(I2cTransfer {
        bus: 1,
        address: 0x7a,
        write: vec![0x34, 0x12, 20],
        read: 0,
        hz: 100000,
        restart: false,
    })
    .unwrap();
    let end = b.soc_mut().now + 50000;
    b.soc_mut().run_until(end).unwrap();
    assert_eq!(b.take_i2c_result().unwrap().acks, [true; 4]);
    assert_eq!(b.soc_mut().peek(0x20003004, 2), Some(0x1412));
}

// CH32X035 RM §14.10.5. Nine data/parity bits plus start and a half stop.
#[test]
fn uart_half() {
    let Some(mut s) = firmware("uart_half") else {
        return;
    };
    s.run_until(200000).unwrap();
    let edges: Vec<_> = s
        .pad_edges()
        .iter()
        .filter(|e| {
            e.port == PortId::B && e.pin == 10 && !e.state.high && e.uart_bit_ticks.is_some()
        })
        .collect();
    assert_eq!(edges.len(), 2);
    let bit = edges[0].uart_bit_ticks.unwrap();
    // blocking_write polls TC before writing the next byte.
    let gap = edges[1].tick - edges[0].tick;
    assert!(((21 * bit).div_ceil(2)..11 * bit).contains(&gap));
}

// CH32X035 RM §§14.10.1, 14.10.6. A high nCTS holds a queued byte.
#[test]
fn uart_flow() {
    let Some(mut s) = firmware("uart_flow") else {
        return;
    };
    s.drive_pad(PortId::C, 16, Drive::High).unwrap();
    s.run_until(100000).unwrap();
    assert!(!s.pad_edges().iter().any(|e| e.port == PortId::B
        && e.pin == 10
        && !e.state.high
        && e.uart_bit_ticks.is_some()));
    s.drive_pad(PortId::C, 16, Drive::Low).unwrap();
    s.run_until(150000).unwrap();
    assert_eq!(
        decode_pin(&s, PortId::B, 10)
            .iter()
            .map(|x| x.1)
            .collect::<Vec<_>>(),
        [0x55, 0xaa]
    );
}

// RM §20.4.3.
#[test]
fn sector() {
    let Some(mut s) = firmware("sector") else {
        return;
    };
    s.run_until(2_000_000).unwrap();
    assert_eq!(s.peek(0x20003000, 4), Some(0xb020));
    // RM §§20.5.2–3. WRPR2 bit 4 covers the sector at 0xa000.
    assert_eq!(s.peek(0x20003004, 4), Some(0xb010));
    assert_eq!(s.peek(0x20003008, 4), Some(0x3412));
}

// RM §§2.3.4–5 and 4.2.
#[test]
fn standby() {
    let Some(mut s) = firmware("standby") else {
        return;
    };
    s.run_until(2_000_000).unwrap();
    assert_eq!(s.peek(0x20003000, 4), Some(1 << 27));
}

// RM table 18-2, §§18.2.2.18–20. Isochronous packets have no ACK phase.
#[test]
fn usb_ep4() {
    use mimop::usb::{Answer, Kind, Packet, Pid, Token};
    let Some(mut s) = firmware("usb_ep4") else {
        return;
    };
    s.run_until(200000).unwrap();
    let p = Packet::new(&[42]).unwrap();
    let t = Token {
        address: 0,
        ep: 4,
        kind: Kind::Out(Pid::Data0, p),
    };
    assert_eq!(s.usb_isochronous(t).unwrap(), Answer::Silent);
    let mut r = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 2222u32;
    for _ in 0..10 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 131 {
            s.step_one().unwrap();
        }
        r.run_until(s.now).unwrap();
        assert_eq!(s, r);
    }
    assert_eq!(
        s.usb_isochronous(Token {
            kind: Kind::In,
            ..t
        })
        .unwrap(),
        Answer::Data(Pid::Data0, p)
    );
    s.usb_suspend(true).unwrap();
    s.run_until(s.now + 512).unwrap();
    assert!(s.usb_wakeup_asserted());
    s.usb_suspend(false).unwrap();
    s.run_until(s.now + 512).unwrap();
    assert!(!s.usb_wakeup_asserted());
}

// RM §§14.6–7, 14.10.7.
#[test]
fn uart_card() {
    let Some(mut s) = firmware("uart_card") else {
        return;
    };
    s.drive_pad(PortId::B, 10, Drive::PullUp).unwrap();
    s.run_until(200000).unwrap();
    assert_eq!(s.peek(0x20003000, 2), Some(192));
    assert!(
        s.pad_edges()
            .iter()
            .filter(|e| e.port == PortId::B && e.pin == 9)
            .count()
            > 140
    );
    // RM §14.7. The SIR receiver idles high.
    s.drive_pad(PortId::B, 11, Drive::High).unwrap();
    for bit in 0..10 {
        let high = bit == 9 || (bit > 0 && 0xa6 & (1 << (bit - 1)) != 0);
        s.drive_pad(PortId::B, 11, if high { Drive::High } else { Drive::Low })
            .unwrap();
        for _ in 0..32 {
            s.step_one().unwrap();
        }
    }
    s.run_until(s.now + 10000).unwrap();
    assert_eq!(s.peek(0x20003002, 2), Some(0xa6));
}

// RM §§3.2.2 and 10.3.15.
#[test]
fn adc_reset() {
    for (mv, boots) in [(1650, 1), (3300, 2)] {
        let Some(mut s) = firmware("adc_reset") else {
            return;
        };
        s.set_adc_mv(0, mv).unwrap();
        s.run_until(200000).unwrap();
        assert_eq!(s.peek(0x20003000, 4), Some(boots));
    }
}
