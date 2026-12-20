use essiun_testkit::{hubris::*, os_layer::*};
use libtest_mimic::{Arguments, Failed, Trial};
use serde::Deserialize;
use std::{process::Command, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    case: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    board: String,
    app: String,
    output: String,
    tick_hz: u64,
    seconds: f64,
    lenient: Vec<String>,
    lenient_reason: String,
    led_pin: u8,
    led: Vec<Led>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Led {
    at: f64,
    on: bool,
}

fn run(env: &HubrisEnv, c: &Case) -> Result<(), String> {
    let elf = env.build(&c.app, &c.output);
    let mask = 1u64 << c.led_pin;
    let full = std::iter::once((c.seconds, None));
    for (seconds, on) in full.chain(c.led.iter().map(|led| (led.at, Some(led.on)))) {
        let ticks = (seconds * c.tick_hz as f64).round() as u64;
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
        cmd.arg(if on.is_some() { "check" } else { "run" })
            .arg(&elf)
            .args([
                "--board",
                &c.board,
                "--timeout",
                &ticks.to_string(),
                "--mmio",
                "lenient",
            ]);
        if let Some(on) = on {
            let value = if on { mask } else { 0 };
            cmd.args([
                "--expect-no-halt",
                "--assert",
                &format!("(gpio_oe & {mask}) == {mask}"),
                "--assert",
                &format!("(gpio_out & {mask}) == {value}"),
            ]);
        }
        let run = capture(&mut cmd);
        let result = check_clean_exit(&run).and_then(|_| {
            check_mmio(&run.stderr, &c.lenient)
                .map_err(|err| format!("{err} ({})", c.lenient_reason))
        });
        apply_known_failure(None, result, &run).map_err(|err| match on {
            None => format!("full run ({seconds} s): {err}"),
            Some(on) => format!("LED at {seconds} s (on={on}): {err}"),
        })?;
    }
    Ok(())
}

fn main() {
    let args = Arguments::from_args();
    let manifest: Manifest = toml::from_str(include_str!("hubris/cases.toml")).unwrap();
    let env = HubrisEnv::detect(env!("CARGO_MANIFEST_DIR")).map(Arc::new);
    if let Err(reason) = &env {
        eprintln!("hubris cases ignored: {reason}");
    }
    let trials = manifest
        .case
        .into_iter()
        .map(|case| {
            let env = env.clone();
            let ignored = env.is_err();
            Trial::test(format!("{}::{}", case.name, case.board), move || {
                let env = env.map_err(Failed::from)?;
                run(&env, &case).map_err(Failed::from)
            })
            .with_ignored_flag(ignored)
        })
        .collect();
    libtest_mimic::run(&args, trials).exit();
}
