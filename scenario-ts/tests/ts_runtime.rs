#[path = "../../mimop/tests/common/mod.rs"]
mod common;
use common::{pico, uno};
use mimop::scenario::RunConfig;
use mimop::scenario::report::FailureKind;
use mimop::scenario::rust_api::{gpio, ticks};
use mimop_scenario_ts::ts::run_ts;

fn run(source: &str) -> mimop::scenario::report::ScenarioOutcome {
    run_ts(
        &mut pico(),
        RunConfig {
            seed: 42,
            limit_ticks: Some(1000),
        },
        source,
        "test.ts",
    )
    .unwrap()
}
#[test]
fn typescript_register_and_flash_faults_are_recorded() {
    let outcome = run(
        "export default function(s) { s.fault.regXor(0, 'r0', 1); s.fault.flashXor(0x10000100, 1); }",
    );
    assert!(outcome.passed, "{outcome}");
    assert!(outcome.inputs.iter().any(|i| i.action.contains("RegXor")));
    assert!(outcome.inputs.iter().any(|i| i.action.contains("FlashXor")));
    let invalid = run("export default function(s) { s.fault.regXor(0, 'xpsr', 1); }");
    assert_eq!(invalid.failure.unwrap().kind, FailureKind::ScriptError);
}
#[test]
fn uart_break_overload_and_missing_data_errors() {
    let run_break = |source: &str| {
        let mut board = pico();
        board.soc_mut().periph.uart0.write(0x030, 0x301);
        board
            .soc_mut()
            .periph
            .uart0
            .set_rx_baud_override(Some(115_200));
        run_ts(
            &mut board,
            RunConfig {
                seed: 42,
                limit_ticks: Some(1000),
            },
            source,
            "test.ts",
        )
        .unwrap()
    };
    let two = run_break("export default function(s) { s.fault.uartRxError(0, 'break'); }");
    assert!(two.passed, "{two}");
    assert!(
        two.inputs
            .iter()
            .any(|i| i.action.contains("UartRx") && i.action.contains("Break"))
    );
    for data in ["[]", "''"] {
        let old = run_break(&format!(
            "export default function(s) {{ s.fault.uartRxError(0, {data}, 'break'); }}"
        ));
        assert!(old.passed, "{old}");
    }
    for call in [
        "s.fault.uartRxError(0, undefined, 'framing')",
        "s.fault.uartRxError(0, 4, 'framing')",
    ] {
        let outcome = run(&format!("export default function(s) {{ {call}; }}"));
        let failure = outcome.failure.unwrap();
        assert_eq!(failure.kind, FailureKind::ScriptError);
        assert!(failure.site.is_some(), "{failure:?}");
    }
}
#[test]
fn scenario_fault_requests_are_recorded_and_rejected_by_capability() {
    let mut board = pico();
    board.soc_mut().dma.write_reg(
        0,
        0x2000_0200,
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    board.soc_mut().dma.write_reg(
        4,
        0x2000_0300,
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    board
        .soc_mut()
        .dma
        .write_reg(8, 20, mimop_rp_common::write_kind::WriteKind::Normal);
    board.soc_mut().dma.write_reg(
        0xc,
        1 | (1 << 4) | (1 << 5) | (63 << 15),
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    board.soc_mut().periph.uart0.write(0x030, 0x301);
    board
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let outcome = run_ts(&mut board, RunConfig { seed: 42, limit_ticks: Some(1000) }, "export default function(s) { s.fault.sramXor(0x20000100, 1); s.fault.dmaBusError(0, 'read'); s.fault.uartRxError(0, [65], 'framing'); }", "fault.ts").unwrap();
    assert!(outcome.passed, "{outcome}");
    assert!(outcome.inputs.iter().any(|i| i.action.contains("SramXor")));
    assert!(
        outcome
            .inputs
            .iter()
            .any(|i| i.action.contains("DmaBusError"))
    );
    assert!(outcome.inputs.iter().any(|i| i.action.contains("UartRx")));
    let watchdog = run("export default function(s) { s.fault.watchdogReset(); }");
    assert!(
        watchdog
            .inputs
            .iter()
            .any(|i| i.action.contains("WatchdogReset"))
    );
    let unsupported = run("export default function(s) { s.fault.uartRxError(0, [1], 'noise'); }");
    assert_eq!(unsupported.failure.unwrap().kind, FailureKind::ScriptError);
    let nucleo = run_ts(
        &mut mimop_nucleo_f411re::NucleoF411re::new(),
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        "export default function(s) { s.fault.dmaBusError(0, 'read'); }",
        "unsupported.ts",
    )
    .unwrap();
    assert_eq!(nucleo.failure.unwrap().kind, FailureKind::ScriptError);
}
#[test]
fn pico_scenario_reset_applies_at_boundary() {
    let mut board = pico();
    board
        .soc_mut()
        .set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
    let outcome = run_ts(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        "export default async function(s) { await s.sleep('80ns'); s.reset(); s.log('reset'); }",
        "reset.ts",
    )
    .unwrap();
    assert!(outcome.passed, "{outcome}");
    assert!(
        outcome
            .inputs
            .iter()
            .any(|input| input.action.contains("Reset"))
    );
    assert!(board.soc().current_tick.0 >= 10);
    let outcome = run_ts(
        &mut mimop_pico2::Pico2::new(),
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        "export default function(s) { s.reset(); }",
        "reset.ts",
    )
    .unwrap();
    assert!(outcome.passed, "{outcome}");
    assert!(
        outcome
            .inputs
            .iter()
            .any(|input| input.action.contains("Reset"))
    );
}

#[test]
fn uno_scenario_reset_applies_at_boundary() {
    use mimop::board::Board;
    let mut board = uno();
    let outcome = run_ts(
        &mut board,
        RunConfig {
            seed: 1,
            limit_ticks: Some(100),
        },
        "export default async function(s) { await s.sleep('437ns'); s.reset(); s.log('reset'); }",
        "uno_reset.ts",
    )
    .unwrap();
    assert!(outcome.passed, "{outcome}");
    let reset = outcome
        .inputs
        .iter()
        .find(|input| input.action.contains("Reset"))
        .unwrap();
    assert!(reset.tick > 0);
    assert!(board.current_tick().0 >= reset.tick);
    assert_eq!(board.soc().cpu.pc, 0);
}
#[test]
fn deep_recursion_is_a_script_error_with_source_site() {
    let source = "export default async function(s) { function f(n){ return f(n+1)+1; } f(0); }";
    let outcome = run(source);
    let failure = outcome.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError);
    assert_eq!(failure.message, "Maximum call stack size exceeded");
    assert_eq!(failure.site.unwrap().line, 1);
}

#[test]
fn math_intrinsics_use_software_bits_and_js_conversion_rules() {
    let source = r#"export default async function(s) {
      const bits = x => { const b = new ArrayBuffer(8); const d = new DataView(b); d.setFloat64(0,x); return d.getBigUint64(0).toString(16); };
      const unary = ['sin','cos','tan','asin','acos','atan','sinh','cosh','tanh','asinh','acosh','atanh','exp','expm1','log','log1p','log10','log2','cbrt'];
      s.log(...unary.map(name => bits(Math[name](name === 'acosh' ? 1.7 : 0.7))), bits(Math.atan2(0.7, 0.3)), bits(Math.pow(0.7, 1.5)), bits(Math.hypot(0.7, 0.3, 0.2)));
      if (!Number.isNaN(Math.pow(1, NaN)) || !Number.isNaN(Math.pow(-1, Infinity)) || Math.pow(NaN, 0) !== 1) throw Error('pow edge case');
      if (!Number.isNaN(Math.pow(-1, -Infinity)) || !Object.is(Math.pow(-0, 3), -0) || Math.pow(-0, -3) !== -Infinity || Math.pow(-Infinity, 3) !== -Infinity || Math.pow(-Infinity, 2) !== Infinity || Math.pow(2, Infinity) !== Infinity || Math.pow(0.5, -Infinity) !== Infinity) throw Error('pow signed edge');
      if (Math.hypot() !== 0 || Math.hypot(3) !== 3 || Math.hypot(NaN, Infinity) !== Infinity) throw Error('hypot edge case');
      if (!Object.is(Math.hypot(-0), 0)) throw Error('hypot negative zero');
      if (!Object.is(Math.sin(-0), -0) || !Object.is(Math.atan2(-0, 1), -0)) throw Error('negative zero');
      let order = ''; const a = { valueOf() { order += 'a'; return 3; } }, b = { valueOf() { order += 'b'; return 4; } };
      if (Math.hypot(a, b) !== 5 || order !== 'ab') throw Error('coercion order');
      Math.sin(0, b); Math.pow(2, 3, b);
      if (order !== 'ab') throw Error('unused argument coerced');
      try { Math.sin(1n); throw Error('accepted bigint'); } catch (e) { if (!(e instanceof TypeError)) throw e; }
      for (const name of ['sin', 'atan2', 'hypot', 'pow']) {
        const f = Math[name], d = Object.getOwnPropertyDescriptor(Math, name);
        if (f.name !== name || f.length !== (name === 'sin' ? 1 : 2) || !d.writable || d.enumerable || !d.configurable || 'prototype' in f) throw Error('metadata ' + name);
        let constructed = false; try { new f(1, 2); constructed = true; } catch (e) { if (!(e instanceof TypeError)) throw e; }
        if (constructed) throw Error('constructible ' + name);
      }
    }"#;
    let outcome = run(source);
    assert!(outcome.passed, "{outcome}");
    let bits = outcome.log[0].1.split_whitespace().collect::<Vec<_>>();
    let expected = [
        libm::sin(0.7),
        libm::cos(0.7),
        libm::tan(0.7),
        libm::asin(0.7),
        libm::acos(0.7),
        libm::atan(0.7),
        libm::sinh(0.7),
        libm::cosh(0.7),
        libm::tanh(0.7),
        libm::asinh(0.7),
        libm::acosh(1.7),
        libm::atanh(0.7),
        libm::exp(0.7),
        libm::expm1(0.7),
        libm::log(0.7),
        libm::log1p(0.7),
        libm::log10(0.7),
        libm::log2(0.7),
        libm::cbrt(0.7),
        libm::atan2(0.7, 0.3),
        libm::pow(0.7, 1.5),
        libm::hypot(libm::hypot(libm::hypot(0.0, 0.7), 0.3), 0.2),
    ];
    assert_eq!(bits, expected.map(|x| format!("{:x}", x.to_bits())));
}
#[test]
fn duration_helpers_format_and_reject_invalid_numbers() {
    let outcome = run(r#"export default async function(s) {
      s.log(s.ms(2), s.us(0.5), s.ns(3), s.sec(1.25));
      for (const value of [-1, NaN, Infinity, -Infinity]) {
        for (const helper of [s.ms, s.us, s.ns, s.sec]) {
          try { helper(value); throw new Error('accepted invalid duration'); }
          catch (error) { if (!(error instanceof RangeError)) throw error; }
        }
      }
    }"#);
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.log[0].1, "2ms 0.5us 3ns 1.25s");
}
#[test]
fn runaway_budget_is_per_quiescence() {
    let runaway = run("export default async function(s) { while (true) {} }");
    let failure = runaway.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError, "{runaway}");
    assert!(
        failure
            .message
            .contains("did not yield within the runaway budget")
    );

    let mut board = pico();
    let yielding = run_ts(
        &mut board,
        RunConfig { seed: 0, limit_ticks: Some(300_000) },
        "export default async function(s) { for (let i=0; i<300; i++) { let sum=0; for (let j=0; j<5000; j++) sum+=j; await s.sleep('1us'); } }",
        "yielding.ts",
    ).unwrap();
    assert!(yielding.passed, "{yielding}");
}

