use mimop::board::Board as _;
use mimop::{board::*, state::SaveState, time::Tick};
use mimop_xiao_ch32x035::XiaoCh32x035 as Board;

fn boot() -> Option<Board> {
    firmware("xiao")
}
fn firmware(name: &str) -> Option<Board> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("third_party/ch32-hal/Cargo.toml").exists() {
        mimop_testkit::toolchain::require_toolchain_or_skip("missing ch32-hal");
        return None;
    }
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        assert!(
            std::process::Command::new("sh")
                .arg(root.join("soc/ch32x035/tests/firmware/check.sh"))
                .output()
                .unwrap()
                .status
                .success()
        )
    });
    let mut b = Board::new();
    b.load_elf(
        &std::fs::read(
            root.join("target/riscv32imc-unknown-none-elf/debug")
                .join(name),
        )
        .unwrap(),
    )
    .unwrap();
    Some(b)
}

#[test]
fn blink_and_buttons() {
    let Some(mut b) = boot() else { return };
    let mut edges = vec![];
    let mut led = b.led_states();
    for i in 1..=420 {
        b.run_until(Tick(i * 48000));
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        if led != b.led_states() {
            edges.push(i);
            led = b.led_states();
        }
    }
    assert!(edges.len() >= 3, "{edges:?}");
    for pair in edges.windows(2) {
        assert!((99..=101).contains(&(pair[1] - pair[0])), "{edges:?}")
    }
    for pressed in [true, false] {
        b.set_button("R", pressed).unwrap();
        b.run_until(Tick(b.current_tick().0 + 24000));
        assert_eq!(b.led_states(), LedStates::Single { on: pressed });
        b.set_button("B", pressed).unwrap();
        assert_eq!(b.gpio_pad_levels().unwrap() & (1 << 49) != 0, pressed);
    }
}

#[test]
fn echo_resume_and_step() {
    let Some(mut b) = boot() else { return };
    b.run_until(Tick(900000));
    assert_eq!(b.drain_uart_tx(0), b"XIAO\r\n", "{:?}", b.halt_reason());
    assert_eq!(b.pin_by_name("D6"), Some(26));
    assert_eq!(b.pin_by_name("D7"), Some(27));
    b.push_uart_rx(0, b'Z');
    b.run_until(Tick(902000));
    let mut copy = Board::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    for _ in 0..30000 {
        assert!(copy.step_one());
    }
    b.run_until(copy.current_tick());
    assert_eq!(b.save_state().unwrap(), copy.save_state().unwrap());
    assert_eq!(b.drain_uart_tx(0), b"Z");
}

#[test]
fn package_and_initial_state() {
    let mut board = Board::new();
    for (name, alias) in [("D15", "PB5"), ("PC17", "PC10"), ("PC16", "PC11")] {
        let pin = board.pin_by_name(name).unwrap();
        let other = board.pin_by_name(alias).unwrap();
        board.drive_gpio(pin, Some(true)).unwrap();
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << other), 0);
        board.drive_gpio(pin, None).unwrap();
    }
    let bytes = board.save_state().unwrap();
    Board::new().restore_state(&bytes).unwrap();
    assert!(
        board
            .load_firmware(b"UF2\n")
            .unwrap_err()
            .contains("RISC-V ELF")
    );
}

