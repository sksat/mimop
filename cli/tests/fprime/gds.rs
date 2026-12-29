use super::{Arc, Artifacts, Failed, FprimeEnv, OnceLock, Path, Trial};
use mimop_testkit::scratch::ScratchDir;
use rustix::fs::{Access, access};
use std::{
    fs::{self, File},
    os::unix::process::CommandExt,
    process::{Child, Command},
    thread::sleep,
    time::{Duration, Instant},
};

#[path = "../support/signal.rs"]
mod signal;

pub fn trial(
    id: String,
    board: String,
    env: Result<Arc<FprimeEnv>, String>,
    artifacts: Arc<OnceLock<Artifacts>>,
) -> Trial {
    let available = env.as_ref().is_ok_and(|env| {
        let gds = env.python().with_file_name("fprime-gds");
        let found = gds.is_file() && access(&gds, Access::EXEC_OK).is_ok();
        assert!(
            found || std::env::var("MIMOP_REQUIRE_FPRIME").as_deref() != Ok("1"),
            "install fprime-gds from scripts/fprime-gds-requirements.txt"
        );
        found
    });
    Trial::test(format!("gds::{id}"), move || {
        let env = env?;
        let files =
            artifacts.get_or_init(|| env.build(&board, Path::new("tests/fprime/deployment")));
        let dir = ScratchDir::new("gds");
        let result = run(dir.path(), env.python(), files, &id);
        if result.is_err() {
            for name in ["pytest.log", "gds.log", "mimop.log"] {
                if let Ok(bytes) = fs::read(dir.join(name)) {
                    let tail = &bytes[bytes.len().saturating_sub(4096)..];
                    eprintln!("{name}\n{}", String::from_utf8_lossy(tail));
                }
            }
            dir.keep();
        }
        result
    })
    .with_ignored_flag(!available)
}

struct Process {
    child: Child,
    group: bool,
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.group {
            // The launcher can exit before its UART and transport children.
            let group = -i64::from(self.child.id());
            signal::send("-INT", group);
            let start = Instant::now();
            while signal::send("-0", group) {
                if start.elapsed() >= Duration::from_secs(10) {
                    signal::send("-KILL", group);
                    break;
                }
                let _ = self.child.try_wait();
                sleep(Duration::from_millis(100));
            }
        } else {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn run(dir: &Path, python: &Path, files: &Artifacts, id: &str) -> Result<(), Failed> {
    if dir.join("a").as_os_str().len() > 107 {
        return Err("set TMPDIR to a shorter path for GDS sockets".into());
    }
    let python = std::path::absolute(python)?;
    let spawn = |cmd: &mut Command, name: &str, group| -> Result<Process, Failed> {
        let log = File::create(dir.join(name))?;
        cmd.current_dir(dir).stdout(log.try_clone()?).stderr(log);
        if group {
            cmd.process_group(0);
        }
        let child = cmd.spawn()?;
        Ok(Process { child, group })
    };
    let mimop = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
        cmd.arg("run").arg(&files.elf).args(["--board", id]);
        cmd
    };
    let mut cmd = mimop();
    cmd.args(["--uart", "0=pty:uart", "--uart", "0=file:live.bin"])
        .args(["--record-input", "input.toml"]);
    let mut live = spawn(&mut cmd, "mimop.log", false)?;
    let start = Instant::now();
    while !dir.join("uart").is_symlink() {
        if let Some(status) = live.child.try_wait()? {
            return Err(format!("mimop exited before UART setup: {status}").into());
        }
        if start.elapsed() >= Duration::from_secs(30) {
            return Err("UART setup timed out".into());
        }
        sleep(Duration::from_millis(50));
    }

    let pipeline = |cmd: &mut Command, logs: &str| {
        cmd.arg("--dictionary")
            .arg(&files.dictionary)
            .arg("--zmq-transport")
            .arg(format!("ipc://{}/a", dir.display()))
            .arg(format!("ipc://{}/b", dir.display()))
            .arg("--logs")
            .arg(dir.join(logs))
            .arg("--file-storage-directory")
            .arg(dir.join("files"));
    };
    let mut gds = Command::new(python.with_file_name("fprime-gds"));
    gds.env("BROWSER", "/bin/false")
        .args(["-n", "-g", "none"])
        .args(["--communication-selection", "uart", "--uart-device"])
        .arg(dir.join("uart"))
        .args(["--uart-skip-port-check", "--framing-selection", "fprime"]);
    pipeline(&mut gds, "logs");
    let ground = spawn(&mut gds, "gds.log", true)?;

    let mut pytest = Command::new(python);
    pytest.env("PYTHONDONTWRITEBYTECODE", "1");
    pytest.args(["-m", "pytest", "-q", "-p", "no:cacheprovider"]);
    pipeline(&mut pytest, "test-logs");
    pytest.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fprime/test_gds.py"));
    let mut test = spawn(&mut pytest, "pytest.log", false)?;
    let start = Instant::now();
    while test.child.try_wait()?.is_none() {
        if start.elapsed() >= Duration::from_secs(180) {
            return Err("pytest timed out".into());
        }
        sleep(Duration::from_millis(100));
    }
    if !test.child.wait()?.success() {
        return Err("pytest failed".into());
    }
    if !signal::send("-INT", live.child.id()) || live.child.wait()?.code() != Some(130) {
        return Err("expected mimop to exit 130 on SIGINT".into());
    }
    drop(ground);
    let log = fs::read_to_string(dir.join("mimop.log"))?;
    let tick = log
        .split_once("interrupted at tick ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .ok_or("missing interrupt tick")?
        .parse::<u64>()?;
    let status = mimop()
        .current_dir(dir)
        .args([
            "--input",
            "input.toml",
            "--timeout",
            &format!("{}tick", tick),
        ])
        .args(["--uart", "0=file:replay.bin"])
        .status()?;
    let bytes = fs::read(dir.join("live.bin"))?;
    if !status.success() || bytes.is_empty() || fs::read(dir.join("replay.bin"))? != bytes {
        return Err(format!("UART replay failed at tick {tick} ({status})").into());
    }
    Ok(())
}
