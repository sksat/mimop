use mimop::{
    board::{Board, LedStates},
    board_io::{BoardInput, BoardSignals},
    bus::BusAccessor,
    state::SaveState,
    time::Tick,
};
use mimop_nrf52840::Wiring;
use mimop_nrf52840_dongle::{Nrf52840Dongle, Nrf52840DongleWiring};
use proptest::prelude::*;

fn vector_image(base: u32) -> Vec<u8> {
    let mut elf = vec![0u8; 94];
    elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    elf[16..18].copy_from_slice(&2u16.to_le_bytes());
    elf[18..20].copy_from_slice(&40u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    elf[24..28].copy_from_slice(&(base + 8).to_le_bytes());
    elf[28..32].copy_from_slice(&52u32.to_le_bytes());
    elf[40..42].copy_from_slice(&52u16.to_le_bytes());
    elf[42..44].copy_from_slice(&32u16.to_le_bytes());
    elf[44..46].copy_from_slice(&1u16.to_le_bytes());
    elf[52..56].copy_from_slice(&1u32.to_le_bytes());
    elf[56..60].copy_from_slice(&84u32.to_le_bytes());
    elf[60..64].copy_from_slice(&base.to_le_bytes());
    elf[64..68].copy_from_slice(&base.to_le_bytes());
    elf[68..72].copy_from_slice(&10u32.to_le_bytes());
    elf[72..76].copy_from_slice(&10u32.to_le_bytes());
    elf[76..80].copy_from_slice(&5u32.to_le_bytes());
    elf[80..84].copy_from_slice(&4u32.to_le_bytes());
    elf[84..88].copy_from_slice(&0x2004_0000u32.to_le_bytes());
    elf[88..92].copy_from_slice(&(base + 9).to_le_bytes());
    elf[92..94].copy_from_slice(&0xe7feu16.to_le_bytes());
    elf
}

fn set_gpio_output(board: &mut Nrf52840Dongle, pin: u8, high: bool) {
    let port = if pin < 32 { 0x5000_0000 } else { 0x5000_0300 };
    let bit = 1u32 << (pin % 32);
    board.soc_mut().bus.write32(&(), port + 0x518, bit).unwrap();
    board
        .soc_mut()
        .bus
        .write32(&(), port + if high { 0x508 } else { 0x50c }, bit)
        .unwrap();
}

#[test]
fn dongle_pinout_and_all_four_active_low_leds() {
    let mut board = Nrf52840Dongle::new();
    for (name, pin) in [
        ("P0.13", 13),
        ("P0.15", 15),
        ("P0.17", 17),
        ("P0.20", 20),
        ("P0.22", 22),
        ("P0.24", 24),
        ("P1.00", 32),
        ("P0.09", 9),
        ("P0.10", 10),
        ("P0.31", 31),
        ("P0.29", 29),
        ("P0.02", 2),
        ("P1.15", 47),
        ("P1.13", 45),
        ("P1.10", 42),
        ("LD1", 6),
        ("LD2_RED", 8),
        ("LD2_GREEN", 41),
        ("LD2_BLUE", 12),
        ("SW1", 38),
        ("RESET", 18),
    ] {
        assert_eq!(board.pin_by_name(name), Some(pin), "{name}");
    }

    for pin in [6, 8, 41, 12] {
        set_gpio_output(&mut board, pin, true);
    }
    assert_eq!(board.led_states(), LedStates::Quad([false; 4]));
    for (index, pin) in [6, 8, 41, 12].into_iter().enumerate() {
        set_gpio_output(&mut board, pin, false);
        let mut expected = [false; 4];
        expected[index] = true;
        assert_eq!(board.led_states(), LedStates::Quad(expected), "LED {index}");
        set_gpio_output(&mut board, pin, true);
    }
}

#[test]
fn usb_supply_uses_regout0_for_vdd() {
    let mut board = Nrf52840Dongle::new();
    assert_eq!(board.soc_mut().bus.regulators(), (1800, Some(false), false));
    assert_eq!(board.input_capabilities().buttons, ["SW1"]);
}

#[test]
fn sw1_is_active_low_and_pulled_up() {
    let mut board = Nrf52840Dongle::new();
    let sw1 = 1u64 << 38;
    assert_ne!(board.gpio_pad_levels().unwrap() & sw1, 0);
    board.set_button("SW1", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & sw1, 0);
    board.set_button("SW1", false).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & sw1, 0);
}

