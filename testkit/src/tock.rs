//! Build pinned Tock kernels and libtock-rs examples independently.
use crate::os_layer::*;
use object::{
    LittleEndian as Le,
    elf::{FileHeader32, PT_LOAD},
    read::elf::{FileHeader, ProgramHeader},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub kernel: String,
    pub triple: String,
    pub arch: String,
    pub flash: u32,
    pub flash_length: String,
    pub ram: u32,
    pub ram_length: String,
    pub tick_hz: u64,
    pub led_name: String,
    #[serde(default)]
    pub op_limits: Vec<String>,
    #[serde(default)]
    pub patches: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub boards: BTreeMap<String, Board>,
    pub case: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub app: String,
    #[serde(default)]
    pub smoke: bool,
    #[serde(default)]
    pub check_led: bool,
    #[serde(default)]
    pub expect: Vec<String>,
    /// Replaces `expect` on boards whose core reports less, such as ARMv6-M
    /// without fault status registers.
    #[serde(default)]
    pub expect_on: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub expect_panic: bool,
    #[serde(default)]
    pub forbid: Vec<String>,
    #[serde(default)]
    pub input: Vec<Input>,
    #[serde(default)]
    pub known_failure: BTreeMap<String, KnownFailure>,
}

pub fn load_manifest(dir: &str) -> Manifest {
    let text = fs::read_to_string(Path::new(dir).join("tests/tock/cases.toml")).unwrap();
    parse_manifest(&text).unwrap()
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let m: Manifest = toml::from_str(text).map_err(|e| e.to_string())?;
    for c in &m.case {
        for id in c.known_failure.keys().chain(c.expect_on.keys()) {
            if !m.boards.contains_key(id) {
                return Err(format!("{}: unknown board {id}", c.name));
            }
        }
    }
    Ok(m)
}

/// The kernel panic banner includes its version even without a source location.
pub fn check_output(case: &Case, id: &str, run: &Run) -> Result<(), String> {
    let mut forbid = case.forbid.clone();
    if !case.expect_panic {
        forbid.push(
            r"(?i)panicked|kernel panic|panic resources are not available|^\s*Kernel version \d"
                .into(),
        );
    }
    check_console(
        &check_clean_exit(run)?,
        case.expect_on.get(id).unwrap_or(&case.expect),
        &forbid,
        &[],
    )
}

pub fn led_scenario(id: &str, board: &Board) -> String {
    let pin = &board.led_name;
    let min = (board.tick_hz * 99).div_ceil(400);
    let max = board.tick_hz * 101 / 400;
    format!(
        r#"import type {{ Scenario }} from "mimop-scenario";

export default async function (s: Scenario<"{id}">) {{
  const led = s.gpio("{pin}");
  let previous = await s.wait(led.edge(), {{ within: "2s" }});
  for (let i = 0; i < 3; i++) {{
    const next = await s.wait(led.edge(), {{ within: "2s", from: previous }});
    const ticks = next.tick - previous.tick;
    if (ticks < {min}n || ticks > {max}n) {{
      throw new Error("{pin} interval " + ticks + " ticks outside {min}..{max}");
    }}
    previous = next;
  }}
}}
"#
    )
}

// ELF32 little-endian ARM executable, no section table. All payloads are
// flash bytes, so virtual and physical addresses and both sizes coincide.
fn elf(entry: u32, segments: &[(u32, &[u8])]) -> Vec<u8> {
    let mut out = b"\x7fELF\x01\x01\x01".to_vec();
    out.resize(16, 0);
    for word in [2u16, 40] {
        out.extend(word.to_le_bytes());
    }
    for word in [1, entry, 52, 0, 0x05000000] {
        out.extend(word.to_le_bytes());
    }
    for word in [52u16, 32, segments.len().try_into().unwrap(), 0, 0, 0] {
        out.extend(word.to_le_bytes());
    }
    let mut offset = 52 + 32 * segments.len() as u32;
    for &(addr, data) in segments {
        let n = u32::try_from(data.len()).unwrap();
        for word in [PT_LOAD, offset, addr, addr, n, n, 5, 1] {
            out.extend(word.to_le_bytes());
        }
        offset += n;
    }
    for (_, data) in segments {
        out.extend_from_slice(data);
    }
    out
}

