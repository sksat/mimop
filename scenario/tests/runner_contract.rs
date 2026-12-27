use essiun_core::assert_dsl::MemWidth;
use essiun_core::board::{
    BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult, Registers, UartRxAccept,
};
use essiun_core::board_io::{BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError};
use essiun_core::ethernet::{EthernetFrame, EthernetHost, LostFrames, PushError};
use essiun_core::fault::{DmaBusErrorKind, UartLineError};
use essiun_core::time::Tick;
use essiun_scenario::report::FailureKind;
use essiun_scenario::rust_api::{FramePattern, frame, gpio, ticks, uart};
use essiun_scenario::{Progress, RunConfig, ScenarioRun, run};
use essiun_wave::session::Session;

#[test]
fn rust_fault_api_checks_capabilities_and_seeded_log() {
    fn injected(seed: u64) -> Vec<String> {
        let mut board = essiun_rp_pico::PicoSystem::new();
        let result = run(
            &mut board,
            RunConfig {
                seed,
                limit_ticks: Some(100),
            },
            |s| async move {
                let mut rng = s.rng("noise")?;
                for index in 0..8 {
                    let bit = rng.int(0, 7).unwrap() as u8;
                    s.fault().sram_xor(0x2000_0100 + index, 1 << bit)?;
                }
                Ok(())
            },
        );
        assert!(result.passed, "{result}");
        result.inputs.into_iter().map(|i| i.action).collect()
    }
    assert_eq!(injected(4), injected(4));
    assert_ne!(injected(4), injected(5));

    let mut pico = essiun_rp_pico::PicoSystem::new();
    let rejected = run(
        &mut pico,
        RunConfig {
            seed: 1,
            limit_ticks: Some(10),
        },
        |s| async move {
            s.fault().uart_rx_error(0, [1], UartLineError::Noise)?;
            Ok(())
        },
    );
    assert_eq!(rejected.failure.unwrap().kind, FailureKind::ScriptError);
    let mut uno = essiun_arduino_uno::ArduinoUnoSystem::new();
    let rejected = run(
        &mut uno,
        RunConfig {
            seed: 1,
            limit_ticks: Some(10),
        },
        |s| async move {
            s.fault().dma_bus_error(0, DmaBusErrorKind::Read)?;
            Ok(())
        },
    );
    assert_eq!(rejected.failure.unwrap().kind, FailureKind::ScriptError);
}

#[test]
fn rust_register_and_flash_faults_are_recorded_and_validated() {
    let mut board = essiun_rp_pico::PicoSystem::new();
    let result = run(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(10),
        },
        |s| async move {
            s.fault().reg_xor(0, "r0", 1)?;
            s.fault().flash_xor(0x1000_0100, 1)?;
            Ok(())
        },
    );
    assert!(result.passed, "{result}");
    assert!(result.inputs.iter().any(|i| i.action.contains("RegXor")));
    assert!(result.inputs.iter().any(|i| i.action.contains("FlashXor")));
    let rejected = run(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(10),
        },
        |s| async move {
            s.fault().reg_xor(0, "sp", 1)?;
            Ok(())
        },
    );
    assert_eq!(rejected.failure.unwrap().kind, FailureKind::ScriptError);
}