#[test]
fn entry_points() {
    // One executable PT_LOAD containing a self loop at entry.
    for base in [0u32, 0x08000000, 0x4000] {
        let mut elf = [0u8; 88];
        elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        for (at, value) in [
            (16, 2 | (243 << 16)),
            (20, 1),
            (24, base),
            (28, 52),
            (40, 52 | (32 << 16)),
            (44, 1),
            (52, 1),
            (56, 84),
            (60, base),
            (64, base),
            (68, 4),
            (72, 4),
            (76, 5),
            (80, 4),
            (84, 0x6f),
        ] {
            elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let mut board = Board::new();
        assert_eq!(board.load_elf(&elf).unwrap().entry_point, base);
        assert!(board.step_one());
        assert_eq!(board.cpu_registers().pc_byte_addr(), base);
    }
}

#[test]
fn uart_override_and_policies() {
    let Some(mut b) = boot() else { return };
    b.set_mmio_policy(MmioPolicy::Lenient).unwrap();
    b.set_op_limit_policy(OpLimitPolicy::Strict).unwrap();
    b.run_until(Tick(100000));
    b.set_uart_rx_baud_override(0, Some(9600));
    assert_eq!(
        b.push_uart_rx_paced(0, b'!'),
        UartRxAccept::Accepted {
            due_tick: Some(150000)
        }
    );
    let mut copy = Board::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    assert_eq!(copy.mmio_policy(), Some(MmioPolicy::Lenient));
    assert_eq!(copy.op_limit_policy(), Some(OpLimitPolicy::Strict));
    assert_eq!(
        copy.push_uart_rx_paced(0, b'?'),
        UartRxAccept::Accepted {
            due_tick: Some(200000)
        }
    );
}

#[test]
fn components_and_voltage_survive_restore() {
    use mimop::bus_component::{BusComponentModel::*, BusComponentSpec, BusSignal::*};
    let mut board = Board::new();
    board.set_adc_voltage(10, 3.8).unwrap();
    for (model, address, pins) in [
        (
            SpiLoopback,
            None,
            vec![
                (Sck, "D8".into()),
                (Mosi, "D10".into()),
                (Miso, "D9".into()),
            ],
        ),
        (
            I2cRegisterFile,
            Some(80),
            vec![(Scl, "PC19".into()), (Sda, "PC18".into())],
        ),
    ] {
        board
            .attach_bus_component(&BusComponentSpec {
                model,
                address,
                pins,
                instance: Some(1),
            })
            .unwrap();
    }
    let mut copy = Board::new();
    copy.restore_state(&board.save_state().unwrap()).unwrap();
    assert_eq!(copy.bus_components().len(), 2);
    assert_eq!(copy.host_adc_millivolts(10), Some(3800));
}

#[test]
fn hid_enumerates_without_a_serial_port() {
    for bin in ["embassy_hid_key", "embassy_hid_composite"] {
        let Some(mut b) = firmware(bin) else { return };
        b.usb().unwrap().set_cable(true);
        b.run_until(Tick(14_000_000));
        assert!(
            !b.is_halted(),
            "{bin} {} {:?}",
            b.debug_summary(),
            b.halt_reason()
        );
        assert_eq!(
            b.usb().unwrap().status(),
            mimop::usb::Status::NoCdc,
            "{bin} {}",
            b.debug_summary()
        );
    }
}

#[test]
fn usb_devices() {
    use mimop::usb::Status;
    for bin in ["usbd", "wch_cdc"] {
        let Some(mut b) = firmware(bin) else { return };
        b.usb().unwrap().set_cable(true);
        for end in [10_000_000, 21_000_000, 32_000_000] {
            b.run_until(Tick(end));
            assert!(
                !b.is_halted(),
                "{bin} {} {:?}",
                b.debug_summary(),
                b.halt_reason()
            );
            assert_eq!(
                b.usb().unwrap().status(),
                Status::Ready,
                "{bin} {}",
                b.debug_summary()
            );
            b.usb().unwrap().set_dtr(false);
            b.run_until(Tick(end + 200_000));
            let data: Vec<u8> = (0..if end == 21_000_000 { 64 } else { 193 }).collect();
            assert_eq!(b.usb().unwrap().send(&data), data.len());
            if bin == "wch_cdc" {
                b.run_until(Tick(end + 250_000));
                assert!(b.usb().unwrap().receive().is_empty());
            }
            b.usb().unwrap().set_dtr(true);
            let state = b.save_state().unwrap();
            let mut other = Board::new();
            other.restore_state(&state).unwrap();
            let start = b.current_tick().0;
            b.run_until(Tick(end + 800_000));
            for _ in 0..60_000 {
                assert!(other.step_one())
            }
            for tick in (start + 60_000..end + 800_000).step_by(17011) {
                other.run_until(Tick(tick))
            }
            other.run_until(Tick(end + 800_000));
            assert!(
                !b.is_halted(),
                "{bin} {} {:?}",
                b.debug_summary(),
                b.halt_reason()
            );
            assert!(b.save_state().unwrap() == other.save_state().unwrap());
            assert_eq!(
                b.usb().unwrap().receive(),
                data,
                "{bin} {}",
                b.debug_summary()
            );
            if end == 10_000_000 {
                b.usb().unwrap().set_cable(false);
                assert_eq!(b.usb().unwrap().status(), Status::Detached);
                b.run_until(Tick(end + 900_000));
                b.usb().unwrap().set_cable(true);
            } else if end == 21_000_000 {
                b.soc_mut().hart.pfic.reset_requested = true;
            }
        }
    }
}

// CH32X035 RM §14 single-wire half-duplex mode. Firmware echoes its own
// received byte through the HAL.
#[test]
fn half_duplex_readback() {
    let Some(mut b) = firmware("uart_wire") else {
        return;
    };
    b.run_until(Tick(200000));
    assert_eq!(b.drain_uart_tx(0), [0x55, 0x56]);
}

#[test]
fn firmware_lights_the_rgb_led() {
    use mimop::board_io::BoardSignals;
    let Some(mut b) = firmware("rgb_led") else {
        return;
    };
    let colour = |b: &Board| b.board_pixels().unwrap().rgb888.to_vec();
    assert!(b.strip_frame().is_none());
    b.run_until(Tick(500));
    assert_eq!(colour(&b), [0; 3]);
    let state = b.save_state().unwrap();
    let mut restored = Board::new();
    restored.restore_state(&state).unwrap();
    for mut b in [b, restored] {
        b.run_until(Tick(1_000_000));
        assert!(!b.is_halted(), "{}", b.debug_summary());
        assert_eq!(colour(&b), [0, 0, 255]);
    }
}
