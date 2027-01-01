use mimop::board::Board;
use mimop::board_io::{BoardInput, BoardSignals};
use mimop::bus::BusAccessor;
use mimop::state::{SaveState, StateError};
use mimop_nucleo_l476rg::NucleoL476rg;

#[test]
fn observed_step_matches_plain_step_and_reports_retirement() {
    use mimop::exec_observe::{ExecEvent, RecordingObserver};
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let mut plain = NucleoL476rg::new();
    let mut observed = NucleoL476rg::new();
    for board in [&mut plain, &mut observed] {
        board.soc_mut().bus_mut().load_flash(0, &image);
        board.soc_mut().reset().unwrap();
    }
    let mut obs = RecordingObserver::default();
    for _ in 0..3 {
        assert_eq!(
            plain.step_one(),
            observed.step_one_observed(&mut obs).unwrap()
        );
    }
    assert_eq!(plain.snapshot(), observed.snapshot());
    assert!(obs.events.iter().any(|event| matches!(
        event,
        ExecEvent::Retired {
            pc: 0x0800_0040,
            ..
        }
    )));
}

#[test]
fn pin_names_follow_bonded_pads() {
    let mut b = NucleoL476rg::new();
    let pads = ((1u64 << 48) - 1) | (1 << 50);
    assert_eq!(b.input_capabilities().gpio_drive_mask, pads);
    for pin in 0..64 {
        let bonded = pads & (1 << pin) != 0;
        assert_eq!(b.pin_by_name(&b.pin_label(pin)), bonded.then_some(pin));
        assert_eq!(b.drive_gpio(pin, Some(true)).is_ok(), bonded);
    }
    for pin in ["PD0", "PD10", "PD15", "gpio55", "gpio63", "PH2"] {
        assert_eq!(b.pin_by_name(pin), None, "{pin}");
    }
    for (pin, index) in [("PD2", 50), ("gpio50", 50), ("PC15", 47)] {
        assert_eq!(b.pin_by_name(pin), Some(index), "{pin}");
    }
    // DS10198, Pinouts and pin description, LQFP64 column.
    for index in 112..114 {
        let name = format!("PH{}", index - 112);
        assert_eq!(b.pin_by_name(&name), Some(index));
        assert_eq!(b.pin_label(index), name);
        b.drive_gpio(index, Some(true)).unwrap();
        assert_ne!(b.external_gpio_upper().level & (1 << (index - 64)), 0);
    }
}

#[test]
fn um1724_fixed_wires_and_state_round_trip() {
    let mut board = NucleoL476rg::new();
    assert_eq!(board.board_name(), "nucleo-l476rg");
    assert_eq!(board.sys_clk_hz(), 4_000_000);
    assert_eq!(board.pin_by_name("LD2"), Some(5));
    assert_eq!(board.pin_by_name("B1"), Some(45));
    assert_eq!(board.pin_by_name("VCP_TX"), Some(2));
    assert_eq!(board.pin_by_name("VCP_RX"), Some(3));
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x4002_104c, 1 << 2)
        .unwrap();
    let moder = board
        .soc()
        .bus()
        .gpio(mimop_stm32l476::gpio::PortId::C)
        .config(0);
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x4800_0800, moder & !(3 << 26))
        .unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_ne!(
        board.soc_mut().cpu_read32(0x4800_0810).unwrap() & (1 << 13),
        0
    );
    board.set_button("B1", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_eq!(
        board.soc_mut().cpu_read32(0x4800_0810).unwrap() & (1 << 13),
        0
    );
    let saved = board.save_state().unwrap();
    let mut restored = NucleoL476rg::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.snapshot(), board.snapshot());
    assert!(matches!(
        restored.restore_state(&[]),
        Err(StateError::Truncated) | Err(StateError::BadMagic)
    ));
    assert!(matches!(
        board.push_uart_rx_paced(1, b'x'),
        mimop::board::UartRxAccept::UnknownPort
    ));
}

#[test]
fn usart2_rx_is_routed_from_pa3_af7() {
    let mut board = NucleoL476rg::new();
    let bus = board.soc_mut().bus_mut();
    bus.write32(&(), 0x4002_104c, 1).unwrap();
    bus.write32(&(), 0x4002_1058, 1 << 17).unwrap();
    let moder = bus.gpio(mimop_stm32l476::gpio::PortId::A).config(0);
    bus.write32(&(), 0x4800_0000, (moder & !(3 << 6)) | (2 << 6))
        .unwrap();
    bus.write32(&(), 0x4800_0020, 7 << 12).unwrap();
    bus.write32(&(), 0x4000_440c, 35).unwrap();
    bus.write32(&(), 0x4000_4400, 5).unwrap();
    assert!(matches!(
        board.push_uart_rx_paced(0, b'X'),
        mimop::board::UartRxAccept::Accepted {
            due_tick: Some(350)
        }
    ));
    board.soc_mut().bus_mut().sync(mimop::time::Tick(350));
    assert_ne!(
        board.soc_mut().bus_mut().read32(&(), 0x4000_441c).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc_mut().bus_mut().read32(&(), 0x4000_4424).unwrap() & 255,
        u32::from(b'X')
    );
}

#[test]
fn rtt_spans_the_contiguous_alias() {
    let mut board = NucleoL476rg::new();
    let rtt = board.rtt_capability().unwrap();
    assert_eq!(rtt.scan_range.sram_size, 128 * 1024);
    assert_eq!(rtt.memory.write_memory(0x20017fff, &[1, 2]), 2);
    assert_eq!(rtt.memory.write_memory(0x2001ffff, &[3, 4]), 1);
    assert_eq!(board.soc().peek(0x10000000, 1), Some(2));
}