#[test]
fn rust_fault_api_records_each_supported_kind() {
    let mut board = essiun_rp_pico::PicoSystem::new();
    let kind = essiun_rp_common::write_kind::WriteKind::Normal;
    board.soc_mut().dma.write_reg(0, 0x2000_0200, kind);
    board.soc_mut().dma.write_reg(4, 0x2000_0300, kind);
    board.soc_mut().dma.write_reg(8, 20, kind);
    board
        .soc_mut()
        .dma
        .write_reg(0xc, 1 | (1 << 4) | (1 << 5) | (63 << 15), kind);
    board.soc_mut().periph.uart0.write(0x030, 0x301);
    board
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let result = run(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.fault().sram_xor(0x2000_0100, 1)?;
            s.fault().dma_bus_error(0, DmaBusErrorKind::Read)?;
            s.fault().uart_rx_error(0, [65], UartLineError::Framing)?;
            Ok(())
        },
    );
    assert!(result.passed, "{result}");
    for kind in ["SramXor", "DmaBusError", "UartRx"] {
        assert!(
            result.inputs.iter().any(|i| i.action.contains(kind)),
            "{kind}"
        );
    }
    let mut uno = essiun_arduino_uno::ArduinoUnoSystem::new();
    let result = run(
        &mut uno,
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.fault().watchdog_reset()?;
            Ok(())
        },
    );
    assert!(result.passed, "{result}");
    assert!(
        result
            .inputs
            .iter()
            .any(|i| i.action.contains("WatchdogReset"))
    );
}

