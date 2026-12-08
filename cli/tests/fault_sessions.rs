use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::BoardInput,
    fault::UartLineError,
    state::SaveState,
    time::Tick,
};
use essiun_rp_pico::PicoSystem;
use essiun_wave::{
    input::InputScript,
    replay::InputSchedule,
    session::{Session, SessionOptions},
};

fn run(script: &str, limit: u64, steps: bool) -> (Vec<u8>, String) {
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    board.soc_mut().usart0.io_write(0xc1, 1 << 4);
    board.soc_mut().usart0.set_rx_baud_override(Some(9_600));
    let parsed = InputScript::from_toml(script).unwrap();
    let schedule = InputSchedule::new(vec![parsed.events], board.sys_clk_hz(), &|_| None).unwrap();
    schedule
        .validate(
            &board.input_capabilities(),
            &board.fault_capabilities(),
            &[],
            "uno",
            false,
        )
        .unwrap();
    let mut session = Session::new(SessionOptions { step_mode: steps });
    session.set_schedule(schedule);
    session.run_until(&mut board, limit).unwrap();
    let applied = session
        .finish(&mut board)
        .unwrap()
        .applied
        .to_script()
        .to_toml()
        .unwrap();
    (board.save_state().unwrap(), applied)
}

fn run_pico(script: &str, limit: u64, steps: bool) -> (Vec<u8>, String) {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
    board.soc_mut().core0.cpu.pc = pc;
    board.soc_mut().periph.uart0.write(0x030, 0x301);
    board
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let parsed = InputScript::from_toml(script).unwrap();
    let schedule = InputSchedule::new(vec![parsed.events], board.sys_clk_hz(), &|_| None).unwrap();
    schedule
        .validate(
            &board.input_capabilities(),
            &board.fault_capabilities(),
            &[],
            "pico",
            false,
        )
        .unwrap();
    let mut session = Session::new(SessionOptions { step_mode: steps });
    session.set_schedule(schedule);
    session.run_until(&mut board, limit).unwrap();
    let applied = session
        .finish(&mut board)
        .unwrap()
        .applied
        .to_script()
        .to_toml()
        .unwrap();
    (board.save_state().unwrap(), applied)
}

fn run_pico_dma(script: &str, steps: bool) -> (Vec<u8>, String) {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
    board.soc_mut().core0.cpu.pc = pc;
    let dma = &mut board.soc_mut().dma;
    dma.write_reg(
        0,
        0x2000_0200,
        essiun_rp_common::write_kind::WriteKind::Normal,
    );
    dma.write_reg(
        4,
        0x2000_0300,
        essiun_rp_common::write_kind::WriteKind::Normal,
    );
    dma.write_reg(8, 20, essiun_rp_common::write_kind::WriteKind::Normal);
    dma.write_reg(
        0xc,
        1 | (1 << 4) | (1 << 5) | (63 << 15),
        essiun_rp_common::write_kind::WriteKind::Normal,
    );
    let parsed = InputScript::from_toml(script).unwrap();
    let schedule = InputSchedule::new(vec![parsed.events], board.sys_clk_hz(), &|_| None).unwrap();
    schedule
        .validate(
            &board.input_capabilities(),
            &board.fault_capabilities(),
            &[],
            "pico",
            false,
        )
        .unwrap();
    let mut session = Session::new(SessionOptions { step_mode: steps });
    session.set_schedule(schedule);
    session.run_until(&mut board, 30).unwrap();
    let applied = session
        .finish(&mut board)
        .unwrap()
        .applied
        .to_script()
        .to_toml()
        .unwrap();
    (board.save_state().unwrap(), applied)
}

#[test]
fn dma_bus_error_script_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=4\nfault='dma-bus-error'\nchannel=0\naccess='read'\n";
    assert_eq!(run_pico_dma(script, true), run_pico_dma(script, false));
}

#[test]
fn watchdog_fault_script_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=2\nfault='watchdog-reset'\n";
    assert_eq!(run(script, 50, true), run(script, 50, false));
    assert_eq!(run_pico(script, 50, true), run_pico(script, 50, false));
}

#[test]
fn uart_error_script_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=0\nfault='uart-rx-error'\nuart=0\nerror='framing'\nbytes=[70]\n";
    assert_eq!(run(script, 20_000, true), run(script, 20_000, false));
    assert_eq!(
        run_pico(script, 20_000, true),
        run_pico(script, 20_000, false)
    );
}

#[test]
fn pending_error_frame_survives_save_restore() {
    let mut board = PicoSystem::new();
    board.soc_mut().periph.uart0.write(0x030, 0x301);
    board
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let UartRxAccept::Accepted {
        due_tick: Some(due),
    } = board.push_uart_rx_paced_error(0, b'F', UartLineError::Framing)
    else {
        panic!()
    };
    let bytes = board.save_state().unwrap();
    let mut restored = PicoSystem::new();
    restored.restore_state(&bytes).unwrap();
    board.run_until(Tick(due + 1));
    restored.run_until(Tick(due + 1));
    assert_eq!(board.save_state().unwrap(), restored.save_state().unwrap());
    assert_eq!(
        board.soc_mut().periph.uart0.read_dr(),
        u32::from(b'F') | (1 << 8)
    );
    assert_eq!(
        restored.soc_mut().periph.uart0.read_dr(),
        u32::from(b'F') | (1 << 8)
    );
}

#[test]
fn rp_noise_rejection_names_unsupported_error() {
    let mut pico = PicoSystem::new();
    let rejection = pico.push_uart_rx_paced_error(0, b'N', UartLineError::Noise);
    assert_eq!(rejection, UartRxAccept::UnsupportedError);
    assert_eq!(
        rejection.reject_reason(),
        Some("UART line error is unsupported on this board")
    );
    assert_eq!(
        serde_json::from_str::<UartRxAccept>(&serde_json::to_string(&rejection).unwrap()).unwrap(),
        rejection
    );
    let mut pico2 = essiun_rp_pico2::Pico2System::new();
    assert_eq!(
        pico2.push_uart_rx_paced_error(0, b'N', UartLineError::Noise),
        UartRxAccept::UnsupportedError
    );
}

#[test]
fn unsupported_board_port_and_error_kind_are_rejected() {
    let check = |board: &dyn BoardInput, script: &str| {
        let parsed = InputScript::from_toml(script).unwrap();
        let schedule = InputSchedule::new(vec![parsed.events], 1, &|_| None).unwrap();
        schedule.validate(
            &board.input_capabilities(),
            &board.fault_capabilities(),
            &[],
            "board",
            false,
        )
    };
    let nucleo = essiun_nucleo_f411re::NucleoF411reSystem::new();
    let pico = essiun_rp_pico::PicoSystem::new();
    assert!(
        check(
            &nucleo,
            "version=1\n[[event]]\ntick=0\nfault='watchdog-reset'\n"
        )
        .is_err()
    );
    assert!(check(&pico, "version=1\n[[event]]\ntick=0\nfault='uart-rx-error'\nuart=0\nerror='noise'\nbytes=[1]\n").is_err());
    assert!(check(&nucleo, "version=1\n[[event]]\ntick=0\nfault='uart-rx-error'\nuart=1\nerror='framing'\nbytes=[1]\n").is_err());
    assert!(
        check(
            &nucleo,
            "version=1\n[[event]]\ntick=0\nfault='dma-bus-error'\nchannel=0\naccess='write'\n"
        )
        .is_err()
    );
    assert!(
        check(
            &pico,
            "version=1\n[[event]]\ntick=0\nfault='dma-bus-error'\nchannel=12\naccess='read'\n"
        )
        .is_err()
    );
}
