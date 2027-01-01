//! CLI for building fixtures, measuring one workload, and running the gate.

use mimop_icount::{
    BUILD_RUSTC,
    baseline::{Baseline, Entry},
    callgrind, gate, workloads,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    thread,
};

const USAGE: &str = "Usage: mimop-icount <command> [options]

Commands:
  list
  build-firmware --out DIR
  run --workload ID --fw-dir DIR [--amount N] [--warmup TICKS]
      --amount means ticks for run_until, calls for step_one.
      Defaults: 2,000,000 ticks or 500,000 calls; warmup: 200,000 ticks.
  gate --fw-dir DIR --baseline FILE --out-dir DIR [--jobs N]
       [--valgrind PATH] [--only SUBSTR] [--update]
      --only compares selected workloads; --update --only merges them.
      --only rp2040/dma_cpu_game/run_until measures the web sample dma-cpu-gamepico,
      which has to be in DIR as rp2040/dma_cpu_game.elf.
";

fn flag(args: &[String], name: &str) -> Result<Option<String>, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            let v = args
                .get(i + 1)
                .ok_or_else(|| format!("{name} needs a value"))?;
            found = Some(v.clone());
            i += 2;
        } else {
            i += 1;
        }
    }
    Ok(found)
}
fn required(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name)?.ok_or_else(|| format!("missing {name}"))
}
fn number(args: &[String], name: &str, default: u64) -> Result<u64, String> {
    flag(args, name)?.map_or(Ok(default), |s| {
        s.parse().map_err(|_| format!("invalid {name}: {s}"))
    })
}
fn reject_unknown(args: &[String], known: &[&str]) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--update" {
            if !known.contains(&"--update") {
                return Err("unknown --update".into());
            }
            i += 1;
            continue;
        }
        if !known.contains(&args[i].as_str()) {
            return Err(format!("unknown option: {}", args[i]));
        }
        i += 2;
        if i > args.len() {
            return Err("option needs value".into());
        }
    }
    Ok(())
}
fn path(args: &[String], name: &str) -> Result<PathBuf, String> {
    Ok(PathBuf::from(required(args, name)?))
}
/// What the executable says about the measured entry point, for a zero-Ir
/// failure that only reproduces on one host.
fn measured_symbol_diagnostic(exe: &Path) -> String {
    match Command::new("nm").arg(exe).output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let hits: Vec<&str> = text
                .lines()
                .filter(|l| l.contains("mimop_icount_measured"))
                .collect();
            format!("nm {}: {:?}", exe.display(), hits)
        }
        Ok(out) => format!("nm exited {}", out.status),
        Err(e) => format!("nm unavailable: {e}"),
    }
}