#[test]
fn observing_pin_outside_drive_mask_is_allowed() {
    let mut board = mimop_pico2::Pico2::new();
    let outcome = run_ts(
        &mut board,
        RunConfig { seed: 0, limit_ticks: Some(100) },
        "export default async function(s) { await s.wait(s.gpio(40).low()); try { s.gpio(40).set(true); } catch(e) { s.log(e.message); } }",
        "pico2.ts",
    ).unwrap();
    assert!(outcome.passed, "{outcome}");
    assert!(outcome.log[0].1.contains("unsupported GPIO pin 40"));
}
#[test]
fn gpio_wait_and_repeat_are_deterministic() {
    let source = "export default async function(s) { s.gpio('GP2').set(true); const e = await s.wait(s.gpio(25).rise(), {within:'1ms'}); s.log(e.tick); }";
    let first = run(source);
    assert!(first.passed, "{first}");
    assert_eq!(first.log[0].1, "8");
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&run(source)).unwrap()
    );
}
#[test]
fn deadline_rejection_is_catchable_and_uncaught_keeps_kind() {
    let caught = run(
        "export default async function(s) { try { await s.wait(s.gpio(25).rise(),{within:'1ns'}); } catch(e) { s.log(e.kind); } }",
    );
    assert!(caught.passed, "{caught}");
    assert_eq!(caught.log[0].1, "WaitTimeout");
    let failed =
        run("export default async function(s) { await s.wait(s.gpio(25).rise(),{within:'1ns'}); }");
    assert_eq!(
        failed.failure.as_ref().unwrap().kind,
        FailureKind::WaitTimeout
    );
    assert_eq!(
        failed.failure.as_ref().unwrap().site.as_ref().unwrap().file,
        "test.ts"
    );
    assert!(
        (42..=85).contains(
            &failed
                .failure
                .as_ref()
                .unwrap()
                .site
                .as_ref()
                .unwrap()
                .column
        )
    );
}
#[test]
fn deterministic_environment_and_rng() {
    let o = run(
        "export default async function(s) { s.log(typeof Date,typeof setTimeout,typeof performance,typeof WeakRef,typeof FinalizationRegistry); try { Math.random(); } catch(e) { s.log(e.message); } s.log(s.rng('bounce').nextU64()); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(
        o.log[0].1,
        "undefined undefined undefined undefined undefined"
    );
    assert!(o.log[1].1.contains("disabled"));
    assert_eq!(o.log[2].1, "17943526707046344753");
}
#[test]
fn promise_all_and_spawned_task() {
    let source = "export default async function(s) { s.gpio(2).set(true); s.spawn(async () => { await s.sleep('80ns'); s.log('spawn'); }); await Promise.all([s.wait(s.gpio(25).rise(),{within:'1ms'}),s.sleep('80ns')]); s.log('main'); }";
    let o = run(source);
    assert!(o.passed, "{o}");
    assert!(o.log.iter().any(|(_, text)| text == "spawn"));
    assert!(o.log.iter().any(|(_, text)| text == "main"));
}
#[test]
fn first_spawn_rejection_wins() {
    let outcome = run(
        "export default async function(s) { s.spawn(async () => { throw new Error('first'); }); s.spawn(async () => { throw new Error('second'); }); }",
    );
    assert!(
        outcome.failure.as_ref().unwrap().message.contains("first"),
        "{outcome}"
    );
}
#[test]
fn monitor_violation_stops_both_drivers_before_resumption() {
    let source = "export default async function(s) { s.monitor.never(s.gpio(25).rise()); s.spawn(async () => { await s.wait(s.gpio(25).rise()); s.gpio(2).set(false); s.log('resumed after violation'); }); s.gpio(2).set(true); await s.sleep('10us'); }";
    let js = run(source);
    let rust = mimop::scenario::run(
        &mut pico(),
        RunConfig {
            seed: 42,
            limit_ticks: Some(1000),
        },
        |s| async move {
            s.monitor().never(gpio(25).rise());
            let child = s.clone();
            s.spawn(async move {
                child.wait(gpio(25).rise()).await?;
                child.gpio(2)?.set(false)?;
                child.log("resumed after violation");
                Ok(())
            });
            s.gpio(2)?.set(true)?;
            s.sleep(ticks(1250)).await?;
            Ok(())
        },
    );
    let jf = js.failure.as_ref().unwrap();
    let rf = rust.failure.as_ref().unwrap();
    assert_eq!(jf.kind, FailureKind::MonitorViolation);
    assert_eq!(jf.kind, rf.kind);
    assert_eq!(jf.tick, rf.tick);
    assert_eq!(js.log, rust.log);
    assert_eq!(js.inputs, rust.inputs);
    assert_eq!(js.inputs.len(), 1);
    assert!(
        !js.log
            .iter()
            .any(|(_, text)| text.contains("resumed after violation"))
    );
    assert!(!jf.recent_gpio.is_empty());
}
#[test]
fn monitor_violation_has_site() {
    let source = "export default async function(s) {\n  s.monitor.implies(s.gpio(25).rise(),s.gpio(24).rise(),'1ns');\n  s.gpio(2).set(true);\n  await s.sleep('1us');\n}";
    let o = run(source);
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::MonitorViolation,
        "{o}"
    );
    assert_eq!(o.failure.as_ref().unwrap().site.as_ref().unwrap().line, 2);
    assert_eq!(
        o.failure.as_ref().unwrap().condition.as_deref(),
        Some("rise(gpio25) -> rise(gpio24) within 8ns")
    );
}
#[test]
fn unhandled_rejection_is_script_error() {
    let o = run(
        "export default async function(s) { Promise.reject(new Error('orphan')); await s.sleep('1ns'); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("orphan"));
}
#[test]
fn spawn_outlives_main_and_count_mismatch_can_be_caught() {
    let o = run(
        "export default async function(s) { const c=s.count(s.gpio(25).rise()); try { c.expect(1); } catch(e) { s.log(e.kind); } s.spawn(async () => { await s.sleep('100ns'); s.log('child'); }); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "CountMismatch");
    assert_eq!(o.log[1].1, "child");
    assert!(o.end_tick > 0);
}
#[test]
fn fabricated_from_event_is_rejected() {
    let o = run(
        "export default async function(s) { await s.wait(s.gpio(25).rise(), {from:{tick:0n}}); }",
    );
    assert_eq!(o.failure.as_ref().unwrap().kind, FailureKind::ScriptError);
}
#[test]
fn evaluated_module_import_has_no_loader() {
    let o = run(
        "export default async function(s) { try { await eval(\"import('x')\"); } catch(e) { s.log('blocked'); } }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "blocked");
}
#[test]
fn uno_named_pins_drive_mirror() {
    let mut board = uno();
    let o=run_ts(&mut board,RunConfig { seed:0,limit_ticks:Some(1000) },"export default async function(s) { s.gpio('D2').set(true); await s.wait(s.gpio('D13').rise(),{within:'1ms'}); }","uno.ts").unwrap();
    assert!(o.passed, "{o}");
}
#[test]
fn uno_rejects_rp_aliases_at_runtime() {
    let mut board = uno();
    let outcome = run_ts(
        &mut board,
        RunConfig {
            seed: 0,
            limit_ticks: Some(100),
        },
        "export default async function(s) { s.gpio('GP13').set(true); }",
        "uno.ts",
    )
    .unwrap();
    let failure = outcome.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ScriptError);
    assert!(failure.message.contains("unknown pin GP13"), "{outcome}");
}
#[test]
fn count_mismatch_uses_registration_site() {
    let o = run(
        "export default async function(s) {\n const c=s.count(s.gpio(25).rise());\n c.expect(1);\n}",
    );
    let failure = o.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::CountMismatch, "{o}");
    assert_eq!(failure.site.as_ref().unwrap().line, 2);
}
#[test]
fn rejected_uart_input_retains_request_site() {
    let o =
        run("export default async function(s) {\n s.uart(0).send('x');\n await s.sleep('1ns');\n}");
    let failure = o.failure.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::InputRejected, "{o}");
    assert_eq!(failure.site.as_ref().unwrap().line, 2);
}
#[test]
fn regex_flags_are_checked_at_registration() {
    let o = run("export default async function(s) { await s.wait(s.uart(0).line(/x/g)); }");
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("regex flag"));
}
#[test]
fn event_from_bound_is_accepted() {
    let o = run(
        "export default async function(s) { s.gpio(2).set(true); const e=await s.wait(s.gpio(25).rise(),{within:'1ms'}); const level=await s.wait(s.gpio(25).high(),{from:e,within:'0ns'}); s.log(level.tick); }",
    );
    assert!(o.passed, "{o}");
    assert_eq!(o.log[0].1, "8");
}
#[test]
fn state_combinators_run_in_engine() {
    let o = run(
        "export default async function(s) { s.monitor.always(s.all(s.gpio(2).isLow(),s.not(s.gpio(25).isHigh()))); s.gpio(2).set(true); await s.sleep('1us'); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::MonitorViolation,
        "{o}"
    );
}
#[test]
fn spawned_rejection_fails_run() {
    let o = run(
        "export default async function(s) { s.spawn(async () => { await s.sleep('1ns'); throw new Error('child failed'); }); }",
    );
    assert_eq!(
        o.failure.as_ref().unwrap().kind,
        FailureKind::ScriptError,
        "{o}"
    );
    assert!(o.failure.as_ref().unwrap().message.contains("child failed"));
}

#[test]
fn components_runtime_line() {
    let outcome = run(
        "export const components = [\n 'spi-echo,sck=PA5,mosi=PA7'\n];\nexport default async function(s) {\n throw new Error('oops');\n}",
    );
    assert_eq!(outcome.failure.unwrap().site.unwrap().line, 5);
}

#[test]
fn usb_scenario_records_cable_and_rejects_invalid_endpoint() {
    let outcome = run("export default s => {s.usb({cable:true});s.usb({cable:false})}");
    assert!(outcome.passed, "{outcome}");
    assert_eq!(outcome.inputs.len(), 2);
    let bad = run("export default s => s.usb({transfer:{in:{endpoint:0,size:64,length:8}}})");
    assert!(
        bad.failure
            .unwrap()
            .message
            .contains("invalid USB transfer")
    );
}