#[test]
fn uno_rust_scenario_records_reset_at_boundary() {
    use essiun_arduino_uno::ArduinoUnoSystem;
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        |s| async move {
            s.sleep(ticks(7)).await?;
            s.reset()?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    let reset = outcome
        .inputs
        .iter()
        .find(|input| input.action.contains("Reset"))
        .unwrap();
    assert!(reset.tick >= 7);
    assert_ne!(
        board.soc().wdt.mcusr() & (1 << 1), // MCUSR.EXTRF
        0
    );
}

#[derive(Default)]
struct Fake {
    plugged: bool,
    frames: Vec<EthernetFrame>,
    sent: Vec<u64>,
    lost: Option<LostFrames>,
    tick: u64,
    pads: u64,
    drive: GpioDrive,
    tx: Vec<u8>,
    chunks: Vec<Vec<u8>>,
    halt_at: Option<u64>,
    uart_mode: u8,
    uart_attempts: usize,
}
impl EthernetHost for Fake {
    fn cable_plugged(&self) -> bool {
        self.plugged
    }
    fn set_cable(&mut self, plugged: bool) {
        self.plugged = plugged
    }
    fn push_frame(&mut self, _: Vec<u8>) -> Result<(), PushError> {
        if !self.plugged {
            return Err(PushError::Unplugged);
        }
        if self.tick == 0 {
            self.lost = Some(LostFrames {
                first: Tick(0),
                count: 1,
            });
        }
        self.sent.push(self.tick);
        Ok(())
    }
    fn take_frames(&mut self) -> Vec<EthernetFrame> {
        std::mem::take(&mut self.frames)
    }
    fn take_lost_frames(&mut self) -> Option<LostFrames> {
        self.lost.take()
    }
}

impl BoardInput for Fake {
    fn ethernet(&mut self) -> Option<&mut dyn EthernetHost> {
        Some(self)
    }
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: 1 << 2,
            ethernet: true,
            paced_uart_ports: if self.uart_mode == 3 && self.uart_attempts > 0 {
                0
            } else {
                1
            },
            ..Default::default()
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        if pin != 2 {
            return Err(InputError::Unsupported("pin".into()));
        }
        self.drive.drive = if level.is_some() { 1 << 2 } else { 0 };
        self.drive.level = if level == Some(true) { 1 << 2 } else { 0 };
        Ok(())
    }
}
impl BoardSignals for Fake {
    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.pads)
    }
}
impl BoardControl for Fake {
    fn push_uart_rx(&mut self, _: u8, _: u8) {}
    fn push_uart_rx_paced(&mut self, _: u8, _: u8) -> UartRxAccept {
        self.uart_attempts += 1;
        match self.uart_mode {
            1 => UartRxAccept::BaudUnconfigured,
            2..=4 if self.uart_attempts == 1 => UartRxAccept::QueueFull {
                retry_tick: self.tick + 2,
            },
            4 => UartRxAccept::BaudUnconfigured,
            _ => UartRxAccept::Accepted {
                due_tick: Some(self.tick + 3),
            },
        }
    }
}
impl BoardSystem for Fake {
    fn load_elf(&mut self, _: &[u8]) -> Result<LoadResult, String> {
        unimplemented!()
    }
    fn step_one(&mut self) -> bool {
        if self.is_halted() {
            return false;
        }
        self.tick += 2;
        if self.plugged {
            self.frames.push(EthernetFrame {
                start: Tick(self.tick - 1),
                end: Tick(self.tick),
                data: vec![self.tick as u8; 70],
            });
        }
        self.pads = if self.drive.level != 0 {
            (1 << 2) | (1 << 25)
        } else {
            0
        };
        if !self.chunks.is_empty() {
            self.tx.extend(self.chunks.remove(0));
        }
        true
    }
    fn run_until(&mut self, _: Tick) {
        unimplemented!()
    }
    fn is_halted(&self) -> bool {
        self.halt_at.is_some_and(|t| self.tick >= t)
    }
    fn halt_reason(&self) -> Option<&str> {
        self.is_halted().then_some("test halt")
    }
    fn current_tick(&self) -> Tick {
        Tick(self.tick)
    }
    fn sys_clk_hz(&self) -> u64 {
        1_000_000
    }
    fn drain_uart_tx(&mut self, _: u8) -> Vec<u8> {
        std::mem::take(&mut self.tx)
    }
    fn led_states(&self) -> LedStates {
        unimplemented!()
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot {
            output: 0,
            output_enable: 0,
            pin_count: 26,
        }
    }
    fn debug_summary(&self) -> String {
        String::new()
    }
    fn profile_json(&self) -> String {
        String::new()
    }
    fn cpu_registers(&self) -> Box<dyn Registers> {
        unimplemented!()
    }
    fn read_memory(&self, _: u64, _: MemWidth) -> Option<u64> {
        None
    }
}
#[test]
fn input_is_seen_after_next_step_and_event_tick_is_observed() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.gpio(2)?.set(true)?;
            let event = s.wait(gpio(25).rise()).within(ticks(2)).await?;
            assert_eq!(event.tick, 2);
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.inputs[0].tick, 0);
}
#[test]
fn line_contains_bytes_before_wait_registration() {
    let mut board = Fake {
        chunks: vec![b"pre".to_vec(), b"fix\r\n".to_vec()],
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.sleep(ticks(2)).await?;
            let event = s.wait(uart(0).line("prefix")).within(ticks(4)).await?;
            assert_eq!(event.tick, 4);
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
#[test]
fn uart_drop_is_input_rejected() {
    let mut board = Fake {
        uart_mode: 1,
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.uart(0)?.send("x", None)?;
            Ok(())
        },
    );
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::InputRejected);
    assert_eq!(outcome.inputs[0].drops.len(), 1);
}
#[test]
fn uart_queue_full_continuation_is_reported() {
    let mut board = Fake {
        uart_mode: 2,
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.uart(0)?.send("x", Some(9600))?;
            s.sleep(ticks(4)).await?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.inputs[0].continuations, vec![2]);
    assert_eq!(outcome.inputs[0].accepted, vec![(b'x', Some(5))]);
}
#[test]
fn completed_main_waits_for_uart_continuation() {
    let mut board = Fake {
        uart_mode: 2,
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.uart(0)?.send("xyz", Some(9600))?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.end_tick, 2);
    assert_eq!(outcome.inputs[0].continuations, vec![2]);
    assert_eq!(
        outcome.inputs[0].accepted,
        vec![(b'x', Some(5)), (b'y', Some(5)), (b'z', Some(5))]
    );
}
#[test]
fn completed_main_reports_dropped_uart_retry() {
    let mut board = Fake {
        uart_mode: 4,
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.uart(0)?.send("xyz", None)?;
            Ok(())
        },
    );
    assert_eq!(outcome.end_tick, 2);
    assert_eq!(outcome.inputs[0].drops.len(), 1);
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::InputRejected);
}
#[test]
fn future_file_input_does_not_delay_completed_main() {
    use essiun_scenario::Runner;
    use essiun_wave::input::{Action, At, InputEvent, Level, PinRef};
    use essiun_wave::replay::InputSchedule;

    let mut board = Fake::default();
    let mut runner = Runner::new(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
    );
    runner.session_mut().set_schedule(
        InputSchedule::new(
            vec![vec![InputEvent {
                at: At::Tick(10),
                action: Action::Gpio {
                    pin: PinRef::Number(2),
                    level: Level::High,
                },
            }]],
            1_000_000,
            &|_| None,
        )
        .unwrap(),
    );
    let outcome = runner.run(|_s| async { Ok(()) });
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.end_tick, 0);
    assert_eq!(runner.finish().unwrap().remaining, 1);
}
#[test]
fn halt_with_pending_main_is_board_halted() {
    let mut board = Fake {
        halt_at: Some(2),
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.sleep(ticks(10)).await?;
            Ok(())
        },
    );
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::BoardHalted);
}
#[test]
fn pending_implication_at_completion_is_inconclusive() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.monitor()
                .implies(gpio(25).rise(), gpio(3).rise(), ticks(10));
            s.gpio(2)?.set(true)?;
            s.wait(gpio(25).rise()).await?;
            Ok(())
        },
    );
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::Inconclusive);
}
#[test]
fn monitor_violation_has_rust_registration_site() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.monitor().always(gpio(2).is_high());
            Ok(())
        },
    );
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::MonitorViolation);
    assert!(failure.site.unwrap().file.ends_with("runner_contract.rs"));
}
#[test]
fn explicit_zero_limit_stops_at_initial_boundary() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(0),
        },
        |s| async move {
            s.sleep(ticks(2)).await?;
            Ok(())
        },
    );
    assert_eq!(outcome.end_tick, 0);
    assert_eq!(outcome.failure.unwrap().kind, FailureKind::RunLimit);

    let mut board = Fake::default();
    let settled = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(0),
        },
        |_s| async { Ok(()) },
    );
    assert!(settled.passed, "{settled}");
}
#[test]
fn crossing_run_limit_does_not_resolve_sleep() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(1),
        },
        |s| async move {
            s.sleep(ticks(1)).await?;
            Ok(())
        },
    );
    assert!(!outcome.passed, "{outcome}");
    assert_eq!(outcome.end_tick, 2);
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::RunLimit);
    assert_eq!(failure.pending[0].description, "sleep");
}
#[test]
fn sleep_completing_at_run_limit_passes() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(2),
        },
        |s| async move {
            s.sleep(ticks(2)).await?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.end_tick, 2);
}
#[test]
fn initial_recording_hook_sees_script_inputs_and_finish_returns_session_report() {
    use essiun_scenario::Runner;
    use essiun_wave::signal::SignalKind;
    let mut board = Fake::default();
    let mut runner = Runner::new(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
    );
    let outcome = runner.run_with_initial_hook(
        |s| async move {
            s.gpio(2)?.set(true)?;
            s.wait(gpio(25).rise()).await?;
            Ok(())
        },
        |session, board| {
            assert_eq!(board.drive.level, 1 << 2);
            session.start_recording(board, Vec::<u8>::new(), vec![SignalKind::Pad(2)])
        },
    );
    assert!(outcome.passed, "{outcome}");
    let report = runner.finish().unwrap();
    assert_eq!(report.applied.entries.len(), 1);
    assert_eq!(report.applied.entries[0].applied_tick, 0);
}
#[test]
fn timeout_is_delivered_to_rust_task_and_can_be_caught() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            let failure = s.wait(gpio(25).rise()).within(ticks(1)).await.unwrap_err();
            assert_eq!(failure.kind, FailureKind::WaitTimeout);
            assert_eq!(s.now(), 2);
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
#[test]
fn from_event_with_elapsed_deadline_times_out_immediately() {
    let mut board = Fake {
        chunks: vec![b"ready\n".to_vec()],
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            let ready = s.wait(uart(0).line("ready")).await?;
            s.sleep(ticks(4)).await?;
            let failure = s
                .wait(gpio(25).rise())
                .within(ticks(2))
                .from(&ready)
                .await
                .unwrap_err();
            assert_eq!(failure.kind, FailureKind::WaitTimeout);
            assert_eq!(failure.tick, 6);
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
#[test]
fn failing_scenario_continuation_returns_labelled_error() {
    let mut board = Fake {
        uart_mode: 3,
        ..Default::default()
    };
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            s.uart(0)?.send("x", None)?;
            s.sleep(ticks(6)).await?;
            Ok(())
        },
    );
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::InputRejected);
    assert!(
        failure.message.contains("scenario request 1"),
        "{}",
        failure.message
    );
}
#[test]
fn run_limit_lists_pending_wait() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 42,
            limit_ticks: Some(4),
        },
        |s| async move {
            s.wait(gpio(25).rise()).within(ticks(100)).await?;
            Ok(())
        },
    );
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::RunLimit);
    assert_eq!(failure.pending[0].description, "rise(gpio25)");
    assert!(
        format!(
            "{}",
            essiun_scenario::report::ScenarioOutcome {
                failure: Some(failure),
                ..outcome
            }
        )
        .contains("seed: 42")
    );
}
#[test]
fn simultaneous_waiters_resume_and_apply_inputs_in_order() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            let a = s.clone();
            s.spawn(async move {
                a.wait(gpio(25).rise()).await?;
                a.gpio(2)?.release()?;
                Ok(())
            });
            let b = s.clone();
            s.spawn(async move {
                b.wait(gpio(25).rise()).await?;
                b.gpio(2)?.set(true)?;
                Ok(())
            });
            s.gpio(2)?.set(true)?;
            s.wait(gpio(25).rise()).await?;
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.inputs.len(), 3);
    assert!(outcome.inputs[1].action.contains("Release"));
    assert!(outcome.inputs[2].action.contains("High"));
    assert_eq!(board.drive.level, 1 << 2);
}
#[test]
fn level_wait_returns_level_event() {
    use essiun_scenario::engine::EventKind;
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            let event = s.wait(gpio(2).level(false)).await?;
            assert_eq!(event.kind, EventKind::Level(2, false));
            Ok(())
        },
    );
    assert!(outcome.passed, "{outcome}");
}
#[test]
fn zero_time_resumption_guard_fails_at_runner_boundary() {
    let mut board = Fake::default();
    let outcome = run(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(20),
        },
        |s| async move {
            loop {
                s.sleep(ticks(0)).await?;
            }
        },
    );
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError);
    assert!(failure.message.contains("no progress at tick 0"));
    assert_eq!(board.tick, 0);
}