fn callgrind_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.callgrind", id.replace('/', "__")))
}
fn measure_one(
    id: &str,
    fw: &Path,
    out: &Path,
    valgrind: &str,
    exe: &Path,
) -> Result<(Entry, workloads::PathStats), String> {
    let file = callgrind_path(out, id);
    let log = out.join(format!("{}.log", id.replace('/', "__")));
    let output = Command::new(valgrind)
        .arg("--tool=callgrind")
        .arg("--collect-atstart=no")
        // The wildcard also matches a decorated name (e.g. a linker-local alias)
        // should a toolchain emit one for the measured entry point.
        .arg("--toggle-collect=*mimop_icount_measured*")
        .arg(format!("--callgrind-out-file={}", file.display()))
        .arg(exe)
        .arg("run")
        .args(["--workload", id, "--fw-dir"])
        .arg(fw)
        .output()
        .map_err(|e| {
            let reason = format!("valgrind: {e}");
            let _ = std::fs::write(&log, &reason);
            reason
        })?;
    std::fs::write(&log, &output.stderr).map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "child exited {}; inspect {}",
            output.status,
            log.display()
        ));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    let result = stdout
        .lines()
        .find_map(|l| l.strip_prefix("ICOUNT_RESULT "))
        .ok_or_else(|| format!("{id}: missing ICOUNT_RESULT"))?;
    #[derive(serde::Deserialize)]
    struct ResultLine {
        id: String,
        ticks: u64,
        firmware: String,
        path: workloads::PathStats,
    }
    let parsed: ResultLine = serde_json::from_str(result).map_err(|e| e.to_string())?;
    if parsed.id != id || parsed.ticks == 0 {
        return Err(format!("{id}: invalid result"));
    }
    let ir = callgrind::parse_ir(&std::fs::read_to_string(&file).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{e}; {}", measured_symbol_diagnostic(exe)))?;
    Ok((
        Entry {
            ticks: parsed.ticks,
            ir,
            firmware: Some(parsed.firmware),
            tolerance_pct: None,
        },
        parsed.path,
    ))
}
fn host_glibc() -> String {
    Command::new("getconf")
        .arg("GNU_LIBC_VERSION")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default()
        .trim()
        .to_owned()
}
fn host_cpu() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("model name")
                    .and_then(|v| v.split_once(':'))
                    .map(|(_, v)| v.trim().to_owned())
            })
        })
        .unwrap_or_default()
}
fn gate_command(args: &[String]) -> Result<i32, String> {
    reject_unknown(
        args,
        &[
            "--fw-dir",
            "--baseline",
            "--out-dir",
            "--valgrind",
            "--jobs",
            "--update",
            "--only",
        ],
    )?;
    let fw = path(args, "--fw-dir")?;
    let baseline = path(args, "--baseline")?;
    let out = path(args, "--out-dir")?;
    let valgrind = flag(args, "--valgrind")?.unwrap_or("valgrind".into());
    let jobs = number(
        args,
        "--jobs",
        thread::available_parallelism().map_or(1, |n| n.get() as u64),
    )? as usize;
    if jobs == 0 {
        return Err("--jobs must be positive".into());
    }
    let update = args.iter().any(|a| a == "--update");
    let only = flag(args, "--only")?;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let version = Command::new(&valgrind)
        .arg("--version")
        .output()
        .map_err(|e| format!("valgrind version: {e}"))?;
    if !version.status.success() {
        return Err("valgrind --version failed".into());
    }
    let version = String::from_utf8(version.stdout)
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let old = match std::fs::read_to_string(&baseline) {
        Ok(s) => Some(Baseline::from_toml(&s)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let firmware_toolchains = match std::fs::read_to_string(fw.join("toolchains.txt")) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("toolchains.txt: {e}")),
    };
    let glibc = host_glibc();
    let cpu = host_cpu();
    if update
        && only.is_some()
        && let Some(base) = &old
    {
        base.check_partial_update(&version, BUILD_RUSTC, &glibc, &cpu, &firmware_toolchains)?;
    }
    let ids: Vec<_> = workloads::ids()
        .into_iter()
        .filter(|id| only.as_ref().is_none_or(|s| id.contains(s)))
        .chain(
            only.clone()
                .filter(|s| s.as_str() == workloads::DMA_CPU_GAME),
        )
        .collect();
    if ids.is_empty() {
        return Err("no workloads selected".into());
    }
    let queue = Arc::new(Mutex::new(ids));
    let results = Arc::new(Mutex::new(Vec::new()));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    thread::scope(|scope| {
        for _ in 0..jobs.min(queue.lock().unwrap().len()) {
            let queue = Arc::clone(&queue);
            let results = Arc::clone(&results);
            let fw = &fw;
            let out = &out;
            let valgrind = &valgrind;
            let exe = &exe;
            scope.spawn(move || {
                loop {
                    let id = queue.lock().unwrap().pop();
                    let Some(id) = id else { break };
                    let result = measure_one(&id, fw, out, valgrind, exe);
                    results.lock().unwrap().push((id, result));
                }
            });
        }
    });
    let mut current = BTreeMap::new();
    let mut failures = Vec::new();
    let mut paths = BTreeMap::new();
    for (id, result) in results.lock().unwrap().drain(..) {
        match result {
            Ok((entry, path)) => {
                paths.insert(id.clone(), path);
                current.insert(id, entry);
            }
            Err(reason) => failures.push((id, reason)),
        }
    }
    if !failures.is_empty() {
        failures.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, reason) in failures {
            eprintln!(
                "{id}: {reason}; log: {}",
                out.join(format!("{}.log", id.replace('/', "__"))).display()
            );
        }
        return Ok(2);
    }
    if update {
        for (id, path) in &paths {
            if let Some(reason) = path.violation() {
                return Err(format!("{id} path guard: {reason}"));
            }
        }
    }
    let candidate = Baseline::candidate(
        &current,
        &version,
        BUILD_RUSTC,
        firmware_toolchains.clone(),
        glibc,
        cpu,
        old.as_ref(),
        only.is_some(),
    );
    let candidate_text = candidate.to_toml()?;
    std::fs::write(out.join("icount-baseline.toml"), &candidate_text).map_err(|e| e.to_string())?;
    if update {
        std::fs::write(&baseline, &candidate_text).map_err(|e| e.to_string())?;
        println!("updated {}", baseline.display());
        return Ok(0);
    }
    let baseline_missing = old.is_none();
    let old = old
        .unwrap_or_else(|| Baseline {
            meta: candidate.meta.clone(),
            workloads: BTreeMap::new(),
        })
        .selected(only.as_deref());
    let mut report = gate::compare(&old, &current, &paths, &version, BUILD_RUSTC);
    if !old.meta.glibc.is_empty()
        && (old.meta.glibc != candidate.meta.glibc || old.meta.cpu != candidate.meta.cpu)
    {
        report.environment_warning = Some(format!(
            "host differs: {} -> {}, CPU {} -> {}",
            old.meta.glibc, candidate.meta.glibc, old.meta.cpu, candidate.meta.cpu
        ));
    }
    println!(
        "Host: {}; CPU: {}",
        candidate.meta.glibc, candidate.meta.cpu
    );
    if let Some(w) = &report.environment_warning {
        println!("::warning::{w}");
    }
    if baseline_missing {
        println!(
            "::error::baseline missing: run gate --update in the pinned CI environment, or take icount-baseline.toml from the icount-report artifact"
        );
    }
    for row in &report.rows {
        if let Some(percent) = row.large_regression() {
            println!(
                "::error::{} large regression: {percent:+.1}% instructions per tick",
                row.id
            );
        }
    }
    print!("{}", report.plain());
    if let Ok(summary) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(summary)
            .map_err(|e| e.to_string())?;
        writeln!(
            f,
            "\n## Instruction count gate\n\nHost: {}; CPU: {}\n\n{}",
            candidate.meta.glibc,
            candidate.meta.cpu,
            report.markdown()
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(e) = &report.environment_error {
        println!("::error::{e}");
    }
    for row in &report.rows {
        match row.status {
            gate::Status::PathGuard => println!(
                "::error::{} path guard: {}",
                row.id,
                row.path
                    .as_ref()
                    .and_then(|p| p.violation())
                    .unwrap_or_default()
            ),
            gate::Status::Regressed => println!(
                "::error::{} regressed; inspect {}",
                row.id,
                callgrind_path(&out, &row.id).display()
            ),
            gate::Status::FirmwareChanged => println!(
                "::error::{} firmware bytes changed (source edit or firmware toolchain change); regenerate this workload's baseline in the CI environment",
                row.id
            ),
            gate::Status::Improved => println!(
                "::notice::{} improved; run mimop-icount gate --fw-dir {} --baseline {} --out-dir {} --update --only {} (in the pinned container), or copy icount-baseline.toml from icount-report",
                row.id,
                fw.display(),
                baseline.display(),
                out.display(),
                row.id
            ),
            gate::Status::MissingBaseline => println!(
                "::error::{} missing from baseline; add it with --update",
                row.id
            ),
            gate::Status::NotMeasured => {
                println!("::error::{} baseline entry was not measured", row.id)
            }
            gate::Status::Ok => {}
        }
    }
    if report.failed() {
        if report
            .rows
            .iter()
            .any(|row| row.status == gate::Status::FirmwareChanged)
            && !firmware_toolchains.is_empty()
        {
            println!("Firmware toolchains:\n{}", firmware_toolchains.join("\n"));
        }
        println!(
            "Inspect: callgrind_annotate --inclusive=yes <file> (files in {}). Compare with the base branch using the same runner/compiler. If intended, update from the CI icount-report artifact or run --update; see perf/README.md.",
            out.display()
        );
        Ok(1)
    } else {
        Ok(0)
    }
}
fn main_result() -> Result<i32, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        print!("{USAGE}");
        return Ok(0);
    };
    match command.as_str() {
        "--help" | "-h" if rest.is_empty() => {
            print!("{USAGE}");
            Ok(0)
        }
        "list" => {
            if !rest.is_empty() {
                return Err("list takes no options".into());
            }
            for id in workloads::ids() {
                println!("{id}");
            }
            Ok(0)
        }
        "build-firmware" => {
            reject_unknown(rest, &["--out"])?;
            workloads::build_all(&path(rest, "--out")?)?;
            Ok(0)
        }
        "run" => {
            reject_unknown(rest, &["--workload", "--fw-dir", "--amount", "--warmup"])?;
            let id = required(rest, "--workload")?;
            let result = workloads::run(
                &id,
                &path(rest, "--fw-dir")?,
                number(rest, "--amount", workloads::amount(&id))?,
                number(rest, "--warmup", workloads::warmup(&id))?,
            )?;
            println!(
                "ICOUNT_RESULT {}",
                serde_json::json!({"id":id,"ticks":result.ticks,"firmware":result.firmware,"path":result.path})
            );
            Ok(0)
        }
        "gate" => gate_command(rest),
        _ => Err(format!("unknown command: {command}")),
    }
}
fn main() {
    match main_result() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn args() {
        assert_eq!(
            number(&["--amount".into(), "42".into()], "--amount", 1).unwrap(),
            42
        );
        assert!(reject_unknown(&["--oops".into()], &["--amount"]).is_err());
        assert!(required(&[], "--fw-dir").is_err());
    }
}
