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
    let zip = dist.join(format!("build-{}-image-default.zip", c.output));
    let files = Command::new("unzip").arg("-Z1").arg(&zip).output().unwrap();
    assert!(files.status.success(), "{files:?}");
    let names = String::from_utf8(files.stdout).unwrap();
    let tasks: Vec<_> = names
        .lines()
        .filter_map(|p| p.strip_prefix("elf/task/"))
        .filter(|s| !s.is_empty())
        .collect();
    assert!(!tasks.is_empty(), "{names}");
    humility_tasks(&dist, &zip, &c.board, &tasks);
    ethernet(&std::fs::read(dist.join("final.elf")).unwrap());
    let scratch = essiun_testkit::scratch::ScratchDir::new("hubris-case");
    let execute = |ticks: u64, flag: &str, path: &std::path::Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
        cmd.arg("run")
            .arg(dist.join("final.elf"))
            .args([
                "--board",
                &c.board,
                "--mmio",
                "strict",
                "--timeout",
                &ticks.to_string(),
                flag,
            ])
            .arg(path);
        let run = capture(&mut cmd);
        let result = check_clean_exit(&run).and_then(|_| {
            check_mmio(&run.stderr, &c.lenient)?;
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
    let json = std::fs::read_to_string(coverage).map_err(|e| format!("cov.json: {e}"))?;
    check_coverage(
        &std::fs::read(dist.join("kernel.elf")).unwrap(),
        &std::fs::read(dist.join("idle.elf")).unwrap(),
        &json,
        c.task_starts,
    )?;

    check_task_entries(&zip, &tasks, &json);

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
fn humility_tasks(dist: &std::path::Path, zip: &std::path::Path, board: &str, tasks: &[&str]) {
    use std::time::{Duration, Instant};
    if board != "nucleo-h743zi2" {
        return;
    }
    let Some(binary) = std::env::var_os("ESSIUN_HUMILITY") else {
        return;
    };
    let (_server, probe) = bmp::start(&dist.join("final.elf"), board);
    let run = |action: &str, timeout: Duration| {
        let mut cmd = Command::new("timeout");
        cmd.arg(timeout.as_secs().max(1).to_string()).arg(&binary);
        if action != "probe" {
            cmd.arg("-a").arg(zip);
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

fn ethernet(elf: &[u8]) {
    use essiun_core::{board::BoardSystem, time::Tick};
    use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
    use essiun_testkit::ethernet::*;
    fn advance(b: &mut Board, ticks: u64) {
        b.run_until(Tick(b.current_tick().0 + ticks));
        assert!(!b.is_halted(), "{}", b.debug_summary());
    }
    fn receive(b: &mut Board) -> Vec<u8> {
        for _ in 0..500 {
            advance(b, 2_000_000);
            let mut frames = b.take_ethernet_frames();
            if let Some(f) = frames.pop() {
                assert!(frames.is_empty(), "unexpected additional frames {frames:?}");
                return f.data;
            }
        }
        panic!("no Ethernet response {}", b.debug_summary())
    }
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    b.plug_ethernet();
    let peer = check_broadcast(&receive(&mut b));
    let probe = b"resolve";
    b.push_ethernet_frame(peer.echo_request(probe)).unwrap();
    let reply = answer_solicitation(&receive(&mut b));
    b.push_ethernet_frame(reply).unwrap();
    peer.check_echo(&receive(&mut b), probe);
    b.push_ethernet_frame(peer.solicitation()).unwrap();
    peer.check_advertisement(&receive(&mut b));
    for i in 0..2 {
        if i == 1 {
            b.unplug_ethernet();
            advance(&mut b, 120_000_000);
            b.plug_ethernet();
            advance(&mut b, 80_000_000);
        }
        let data = [i + 1; 64];
        b.push_ethernet_frame(peer.echo_request(&data)).unwrap();
        peer.check_echo(&receive(&mut b), &data);
    }
}

fn check_task_entries(zip: &std::path::Path, tasks: &[&str], json: &str) {
    use object::Object;
    use std::collections::BTreeSet;
    #[derive(Deserialize)]
    struct Coverage {
        instructions: Vec<Instruction>,
    }
    #[derive(Deserialize)]
    struct Instruction {
        addr: u64,
    }
    let coverage: Coverage = serde_json::from_str(json).unwrap();
    let executed: BTreeSet<_> = coverage.instructions.into_iter().map(|i| i.addr).collect();
    for task in tasks {
        let file = Command::new("unzip")
            .arg("-p")
            .arg(zip)
            .arg(format!("elf/task/{task}"))
            .output()
            .unwrap();
        assert!(file.status.success(), "missing task {task}");
        let entry = object::File::parse(file.stdout.as_slice()).unwrap().entry() & !1;
        assert!(
            executed.contains(&entry),
            "{task} entry {entry:#x} never executed"
        );
    }
}
