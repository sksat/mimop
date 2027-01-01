use super::*;
use mimop::record::session::{Session, SessionOptions};
use mimop::scenario::runner::{Progress, RunConfig};
use mimop_scenario_ts::{dts, ts};

impl Native {
    pub(super) fn scenario_command(&mut self, kind: &str, v: &Value) -> Result<Value, String> {
        if kind == "scenario_types" {
            let board = dts::BoardTypeInfo::from_board(&self.board, self.emu.scenario_board_ref());
            return Ok(json!({"event":{"type":"scenario_types","dts":dts::generate(&[board])}}));
        }
        if kind == "scenario_stop" {
            self.scenario = None;
            self.outcome = json!({"type":"scenario_stopped","tick":self.emu.current_tick()});
            return Ok(Value::Null);
        }
        let source = v["source"].as_str().ok_or("Missing scenario")?;
        let compiled = ts::compile(source, "scenario.ts").and_then(|script| {
            if let Some((line, column)) = script.components_position {
                return Err(ts::CompileError {
                    diagnostics: vec![ts::CompileDiagnostic {
                        line,
                        column,
                        message: "Add components in the Components panel.".into(),
                    }],
                });
            }
            Ok(script)
        });
        if kind == "scenario_compile" {
            let diagnostics = compiled.err().map(|e| e.diagnostics).unwrap_or_default();
            return Ok(
                json!({"event":{"type":"scenario_compiled","requestId":v["requestId"],"diagnostics":diagnostics}}),
            );
        }
        if kind != "scenario_run" || !self.loaded || self.running {
            return Err("Load and pause firmware first.".into());
        }
        let script = match compiled {
            Ok(script) => script,
            Err(e) => {
                return Ok(
                    json!({"event":{"type":"scenario_compile_error","diagnostics":e.diagnostics}}),
                );
            }
        };
        let seed = v["seed"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or("Invalid seed")?;
        let limit_ticks = field(v, "limitTicks")?;
        self.reload(self.emu.configured_copy()?)?;
        self.scenario = Some(ts::TsRun::start(
            self.emu.scenario_board(),
            Session::new(SessionOptions { step_mode: true }),
            RunConfig { seed, limit_ticks },
            script,
            |_, _| Ok(()),
        ));
        Ok(Value::Null)
    }

    pub(super) fn scenario_slice(&mut self) {
        let Some(mut run) = self.scenario.take() else {
            return;
        };
        let progress = run.resume(self.emu.scenario_board(), 4096);
        for port in 0..RTT {
            let bytes = run.session().uart_tx(port as u8);
            self.streams[port].extend_from_slice(&bytes[self.scenario_cursor[port]..]);
            self.scenario_cursor[port] = bytes.len();
        }
        if let Progress::Done(result) = progress {
            self.outcome = match run.finish(self.emu.scenario_board()) {
                Ok(report) => {
                    for port in 0..RTT {
                        self.streams[port]
                            .extend_from_slice(&report.uart_tx[port][self.scenario_cursor[port]..]);
                    }
                    let log:Vec<_>=result.log.iter().map(|(tick,message)|json!({"tick":tick,"message":message,"at":mimop::scenario::time::format_tick(*tick,result.sys_clk_hz)})).collect();
                    json!({"type":"scenario_done","tick":result.end_tick,"passed":result.passed,"text":result.to_string(),"outcome":result,"log":log})
                }
                Err(message) => json!({"type":"scenario_error","message":message}),
            };
        } else {
            self.scenario = Some(run)
        }
    }
}