fn matching(byte: u8) -> essiun_scenario::engine::Condition {
    frame(FramePattern(vec![(12, vec![byte, byte]), (23, vec![byte])]))
}

#[test]
fn frame_boundary_and_reply() {
    assert_eq!(matching(2).describe(), "ethernet frame [12]=0202 [23]=02");
    let mut reference = None;
    for budget in [u64::MAX, 1, 3, 5] {
        let mut board = Fake {
            chunks: vec![b"ready\n".to_vec()],
            ..Default::default()
        };
        let mut bytes = vec![];
        let mut session = Session::new(Default::default());
        if budget != u64::MAX {
            session.start_capture(&mut board, &mut bytes).unwrap();
        }
        let mut run = ScenarioRun::start(
            &mut board,
            session,
            RunConfig::default(),
            |s| async move {
                s.ethernet()?.plug()?;
                let count = s.count(frame(FramePattern::default()));
                s.monitor()
                    .never(frame(FramePattern(vec![(69, vec![2, 2])])));
                s.monitor().implies(matching(2), matching(4), ticks(2));
                s.monitor()
                    .implies(uart(0).line("ready"), matching(2), ticks(0));
                let other = s.clone();
                s.spawn(async move {
                    assert_eq!(other.wait(matching(4)).await?.tick, 4);
                    Ok(())
                });
                let e = s.wait(matching(4)).within(ticks(4)).await?;
                assert_eq!(e.tick, 4);
                assert_eq!(e.kind.describe(), "ethernet frame of 70 bytes");
                s.ethernet()?.send([9; 60])?;
                s.sleep(ticks(2)).await?;
                count.expect(3)
            },
            |_, _| Ok(()),
        );
        let out = loop {
            if let Progress::Done(out) = run.resume(&mut board, budget) {
                break out;
            }
        };
        assert!(out.passed, "{out}");
        assert_eq!(board.sent, [4]);
        assert_eq!(out.inputs[1].action, "Ethernet(Frame(60 bytes))");
        assert_eq!(out.inputs[1].requested_bytes, Some(vec![9; 60]));
        assert_eq!(reference.get_or_insert(out.clone()), &out);
        run.finish(&mut board).unwrap();
        if budget == u64::MAX {
            continue;
        }
        let packets = essiun_wave::pcap::parse(&bytes).unwrap();
        assert_eq!(
            packets
                .iter()
                .map(|p| (p.ns, p.data[0]))
                .collect::<Vec<_>>(),
            [(2000, 2), (4000, 4), (4000, 9), (6000, 6)]
        );
    }
}