fn assemble(kernel: &[u8], flash: u32, apps: &[&[u8]]) -> Vec<u8> {
    let header = FileHeader32::<Le>::parse(kernel).unwrap();
    let mut payload = apps.concat();
    // An erased flash page after the last TBF stops Tock’s app scan.
    payload.resize(payload.len() + 4096, 255);
    let mut segments = Vec::new();
    for p in header.program_headers(Le, kernel).unwrap() {
        if p.p_type(Le) == PT_LOAD && p.p_filesz(Le) > 0 {
            // Startup copies .data from its flash load address to its RAM VMA.
            let addr = p.p_paddr(Le);
            assert!(
                addr.checked_add(p.p_filesz(Le)).unwrap() <= flash,
                "kernel overlaps apps"
            );
            segments.push((addr, p.data(Le, kernel).unwrap()));
        }
    }
    segments.push((flash, &payload));
    elf(header.e_entry(Le), &segments)
}

fn kernel_key(tree: &str, board: impl std::fmt::Debug, patches: &[Vec<u8>]) -> String {
    recipe_key(include_str!("tock.rs"), (tree, board, patches))
}

pub struct TockEnv {
    kernel: RustTree,
    lib: RustTree,
    elf2tab: PathBuf,
    version: String,
    root: PathBuf,
    fixtures: PathBuf,
}

impl TockEnv {
    pub fn detect(dir: &str) -> Result<Self, String> {
        Self::probe(dir).inspect_err(|reason| {
            if std::env::var("MIMOP_REQUIRE_TOCK").as_deref() == Ok("1") {
                panic!("MIMOP_REQUIRE_TOCK=1 but {reason}")
            }
        })
    }

    fn probe(dir: &str) -> Result<Self, String> {
        let workspace = workspace_root(dir);
        let m = load_manifest(dir);
        let targets: Vec<_> = m.boards.values().map(|b| b.triple.as_str()).collect();
        tool_output(nested("make").arg("--version")).ok_or("make not found")?;
        let kernel = RustTree::detect(&workspace, "tock", &targets)?;
        let lib = RustTree::detect(&workspace, "libtock-rs", &targets)?;
        let elf2tab =
            PathBuf::from(std::env::var_os("MIMOP_ELF2TAB").unwrap_or_else(|| "elf2tab".into()));
        let version = tool_output(Command::new(&elf2tab).arg("--version"))
            .ok_or("need elf2tab 0.13.0 on PATH or MIMOP_ELF2TAB")?;
        if version.split_whitespace().nth(1) != Some("0.13.0") {
            return Err(format!("need elf2tab 0.13.0, got {version}"));
        }
        Ok(Self {
            kernel,
            lib,
            elf2tab,
            version,
            root: os_target(&workspace, "tock"),
            fixtures: Path::new(dir).join("tests/tock"),
        })
    }

    fn kernel(&self, b: &Board) -> PathBuf {
        let patches: Vec<_> = b
            .patches
            .iter()
            .map(|p| fs::read(self.fixtures.join("patches").join(p)).unwrap())
            .collect();
        let key = kernel_key(&self.kernel.identity, b, &patches);
        BuildCache {
            root: &self.root,
            prefix: "Tock",
        }
        .get_or_build(&b.kernel, &key, &["kernel.elf"], |stage| {
            let tree = self.kernel.checkout(stage);
            for (i, data) in patches.iter().enumerate() {
                let patch = stage.join(format!("build/{i}.patch"));
                fs::write(&patch, data).unwrap();
                run_logged(
                    "git apply",
                    nested("git").current_dir(&tree).arg("apply").arg(patch),
                    &stage.join("patch.log"),
                );
            }
            let out = stage.join("build/target");
            run_logged(
                "Tock",
                nested("make")
                    .current_dir(tree)
                    .arg("-C")
                    .arg(format!("boards/{}", b.kernel))
                    // Makefile.common reads TARGET_DIRECTORY but leaves cargo on
                    // its default target dir, so both must name the same place.
                    .env("CARGO_TARGET_DIR", &out)
                    .arg(format!("TARGET_DIRECTORY={}/", out.display())),
                &stage.join("make.log"),
            );
            fs::copy(
                out.join(&b.triple).join("release").join(&b.kernel),
                stage.join("kernel.elf"),
            )
            .unwrap();
        })
        .join("kernel.elf")
    }

