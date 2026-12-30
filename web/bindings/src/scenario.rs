//! Scenario execution state kept beside the board so resume can borrow it afresh.
use crate::bridge::WebSystem;
use mimop_scenario::dts::{self, BoardTypeInfo};
use mimop_scenario::runner::{Progress, RunConfig};
use mimop_scenario::{time, ts};
use mimop_wave::session::{CableFrame, Session, SessionOptions, UART_PORTS};
use serde_json::{Value, json};

pub(crate) const FILE_NAME: &str = "scenario.ts";

/// rquickjs-sys's wasm32-unknown-unknown shim imports its clock (and the seed
/// of its hash-table entropy) from `env`. Defining the symbol here resolves it
/// at link time, so the package has no extra host import and the JS realm sees
/// a constant clock; the scenario runtime removes `Date` and never reads time.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn __rquickjs_host_now_us() -> f64 {
    0.0
}

pub(crate) struct ScenarioState {
    run: Option<ts::TsRun<'static>>,
    frames: Vec<CableFrame>,
    cursor: [usize; UART_PORTS],
    pending: [Vec<u8>; UART_PORTS],
}

impl Default for ScenarioState {
    fn default() -> Self {
        Self {
            run: None,
            frames: vec![],
            cursor: [0; UART_PORTS],
            pending: std::array::from_fn(|_| Vec::new()),
        }
    }
}

fn compile_for_web(source: &str) -> Result<ts::CompiledScript, ts::CompileError> {
    let compiled = ts::compile(source, FILE_NAME)?;
    if let Some((line, column)) = compiled.devices_position {
        return Err(ts::CompileError {
            diagnostics: vec![ts::CompileDiagnostic {
                line,
                column,
                message: "In the web UI, declare devices in the SPI / I2C devices panel.".into(),
            }],
        });
    }
    Ok(compiled)
}

pub(crate) fn compile(source: &str) -> String {
    match compile_for_web(source) {
        Ok(_) => json!({"ok": true}).to_string(),
        Err(error) => json!({"ok": false, "diagnostics": error.diagnostics}).to_string(),
    }
}

/// `Err` carries the `compile_error` status JSON that `scenario_start` returns.
pub(crate) fn compile_script(source: &str) -> Result<ts::CompiledScript, String> {
    compile_for_web(source).map_err(|error| {
        json!({"status": "compile_error", "diagnostics": error.diagnostics}).to_string()
    })
}

pub(crate) fn types(board: &str) -> Result<String, String> {
    let system = WebSystem::new(board)?;
    Ok(dts::generate(&[BoardTypeInfo::from_board(
        board,
        system.scenario_board_ref(),
    )]))
}

impl ScenarioState {
    pub(crate) fn active(&self) -> bool {
        self.run.is_some()
    }

    pub(crate) fn start(
        &mut self,
        system: &mut WebSystem,
        compiled: ts::CompiledScript,
        seed: u64,
        limit_ticks: Option<u64>,
    ) -> String {
        self.cursor = [0; UART_PORTS];
        // The board was just reset; bytes a previous run left undrained
        // belong to the old firmware instance.
        self.pending = std::array::from_fn(|_| Vec::new());
        self.frames.clear();
        system.tap = None;
        let mut run = ts::TsRun::start(
            system.scenario_board(),
            Session::new(SessionOptions { step_mode: true }),
            RunConfig { seed, limit_ticks },
            compiled,
            |_, _| Ok(()),
        );
        run.keep_cable_frames();
        self.run = Some(run);
        self.resume(system, 0)
    }

    pub(crate) fn take_frames(&mut self) -> Vec<CableFrame> {
        match &mut self.run {
            Some(run) => run.take_cable_frames(),
            None => std::mem::take(&mut self.frames),
        }
    }

    fn collect_tail(&mut self, system: &mut WebSystem) {
        if let Some(run) = &mut self.run {
            self.frames = run.take_cable_frames();
            system.tap = run.session().frame_tap();
            for port in 0..UART_PORTS {
                let bytes = run.session().uart_tx(port as u8);
                self.pending[port].extend_from_slice(&bytes[self.cursor[port]..]);
                self.cursor[port] = bytes.len();
            }
        }
    }