#[test]
fn reset_button_restarts_firmware_at_its_vector() {
    for base in [0, 0x1000] {
        let mut board = Nrf52840Dongle::new();
        board.load_elf(&vector_image(base)).unwrap();
        board.run_until(Tick(100));
        let tick = board.current_tick();
        board.reset().unwrap();
        assert_eq!(board.current_tick(), tick);
        assert_eq!(board.soc_mut().cpu.pc(), base + 8);
    }
}

#[test]
fn application_vectors_at_zero_and_behind_the_mbr_start() {
    for base in [0, 0x1000] {
        let mut board = Nrf52840Dongle::new();
        let loaded = board.load_elf(&vector_image(base)).unwrap();
        assert_eq!(loaded.entry_point, base + 8);
        assert_eq!(board.soc_mut().cpu.pc(), base + 8);
        board.run_until(Tick(32));
        assert!(!board.is_halted(), "{}", board.debug_summary());
    }
}

#[test]
fn restore_from_the_middle_of_a_run_replays_identically() {
    let mut running = Nrf52840Dongle::new();
    running.load_elf(&vector_image(0)).unwrap();
    running.run_until(Tick(31));
    let saved = running.save_state().unwrap();

    let mut restored = Nrf52840Dongle::new();
    restored.restore_state(&saved).unwrap();
    running.run_until(Tick(4096));
    restored.run_until(Tick(4096));
    assert_eq!(
        running.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn step_one_matches_run_until(count in 1u64..512) {
        let image = vector_image(0);
        let mut stepped = Nrf52840Dongle::new();
        let mut batched = Nrf52840Dongle::new();
        stepped.load_elf(&image).unwrap();
        batched.load_elf(&image).unwrap();
        for _ in 0..count {
            prop_assert!(stepped.step_one());
        }
        batched.run_until(Tick(count));
        prop_assert_eq!(stepped.current_tick(), batched.current_tick());
        prop_assert_eq!(stepped.soc_mut().cpu.pc(), batched.soc_mut().cpu.pc());
        prop_assert_eq!(stepped.executed(), batched.executed());
        prop_assert_eq!(stepped.led_states(), batched.led_states());
    }
}

#[test]
fn firmware_built_in_this_repository_executes_on_the_dongle() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm_with_script(
        env!("CARGO_MANIFEST_DIR"),
        "dongle-blink",
        "nrf52840.ld",
    ) else {
        return;
    };
    let mut board = Nrf52840Dongle::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(32));
    assert!(board.executed() > 0, "{}", board.debug_summary());
    assert!(!board.is_halted(), "{}", board.debug_summary());
    assert_eq!(
        board.led_states(),
        LedStates::Quad([true, false, false, false])
    );
}

#[test]
fn uart_firmware_uses_the_exposed_p0_09_pin() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm_with_script(
        env!("CARGO_MANIFEST_DIR"),
        "dongle-uart",
        "nrf52840.ld",
    ) else {
        return;
    };
    let mut board = Nrf52840Dongle::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(2_000_000));
    assert_eq!(board.drain_uart_tx(0), b"Hello from Dongle!\r\n");
}

#[test]
fn the_board_wiring_uses_the_nrf52840_model() {
    assert_eq!(Nrf52840DongleWiring::ID, "nrf52840-dongle");
}

// The MBR at address zero forwards exceptions to the application behind it.
#[test]
fn exceptions_reach_an_application_behind_the_mbr() {
    let mut code = vec![0x46c0u16; 32]; // nop
    code[0] = 0xdf00; // svc 0
    code[1] = 0xe7fe; // b .
    code[8] = 0x2701; // handler: movs r7, #1
    code[9] = 0x4770; // bx lr
    let mut segment = vec![0u8; 64];
    segment[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
    segment[4..8].copy_from_slice(&0x1041u32.to_le_bytes());
    segment[44..48].copy_from_slice(&0x1051u32.to_le_bytes());
    segment.extend(code.iter().flat_map(|half| half.to_le_bytes()));
    let mut elf = vector_image(0x1000);
    elf.truncate(84);
    for field in [68, 72] {
        elf[field..field + 4].copy_from_slice(&(segment.len() as u32).to_le_bytes());
    }
    elf[24..28].copy_from_slice(&0x1040u32.to_le_bytes());
    elf.extend(segment);

    let mut board = Nrf52840Dongle::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(200));
    assert!(!board.is_halted(), "{}", board.debug_summary());
    let cpu = &board.soc_mut().cpu;
    assert_eq!((cpu.read_reg(7), cpu.pc()), (1, 0x1042));

    board.reset().unwrap();
    board.run_until(Tick(board.current_tick().0 + 200));
    assert_eq!(board.soc_mut().cpu.pc(), 0x1042);
}