    fn app(&self, b: &Board, name: &str) -> PathBuf {
        let lock = fs::read(self.fixtures.join("libtock-rs.Cargo.lock")).unwrap();
        let source = self.fixtures.join("apps").join(format!("{name}.rs"));
        let app = source
            .try_exists()
            .unwrap()
            .then(|| fs::read(source).unwrap());
        let vars = [
            ("LIBTOCK_LINKER_FLASH", format!("{:#010x}", b.flash)),
            ("LIBTOCK_LINKER_FLASH_LENGTH", b.flash_length.clone()),
            ("LIBTOCK_LINKER_RAM", format!("{:#010x}", b.ram)),
            ("LIBTOCK_LINKER_RAM_LENGTH", b.ram_length.clone()),
        ];
        let key = recipe_key(
            include_str!("tock.rs"),
            (
                &self.lib.identity,
                &self.version,
                b,
                name,
                &vars,
                &lock,
                &app,
            ),
        );
        BuildCache {
            root: &self.root,
            prefix: "libtock-rs",
        }
        .get_or_build(name, &key, &["app.tbf"], |stage| {
            let tree = self.lib.checkout(stage);
            fs::write(tree.join("Cargo.lock"), lock).unwrap();
            if let Some(bytes) = app {
                let examples = tree.join("examples");
                let dest = examples.join(format!("{name}.rs"));
                assert!(
                    !dest.try_exists().unwrap() && !examples.join(name).try_exists().unwrap(),
                    "upstream example already exists: {name}"
                );
                fs::write(dest, bytes).unwrap();
            }
            let out = stage.join("build/target");
            run_logged(
                "libtock-rs",
                nested("cargo")
                    .current_dir(tree)
                    .args([
                        "build",
                        "--locked",
                        "--release",
                        "--example",
                        name,
                        "--target",
                        &b.triple,
                        "--target-dir",
                    ])
                    .arg(&out)
                    .envs(vars),
                &stage.join("cargo.log"),
            );
            let elf = out.join(&b.triple).join("release/examples").join(name);
            let mut cmd = Command::new(&self.elf2tab);
            clean_rust_env(&mut cmd);
            run_logged(
                "elf2tab",
                cmd.args([
                    "--kernel-major",
                    "2",
                    "--kernel-minor",
                    "0",
                    "-n",
                    name,
                    "-o",
                ])
                .arg(out.join("app.tab"))
                .args(["--stack", "1024"])
                .arg(format!("{},{}", elf.display(), b.arch)),
                &stage.join("elf2tab.log"),
            );
            fs::copy(elf.with_extension("tbf"), stage.join("app.tbf")).unwrap();
        })
        .join("app.tbf")
    }
    pub fn build(&self, b: &Board, name: &str, path: &Path) {
        let kernel = fs::read(self.kernel(b)).unwrap();
        let app = fs::read(self.app(b, name)).unwrap();
        fs::write(path, assemble(&kernel, b.flash, &[&app])).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cases() {
        let text = include_str!("../../mimop/tests/tock/cases.toml");
        let m = parse_manifest(text).unwrap();
        assert_eq!(m.boards.len() * m.case.len(), 12);
        assert!(parse_manifest(&text.replace("\npico = [", "\ntypo = [")).is_err());
    }

    #[test]
    fn console_and_mpu_signature() {
        let m = parse_manifest(include_str!("../../mimop/tests/tock/cases.toml")).unwrap();
        let mut run = Run {
            code: Some(0),
            stdout: "Initialization complete. Enter main loop\r\nHello world!\ntock$ ".into(),
            ..Run::default()
        };
        let console = &m.case[0];
        assert!(check_output(console, "pico", &run).is_ok());
        run.stdout.push_str("list\r\n PID ShortID Name Quanta Syscalls Restarts Grants State\r\n 0 Unique console 0 10 0 0/ 4 Terminated\r\n");
        assert!(check_output(&m.case[1], "pico", &run).is_ok());
        run.stdout.push_str("panicked at kernel.rs:1:2:");
        assert!(check_output(console, "pico", &run).is_err());
    }

    #[test]
    fn probe_requires_fault_and_forbids_continuation() {
        let m = parse_manifest(include_str!("../../mimop/tests/tock/cases.toml")).unwrap();
        let probe = m.case.iter().find(|c| c.name == "mpu_probe").unwrap();
        let mut run = Run {
            code: Some(0),
            stdout: "mpu_probe: reading kernel RAM\r\npanicked at kernel.rs:1:2:\r\nProcess mpu_probe had a fault\r\nKernel version 2.2\r\n  Data Access Violation:    true\r\n".into(),
            ..Run::default()
        };
        assert!(check_output(probe, "pico2", &run).is_err());
        run.stdout
            .push_str("  Faulting Memory Address:  0x20000000\r\n");
        check_output(probe, "pico2", &run).unwrap();
        run.stdout.push_str("mpu_probe: not isolated\r\n");
        assert!(check_output(probe, "pico2", &run).is_err());

        // ARMv6-M has no syndrome, so the faulting pointer comes from the frame.
        run.stdout = "mpu_probe: reading kernel RAM\r\npanicked at kernel.rs:1:2:\r\nProcess mpu_probe had a fault\r\nNo Cortex-M faults detected.\r\n  R0 : 0x20000004    R6 : 0x00000000\r\n".into();
        assert!(check_output(probe, "pico", &run).is_err());
        run.stdout = run.stdout.replace("0x20000004", "0x20000000");
        check_output(probe, "pico", &run).unwrap();
        assert!(check_output(probe, "pico2", &run).is_err());
        run.stdout.push_str("mpu_probe: not isolated\r\n");
        assert!(check_output(probe, "pico", &run).is_err());
    }

    #[test]
    fn led_tick_bounds() {
        let m = parse_manifest(include_str!("../../mimop/tests/tock/cases.toml")).unwrap();
        for (id, pin, bounds) in [
            (
                "nucleo-f446re",
                "PA5",
                "ticks < 3960000n || ticks > 4040000n",
            ),
            ("pico2", "GP25", "ticks < 37125000n || ticks > 37875000n"),
            ("pico", "GP25", "ticks < 30937500n || ticks > 31562500n"),
        ] {
            let ts = led_scenario(id, &m.boards[id]);
            assert!(ts.contains(bounds) && ts.contains(&format!("s.gpio(\"{pin}\")")));
        }
    }

    #[test]
    fn patch_in_key() {
        assert_ne!(
            kernel_key("tree", "board", &[b"one".to_vec()]),
            kernel_key("tree", "board", &[b"two".to_vec()])
        );
    }

    #[test]
    fn image() {
        let mut kernel = elf(0x101, &[(0x100, b"code"), (0x180, b"data"), (0x200, b"")]);
        // Different VMA for initialized data.
        kernel[92..96].copy_from_slice(&0x20000000u32.to_le_bytes());
        let bytes = assemble(&kernel, 0x400, &[b"first", b"second"]);
        let header = FileHeader32::<Le>::parse(&*bytes).unwrap();
        assert_eq!(header.e_entry(Le), 0x101);
        let ph = header.program_headers(Le, &*bytes).unwrap();
        assert_eq!(
            ph.iter().map(|p| p.p_paddr(Le)).collect::<Vec<_>>(),
            [0x100, 0x180, 0x400]
        );
        assert_eq!(ph[1].data(Le, &*bytes).unwrap(), b"data");
        let apps = ph[2].data(Le, &*bytes).unwrap();
        assert_eq!(&apps[..11], b"firstsecond");
        assert_eq!(&apps[11..], &[255; 4096]);
    }
}