    pub(crate) fn resume(&mut self, system: &mut WebSystem, max_ticks: u64) -> String {
        let Some(run) = &mut self.run else {
            return json!({"status": "idle"}).to_string();
        };
        let progress = run.resume(system.scenario_board(), max_ticks);
        match progress {
            Progress::Running => {
                json!({"status": "running", "tick": system.current_tick()}).to_string()
            }
            Progress::Done(outcome) => {
                self.collect_tail(system);
                if let Some(run) = self.run.take()
                    && let Ok(report) = run.finish(system.scenario_board())
                {
                    for port in 0..UART_PORTS {
                        self.pending[port]
                            .extend_from_slice(&report.uart_tx[port][self.cursor[port]..]);
                    }
                }
                let log: Vec<Value> = outcome.log.iter().map(|(tick, message)| {
                    json!({"tick": tick, "at": time::format_tick(*tick, outcome.sys_clk_hz), "message": message})
                }).collect();
                json!({"status": "done", "tick": outcome.end_tick, "passed": outcome.passed,
                    "outcome": serde_json::to_value(&outcome).expect("scenario outcome serializes"),
                    "text": format!("{outcome}"), "log": log})
                .to_string()
            }
        }
    }

    pub(crate) fn stop(&mut self, system: &mut WebSystem) -> String {
        if self.run.is_none() {
            return json!({"status": "idle"}).to_string();
        }
        self.collect_tail(system);
        self.run = None;
        json!({"status": "stopped", "tick": system.current_tick()}).to_string()
    }

    pub(crate) fn drain_uart(&mut self, system: &mut WebSystem, port: u8) -> Vec<u8> {
        let idx = port as usize;
        if idx >= UART_PORTS {
            return Vec::new();
        }
        if let Some(run) = &self.run {
            let bytes = run.session().uart_tx(port);
            let new = &bytes[self.cursor[idx]..];
            self.cursor[idx] = bytes.len();
            let mut output = std::mem::take(&mut self.pending[idx]);
            output.extend_from_slice(new);
            return output;
        }
        let mut bytes = std::mem::take(&mut self.pending[idx]);
        bytes.extend(system.drain_uart_tx(port));
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_testkit::firmware;

    fn uart_firmware() -> Option<Vec<u8>> {
        firmware::build_c(env!("CARGO_MANIFEST_DIR"), "dma_uart_tx")
    }

    #[test]
    fn devices_panel_diagnostic() {
        let src = "\n  export const devices=['x']; export default async s=>{}";
        let err: Value = serde_json::from_str(&compile_script(src).unwrap_err()).unwrap();
        assert_eq!(err["status"], "compile_error");
        let d = &err["diagnostics"][0];
        assert_eq!(d["line"], 2);
        assert_eq!(d["column"], 3);
        assert!(
            d["message"]
                .as_str()
                .unwrap()
                .contains("SPI / I2C devices panel")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&compile(src)).unwrap()["diagnostics"],
            err["diagnostics"]
        );
    }
    #[test]
    fn compile_matches_executor_diagnostics() {
        assert_eq!(
            serde_json::from_str::<Value>(&compile("export default async function() {}")).unwrap(),
            json!({"ok": true})
        );
        let source = "enum X { A }";
        let error = ts::compile(source, FILE_NAME).unwrap_err();
        assert_eq!(
            serde_json::from_str::<Value>(&compile(source)).unwrap(),
            json!({"ok": false, "diagnostics": error.diagnostics})
        );
    }

    #[test]
    fn types_are_board_specific() {
        let text = types("pico").unwrap();
        assert!(text.starts_with("declare module \"mimop-scenario\""));
        assert!(text.contains("\"pico\""));
        assert!(!text.contains("\"arduino-uno\""));
    }