#[test]
fn late_frame_history() {
    let out = run(&mut Fake::default(), Default::default(), |s| async move {
        s.ethernet()?.plug()?;
        s.wait(matching(20)).within(ticks(19)).await?;
        Ok(())
    });
    let f = out.failure.as_ref().unwrap();
    assert_eq!(f.kind, FailureKind::WaitTimeout);
    assert_eq!(f.recent_frames.len(), 8);
    assert_eq!(f.recent_frames[0].tick, 6);
    let last = &f.recent_frames[7];
    assert_eq!((last.tick, last.length), (20, 70));
    assert_eq!(last.head, "14".repeat(64));
    assert!(out.to_string().contains(&last.head));
}

#[test]
fn ethernet_rejections() {
    let out = run(
        &mut essiun_rp_pico::PicoSystem::new(),
        Default::default(),
        |s| async move {
            assert_eq!(s.ethernet().err().unwrap().message, "unsupported Ethernet");
            s.wait(matching(2)).await?;
            Ok(())
        },
    );
    assert_eq!(
        out.failure.as_ref().unwrap().message,
        "unsupported Ethernet"
    );
    assert!(
        !serde_json::to_string(&out)
            .unwrap()
            .contains("recent_frames")
    );
    let out = run(&mut Fake::default(), Default::default(), |s| async move {
        let eth = s.ethernet()?;
        eth.plug()?;
        eth.unplug()?;
        assert!(eth.send([0; 13]).unwrap_err().message.contains("13"));
        assert!(eth.send([0; 1519]).is_err());
        s.sleep(ticks(4)).await?;
        s.log((line!() + 1).to_string());
        eth.send([0; 60])
    });
    let f = out.failure.unwrap();
    assert_eq!(f.kind, FailureKind::InputRejected);
    assert!(f.recent_frames.is_empty());
    assert_eq!(f.site.unwrap().line.to_string(), out.log[0].1);
}

#[test]
fn link_down_loss_is_reported_once() {
    let mut board = Fake::default();
    let mut runner = essiun_scenario::Runner::new(&mut board, Default::default());
    let out = runner.run(|s| async move {
        s.ethernet()?.plug()?;
        s.ethernet()?.send([1; 14])
    });
    assert!(out.passed);
    assert_eq!(out.warnings.len(), 1);
    assert!(out.warnings[0].starts_with("1 Ethernet frame(s) sent by the host"));
    assert!(runner.finish().unwrap().warnings.is_empty());
}
