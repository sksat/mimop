use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::BoardInput,
    fault::UartLineError,
    state::SaveState,
    time::Tick,
};
use mimop_record::{
    input::InputScript,
    replay::InputSchedule,
    session::{Session, SessionOptions},
};
use mimop_rp_common::write_kind::WriteKind;
use mimop_rp_pico::PicoSystem;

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

fn spinning_pico() -> PicoSystem {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
    board.soc_mut().set_boot_params(pc, 0x2004_1000, pc);
    board.soc_mut().core0.cpu.pc = pc;
    board
}

fn run_pico(
    script: &str,
    limit: u64,
    steps: bool,
    watchdog_domains: bool,
) -> (Vec<u8>, String, u32) {
    let mut board = spinning_pico();
    board.soc_mut().core0.cpu.r[0] = 0x1234_5678;
    if watchdog_domains {
        board
            .soc_mut()
            .periph
            .psm
            .write(8, 0x1fffc, WriteKind::Normal);
    }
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
    (
        board.save_state().unwrap(),
        applied,
        board.soc().core0.cpu.r[0],
    )
}

#[test]
fn pico_long_uart_input_retries_until_accepted() {
    let script = format!(
        "version=1\n[[event]]\ntick=0\nuart=0\ntext='{}Z'\nbaud=115200\n",
        "x".repeat(520)
    );
    let (_, applied, _) = run_pico(&script, 120_000, false, false);
    assert!(applied.contains('Z'), "{applied}");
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
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    dma.write_reg(
        4,
        0x2000_0300,
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    dma.write_reg(8, 20, mimop_rp_common::write_kind::WriteKind::Normal);
    dma.write_reg(
        0xc,
        1 | (1 << 4) | (1 << 5) | (63 << 15),
        mimop_rp_common::write_kind::WriteKind::Normal,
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
    let stepped = run_pico(script, 50, true, true);
    assert_eq!(stepped, run_pico(script, 50, false, true));
    assert_eq!(stepped.2, 0);
}

#[test]
fn uart_error_script_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=0\nfault='uart-rx-error'\nuart=0\nerror='framing'\nbytes=[70]\n";
    assert_eq!(run(script, 20_000, true), run(script, 20_000, false));
    assert_eq!(
        run_pico(script, 20_000, true, false),
        run_pico(script, 20_000, false, false)
    );
}

#[test]
fn pending_error_frame_survives_save_restore() {
    let mut board = spinning_pico();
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
    let mut pico2 = mimop_rp_pico2::Pico2System::new();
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
    let nucleo = mimop_nucleo_f411re::NucleoF411reSystem::new();
    let pico = mimop_rp_pico::PicoSystem::new();
    assert!(
        check(
            &nucleo,
            "version=1\n[[event]]\ntick=0\nfault='watchdog-reset'\n"
        )
        .is_ok()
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

fn pico_wfi_fault(script: &str, step_mode: bool, uart: bool, limit: u64) -> (Vec<u8>, String, u8) {
    let mut board = PicoSystem::new();
    let soc = board.soc_mut();
    soc.bus
        .sram_mut()
        .load(0x2000_0100, &[0x30, 0xbf, 0xfd, 0xe7]);
    soc.bus.sram_mut().load(0x2000_0300, &[0xfe, 0xe7]);
    let irq = if uart { 20 } else { 11 };
    soc.bus
        .sram_mut()
        .load(0x2000_0200 + 4 * (16 + irq), &0x2000_0301u32.to_le_bytes());
    soc.core0.cpu.pc = 0x2000_0100;
    soc.core0.cpu.sp_main = 0x2000_4000;
    soc.core0.scs.write(0xE000_ED08, 0x2000_0200, 0);
    soc.core0.scs.nvic.write_reg(0xE000_E100, 1 << irq);
    if uart {
        soc.periph.uart0.write(0x030, 0x301);
        soc.periph.uart0.write(0x038, 1 << 7);
        soc.periph.uart0.set_rx_baud_override(Some(115_200));
    } else {
        soc.dma.write_reg(
            0,
            0x2000_0400,
            mimop_rp_common::write_kind::WriteKind::Normal,
        );
        soc.dma.write_reg(
            4,
            0x2000_0500,
            mimop_rp_common::write_kind::WriteKind::Normal,
        );
        soc.dma
            .write_reg(8, 20, mimop_rp_common::write_kind::WriteKind::Normal);
        soc.dma.write_reg(
            0xc,
            1 | (1 << 4) | (1 << 5) | (63 << 15),
            mimop_rp_common::write_kind::WriteKind::Normal,
        );
        soc.dma
            .write_reg(0x404, 1, mimop_rp_common::write_kind::WriteKind::Normal);
    }
    let parsed = InputScript::from_toml(script).unwrap();
    let schedule = InputSchedule::new(vec![parsed.events], board.sys_clk_hz(), &|_| None).unwrap();
    let mut session = Session::new(SessionOptions { step_mode });
    session.set_schedule(schedule);
    session.run_until(&mut board, limit).unwrap();
    let active = board.soc().core0.cpu.ipsr;
    (
        board.save_state().unwrap(),
        session
            .finish(&mut board)
            .unwrap()
            .applied
            .to_script()
            .to_toml()
            .unwrap(),
        active,
    )
}

#[test]
fn pico_wfi_dma_fault_interrupt_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=4\nfault='dma-bus-error'\nchannel=0\naccess='read'\n";
    let first = first_entry(30, |limit| {
        pico_wfi_fault(script, true, false, limit).2 == 27
    });
    let batch_first = first_entry(30, |limit| {
        pico_wfi_fault(script, false, false, limit).2 == 27
    });
    assert_eq!(first, batch_first);
    assert_eq!(
        pico_wfi_fault(script, true, false, first),
        pico_wfi_fault(script, false, false, first)
    );
    assert_eq!(
        pico_wfi_fault(script, true, false, 30),
        pico_wfi_fault(script, false, false, 30)
    );
}

#[test]
fn pico_wfi_uart_error_interrupt_matches_step_and_batch() {
    let script = "version=1\n[[event]]\ntick=4\nfault='uart-rx-error'\nuart=0\nerror='framing'\nbytes=[70]\n";
    let first = first_entry(20_000, |limit| {
        pico_wfi_fault(script, true, true, limit).2 == 36
    });
    let batch_first = first_entry(20_000, |limit| {
        pico_wfi_fault(script, false, true, limit).2 == 36
    });
    assert_eq!(first, batch_first);
    assert_eq!(
        pico_wfi_fault(script, true, true, first),
        pico_wfi_fault(script, false, true, first)
    );
    assert_eq!(
        pico_wfi_fault(script, true, true, 20_000),
        pico_wfi_fault(script, false, true, 20_000)
    );
}

fn pico2_wfi_dma_fault(step_mode: bool, limit: u64) -> (Vec<u8>, String, u16) {
    let mut board = mimop_rp_pico2::Pico2System::new();
    let soc = board.soc_mut();
    soc.bus
        .sram_mut()
        .load(0x2000_0100, &[0x30, 0xbf, 0xfd, 0xe7]);
    soc.bus.sram_mut().load(0x2000_0300, &[0xfe, 0xe7]);
    soc.bus
        .sram_mut()
        .load(0x2000_0200 + 4 * 26, &0x2000_0301u32.to_le_bytes());
    let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut soc.core0 else {
        panic!()
    };
    cpu.reg.set_pc(0x2000_0100);
    cpu.reg.set_sp_main(0x2007_0000);
    soc.scs0.write(0xD08, 0x2000_0200);
    soc.nvic0.write_reg(0x100, 1 << 10);
    let kind = mimop_rp_common::write_kind::WriteKind::Normal;
    soc.dma.write_reg(0, 0x2000_0400, kind);
    soc.dma.write_reg(4, 0x2000_0500, kind);
    soc.dma.write_reg(8, 20, kind);
    soc.dma
        .write_reg(0xc, 1 | (1 << 4) | (1 << 5) | (63 << 17), kind);
    soc.dma.write_reg(0x404, 1, kind);
    let parsed = InputScript::from_toml(
        "version=1\n[[event]]\ntick=4\nfault='dma-bus-error'\nchannel=0\naccess='read'\n",
    )
    .unwrap();
    let schedule = InputSchedule::new(vec![parsed.events], board.sys_clk_hz(), &|_| None).unwrap();
    let mut session = Session::new(SessionOptions { step_mode });
    session.set_schedule(schedule);
    session.run_until(&mut board, limit).unwrap();
    let active = board.soc().scs0.vectactive();
    (
        board.save_state().unwrap(),
        session
            .finish(&mut board)
            .unwrap()
            .applied
            .to_script()
            .to_toml()
            .unwrap(),
        active,
    )
}

#[test]
fn pico2_wfi_dma_fault_interrupt_matches_step_and_batch() {
    let first = first_entry(30, |limit| pico2_wfi_dma_fault(true, limit).2 == 26);
    let batch_first = first_entry(30, |limit| pico2_wfi_dma_fault(false, limit).2 == 26);
    assert_eq!(first, batch_first);
    assert_eq!(
        pico2_wfi_dma_fault(true, first),
        pico2_wfi_dma_fault(false, first)
    );
    assert_eq!(
        pico2_wfi_dma_fault(true, 30),
        pico2_wfi_dma_fault(false, 30)
    );
}

fn first_entry(mut high: u64, mut entered: impl FnMut(u64) -> bool) -> u64 {
    assert!(entered(high));
    let mut low = 0;
    while low < high {
        let middle = low + (high - low) / 2;
        if entered(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    high
}