    #[test]
    fn blue_pill_types_include_only_bonded_pins_and_three_uarts() {
        let text = types("blue-pill").unwrap();
        assert!(text.contains(r#""blue-pill": 0 | 1 | 2;"#));
        assert!(text.contains(r#""PC13""#));
        assert!(!text.contains(r#""PC12""#));
        assert!(!text.contains(r#""B1""#));
    }

    #[test]
    fn nucleo_types_include_b1_and_external_adc_channels() {
        for (board, channels) in [
            (
                "nucleo-f446re",
                "0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15",
            ),
            (
                "nucleo-l476rg",
                "1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16",
            ),
            (
                "nucleo-g071rb",
                "0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 15 | 16 | 17 | 18",
            ),
        ] {
            let text = types(board).unwrap();
            assert!(text.contains(&format!(r#"type BoardName = "{board}";"#)));
            assert!(text.contains(&format!(r#""{board}": "B1";"#)));
            assert!(text.contains(&format!(r#""{board}": {channels};"#)));
        }
    }

    #[test]
    fn h743_types_include_user_button_and_vcp() {
        let text = types("nucleo-h743zi2").unwrap();
        assert!(text.contains(r#""nucleo-h743zi2": "B1";"#));
        assert!(text.contains(r#""nucleo-h743zi2": 0;"#));
    }
    #[test]
    fn h753_types_include_user_button_and_vcp() {
        let text = types("nucleo-h753zi").unwrap();
        assert!(text.contains(r#""nucleo-h753zi": "B1";"#));
        assert!(text.contains(r#""nucleo-h753zi": 0;"#));
    }

    #[test]
    fn nucleo_f411re_types_include_board_and_button() {
        let text = types("nucleo-f411re").unwrap();
        assert!(text.contains("nucleo-f411re"));
        assert!(text.contains("B1"));
    }

    #[test]
    fn sliced_run_matches_one_shot_and_streams_uart() {
        let Some(elf) = uart_firmware() else { return };
        let source = "export default async function(s) { await s.sleep('1ms'); }";
        let mut reference = WebSystem::new("pico").unwrap();
        reference.load_elf(&elf).unwrap();
        let expected = ts::run_ts(
            reference.scenario_board(),
            RunConfig {
                seed: 17,
                limit_ticks: None,
            },
            source,
            FILE_NAME,
        )
        .unwrap();
        let mut uart_reference = WebSystem::new("pico").unwrap();
        uart_reference.load_elf(&elf).unwrap();
        let mut runner = mimop_scenario::runner::Runner::new(
            uart_reference.scenario_board(),
            RunConfig {
                seed: 17,
                limit_ticks: None,
            },
        );
        let compiled = ts::compile(source, FILE_NAME).unwrap();
        let uart_outcome = ts::run_compiled_with_runner(&mut runner, compiled, |_, _| Ok(()));
        let expected_uart = runner.session_mut().uart_tx(0).to_vec();
        assert_eq!(
            serde_json::to_value(&uart_outcome).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        let mut system = WebSystem::new("pico").unwrap();
        system.load_elf(&elf).unwrap();
        let mut state = ScenarioState::default();
        let mut progress: Value = serde_json::from_str(&state.start(
            &mut system,
            compile_script(source).unwrap(),
            17,
            None,
        ))
        .unwrap();
        let mut streamed = Vec::new();
        for budget in [1, 997, u64::MAX] {
            streamed.extend(state.drain_uart(&mut system, 0));
            if progress["status"] == "running" {
                progress = serde_json::from_str(&state.resume(&mut system, budget)).unwrap();
            }
        }
        streamed.extend(state.drain_uart(&mut system, 0));
        assert_eq!(progress["status"], "done");
        assert_eq!(progress["outcome"], serde_json::to_value(expected).unwrap());
        assert_eq!(streamed, expected_uart);
        assert_eq!(state.drain_uart(&mut system, 0), b"");
    }

    #[test]
    fn pending_uart_preserves_binary_data_across_drains() {
        let mut system = WebSystem::new("pico").unwrap();
        let mut state = ScenarioState::default();
        for bytes in [&[0, 0xff, 0x80, 0xe3][..], &[0x81, 0x82]] {
            state.pending[0].extend_from_slice(bytes);
            assert_eq!(state.drain_uart(&mut system, 0), bytes);
        }
    }

    #[test]
    fn new_run_discards_undrained_output_of_the_previous_run() {
        let Some(elf) = uart_firmware() else { return };
        let mut system = WebSystem::new("pico").unwrap();
        system.load_elf(&elf).unwrap();
        let mut state = ScenarioState::default();
        let source = "export default async function(s) { await s.sleep('1s'); }";
        state.start(&mut system, compile_script(source).unwrap(), 0, None);
        state.resume(&mut system, 50_000);
        state.stop(&mut system);
        system.load_elf(&elf).unwrap();
        state.start(&mut system, compile_script(source).unwrap(), 0, None);
        assert_eq!(state.drain_uart(&mut system, 0), b"");
    }

    #[test]
    fn stop_releases_board_and_preserves_uart_tail() {
        let Some(elf) = uart_firmware() else { return };
        let mut system = WebSystem::new("pico").unwrap();
        system.load_elf(&elf).unwrap();
        let mut state = ScenarioState::default();
        state.start(
            &mut system,
            compile_script("export default async function(s) { await s.sleep('1s'); }").unwrap(),
            0,
            None,
        );
        assert!(state.active());
        state.resume(&mut system, 50_000);
        let first = state.drain_uart(&mut system, 0);
        let stopped: Value = serde_json::from_str(&state.stop(&mut system)).unwrap();
        assert_eq!(stopped["status"], "stopped");
        let tail = state.drain_uart(&mut system, 0);
        assert!(first.len() + tail.len() > 0);
        assert!(!state.active());
        assert!(system.step_one());
        assert_eq!(
            serde_json::from_str::<Value>(&state.stop(&mut system)).unwrap()["status"],
            "idle"
        );
    }
}
