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
    ticks: u64,
    lenient: Vec<String>,
    lenient_reason: String,
    op_limits: Vec<String>,
    task_starts: u64,
    led_name: String,
    led_period_ticks: u64,
    led_tolerance_ticks: u64,
    led_intervals: u32,
    led_timeout_ticks: u64,
}

fn led_scenario(c: &Case) -> String {
    // The PLL changes after reset, so scenario durations would use the wrong clock.
    format!(
        r#"import type {{ Scenario }} from "essiun-scenario";
export default async function (s: Scenario<"{board}">) {{
    const led = s.gpio("{pin}");
    const period = {period}n;
    const tolerance = {tolerance}n;
    let previous = (await s.wait(led.edge())).tick;
    for (let i = 0; i < {intervals}; i++) {{
        const edge = await s.wait(led.edge());
        const delta = edge.tick - previous;
        if (delta < period - tolerance || delta > period + tolerance) {{
            throw new Error(`{pin} interval ${{i + 1}} was ${{delta}} ticks, expected ${{period}} ± ${{tolerance}}`);
        }}
        previous = edge.tick;
    }}
}}
"#,
        board = c.board,
        pin = c.led_name,
        period = c.led_period_ticks,
        tolerance = c.led_tolerance_ticks,
        intervals = c.led_intervals
    )
}

fn run(env: &HubrisEnv, c: &Case) -> Result<(), String> {
    let dist = env.build(&c.app, &c.output);
    humility_tasks(&dist, &c.output, &c.board);
    let scratch = essiun_testkit::scratch::ScratchDir::new("hubris-case");
    let execute = |ticks: u64, flag: &str, path: &std::path::Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
        cmd.arg("run")
            .arg(dist.join("final.elf"))
            .args([
                "--board",
                &c.board,
                "--mmio",
                "lenient",
                "--timeout",
                &ticks.to_string(),
                flag,
            ])
            .arg(path);
        let run = capture(&mut cmd);
        let result = check_clean_exit(&run).and_then(|_| {
            check_mmio(&run.stderr, &c.lenient)
                .map_err(|err| format!("{err} ({})", c.lenient_reason))?;
            check_warning_kinds(
                &run.stderr,
                "warning: operating condition: ",
                "operating-limit",
                &c.op_limits,
            )?;
            if flag == "--scenario"
                && !run.stdout.contains("scenario passed")
                && !run.stderr.contains("scenario passed")
            {
                return Err("LED scenario did not pass".into());
            }
            Ok(())
        });
        apply_known_failure(None, result, &run).map_err(|err| format!("{flag}: {err}"))
    };

    let coverage = scratch.join("cov.json");
    execute(c.ticks, "--coverage-json", &coverage)?;
    check_coverage(
        &std::fs::read(dist.join("kernel.elf")).unwrap(),
        &std::fs::read(dist.join("idle.elf")).unwrap(),
        &std::fs::read_to_string(coverage).map_err(|e| format!("cov.json: {e}"))?,
        c.task_starts,
    )?;

    let scenario = scratch.join("led.ts");
    std::fs::write(&scenario, led_scenario(c)).unwrap();
    execute(c.led_timeout_ticks, "--scenario", &scenario)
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

#[path = "support/bmp.rs"]
mod bmp;
fn humility_tasks(dist: &std::path::Path, name: &str, board: &str) {
    use std::time::{Duration, Instant};
    if board != "nucleo-h743zi2" {
        return;
    }
    let Some(binary) = std::env::var_os("ESSIUN_HUMILITY") else {
        return;
    };
    let zip = dist.join(format!("build-{name}-image-default.zip"));
    let files = Command::new("unzip").arg("-Z1").arg(&zip).output().unwrap();
    assert!(files.status.success(), "{files:?}");
    let names = String::from_utf8(files.stdout).unwrap();
    let tasks: Vec<_> = names
        .lines()
        .filter_map(|p| p.strip_prefix("elf/task/"))
        .filter(|s| !s.is_empty())
        .collect();
    assert!(!tasks.is_empty(), "{names}");
    let (_server, probe) = bmp::start(&dist.join("final.elf"), board);
    let run = |action: &str, timeout: Duration| {
        let mut cmd = Command::new("timeout");
        cmd.arg(timeout.as_secs().max(1).to_string()).arg(&binary);
        if action != "probe" {
            cmd.arg("-a").arg(&zip);
        }
        cmd.args(["-p", &probe, action]).output().unwrap()
    };
    let limit = Duration::from_secs(60);
    let deadline = Instant::now() + limit;
    loop {
        let out = run("tasks", deadline.saturating_duration_since(Instant::now()));
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.success()
            && tasks
                .iter()
                .all(|task| stdout.split_whitespace().any(|s| s == *task))
        {
            break;
        }
        assert!(Instant::now() < deadline, "expected {tasks:?}, got {out:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
    let regs = run("registers", limit);
    assert!(
        regs.status.success()
            && String::from_utf8_lossy(&regs.stdout)
                .lines()
                .any(|l| l.trim_start().starts_with("PC")),
        "{regs:?}"
    );
    let info = run("probe", limit);
    assert!(
        info.status.success() && String::from_utf8_lossy(&info.stdout).contains("STM32H7"),
        "{info:?}"
    );
}
