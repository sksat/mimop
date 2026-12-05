use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use essiun_hazard3::{DecodeCache, Hart, Hazard3Config};
use object::{Object, ObjectSegment, ObjectSymbol};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const COMMIT: &str = "fc35bc884ca3ffde47f4ee64528386530a5130a5";
const GROUPS: &[&str] = &[
    "rv32i/I",
    "rv32i/M",
    "rv32i/Zmmul",
    "rv32i/Zaamo",
    "rv32i/Zalrsc",
    "rv32i/Zca",
    "rv32i/Zcb",
    "rv32i/Zba",
    "rv32i/Zbb",
    "rv32i/Zbs",
    "rv32i/Zbkb",
    "rv32i/Zicsr",
    "rv32i/Zifencei",
    "rv32i/Zicntr",
    "rv32i/Zihintpause",
    "rv32i/Zihintntl",
    "priv/PMP",
];
const EXTENSIONS: &[&str] = &[
    "I",
    "M",
    "Zmmul",
    "A",
    "Zaamo",
    "Zalrsc",
    "C",
    "Zca",
    "Zcb",
    "Zcmp",
    "Zba",
    "Zbb",
    "Zbs",
    "Zbkb",
    "Zicsr",
    "Zifencei",
    "Zicntr",
    "Zihintpause",
    "Zihintntl",
    "U",
    "Sm",
];
const EXPECTED_FAIL: &[(&str, &str)] = &[
    (
        "rv32i/I/I-fence-00.S",
        "hazard3_decode.v:394 and rv_opcodes.vh:59 require rs1=rd=0 for FENCE; ACT exercises reserved fields",
    ),
    (
        "rv32i/Zifencei/Zifencei-fence.i-00.S",
        "hazard3_decode.v:395 and rv_opcodes.vh:60 require rs1=rd=imm=0 for FENCE.I; ACT exercises reserved fields",
    ),
    (
        "rv32i/Zalrsc/Zalrsc-sc.w-00.S",
        "Hazard3 uses an external global exclusive monitor (hazard3_core.v:1258-1260); RP2350's 16-byte reservation granule accepts SC at +8, unlike QEMU",
    ),
    (
        "priv/PMP/PMP_Sm_cfg_L_modify_napot-00.S",
        "hazard3_pmp.v:132-143 clears pmpaddr[1:0] on NAPOT readback at G=3; QEMU returns those bits set",
    ),
    (
        "priv/PMP/PMP_Sm_cfg_L_modify_off-00.S",
        "hazard3_pmp.v:132-143 clears pmpaddr[1:0] on NAPOT readback at G=3; QEMU returns those bits set",
    ),
    (
        "priv/PMP/PMP_Sm_grain-00.S",
        "hazard3_pmp.v:112-114 retains hidden low pmpaddr bits across NAPOT-to-OFF; QEMU's WARL readback differs",
    ),
    (
        "priv/PMP/PMP_Sm_grain_check-00.S",
        "hazard3_pmp.v:112-114 and 140-143 implement G=3 pmpaddr low-bit readback differently from QEMU",
    ),
];

fn base() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}
fn checkout() -> PathBuf {
    base().join("riscv-arch-test")
}
fn config_dir() -> PathBuf {
    base().join("arch-test")
}
fn clang() -> String {
    std::env::var("ESSIUN_ACT_CLANG").unwrap_or_else(|_| "clang".to_owned())
}
fn clang_major_version(output: &str) -> Option<u32> {
    output
        .lines()
        .next()?
        .split_once("clang version ")?
        .1
        .split_once('.')?
        .0
        .parse()
        .ok()
}
fn available() -> bool {
    let root = checkout();
    if !root.join("tests/env/riscv_arch_test.h").exists() {
        essiun_testkit::toolchain::require_toolchain_or_skip("riscv-arch-test submodule missing");
        return false;
    }
    if root.join(".git").exists() {
        let out = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            COMMIT,
            "ACT4 revision"
        );
    }
    let compiler = clang();
    let version = Command::new(&compiler).arg("--version").output();
    let Some(version) = version.ok().filter(|o| o.status.success()) else {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "missing ACT compiler {compiler}; set ESSIUN_ACT_CLANG to clang 20 or newer"
        ));
        return false;
    };
    let version_line = String::from_utf8_lossy(&version.stdout);
    let major = clang_major_version(&version_line);
    if major.is_none_or(|v| v < 20) {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "ACT compiler {compiler} is {} (minimum clang 20: ACT4 needs zaamo in -march and new CSR names); set ESSIUN_ACT_CLANG",
            version_line.lines().next().unwrap_or("unknown version")
        ));
        return false;
    }
    let temp = essiun_testkit::scratch::ScratchDir::new("act-toolchain");
    let source = temp.join("probe.S");
    fs::write(&source, ".globl _start\n_start: nop\n").expect("write ACT linker probe");
    let linked = Command::new(&compiler)
        .args([
            "--target=riscv32-unknown-elf",
            "-nostdlib",
            "-fuse-ld=lld",
            "-Wl,-e,_start",
        ])
        .arg(&source)
        .arg("-o")
        .arg(temp.join("probe.elf"))
        .output();
    if !linked.is_ok_and(|o| o.status.success()) {
        essiun_testkit::toolchain::require_toolchain_or_skip(&format!(
            "ACT compiler {compiler} cannot link riscv32 with -fuse-ld=lld; set ESSIUN_ACT_CLANG"
        ));
        return false;
    }
    true
}

#[derive(Clone)]
struct Case {
    relative: PathBuf,
    march: String,
    needs_signature: bool,
}

fn scalar(name: &str) -> Option<i64> {
    Some(match name {
        "MXLEN" => 32,
        "NUM_PMP_ENTRIES" | "NUM_USABLE_PMP_ENTRIES" => 8,
        "PMP_GRANULARITY" => 3,
        "PMP_NAPOT_SUPPORTED" => 1,
        "PMP_NA4_SUPPORTED" | "PMP_TOR_SUPPORTED" => 0,
        _ => return None,
    })
}
fn constraint_holds(name: &str, value: &str) -> bool {
    let Some(actual) = scalar(name) else {
        return false;
    };
    let value = value.trim().trim_matches(['\'', '"']);
    if value == "true" {
        return actual != 0;
    }
    if value == "false" {
        return actual == 0;
    }
    if let Some(rhs) = value.strip_prefix(">=") {
        return actual >= rhs.parse::<i64>().unwrap();
    }
    if let Some(rhs) = value.strip_prefix("<=") {
        return actual <= rhs.parse::<i64>().unwrap();
    }
    if let Some(rhs) = value.strip_prefix('>') {
        return actual > rhs.parse::<i64>().unwrap();
    }
    if let Some(rhs) = value.strip_prefix('<') {
        return actual < rhs.parse::<i64>().unwrap();
    }
    if value.starts_with('[') {
        return value
            .trim_matches(['[', ']'])
            .split(',')
            .any(|x| x.trim().parse::<i64>().ok() == Some(actual));
    }
    value.parse::<i64>().ok() == Some(actual)
}
fn selected() -> (Vec<Case>, usize) {
    let mut selected = Vec::new();
    let mut deselected = 0;
    let filter = std::env::var("ESSIUN_ACT_FILTER").unwrap_or_default();
    for group in GROUPS {
        let dir = checkout().join("tests").join(group);
        let mut sources: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "S"))
            .collect();
        sources.sort();
        for source in sources {
            let relative = source
                .strip_prefix(checkout().join("tests"))
                .unwrap()
                .to_path_buf();
            let content = fs::read_to_string(&source).unwrap();
            let header = content
                .split_once("START_TEST_CONFIG")
                .expect("ACT header")
                .1
                .split_once("END_TEST_CONFIG")
                .expect("ACT header end")
                .0;
            let mut required = Vec::new();
            let mut forbidden = Vec::new();
            let mut params = Vec::new();
            let mut march = None;
            let mut needs_signature = true;
            for line in header.lines() {
                let line = line.trim().trim_start_matches('#').trim();
                if let Some(list) = line.strip_prefix("REQUIRED_EXTENSIONS:") {
                    required = parse_list(list);
                } else if let Some(list) = line.strip_prefix("FORBIDDEN_EXTENSIONS:") {
                    forbidden = parse_list(list);
                } else if let Some(value) = line.strip_prefix("MARCH:") {
                    march = Some(value.trim().replace("${XLEN}", "32"));
                } else if let Some(value) = line.strip_prefix("NEEDS_SIGNATURE:") {
                    needs_signature = value.trim() != "false";
                } else if let Some((key, value)) = line.split_once(':')
                    && !matches!(key, "params" | "MIN_HARTS")
                {
                    params.push((key.to_owned(), value.to_owned()));
                }
            }
            let keep = relative.to_string_lossy().contains(&filter)
                && required.iter().all(|e| EXTENSIONS.contains(&e.as_str()))
                && forbidden.iter().all(|e| !EXTENSIONS.contains(&e.as_str()))
                && params.iter().all(|(k, v)| constraint_holds(k, v));
            if keep {
                selected.push(Case {
                    relative,
                    march: march.expect("MARCH"),
                    needs_signature,
                });
            } else {
                deselected += 1;
            }
        }
    }
    (selected, deselected)
}
fn parse_list(list: &str) -> Vec<String> {
    list.trim()
        .trim_matches(['[', ']'])
        .split(',')
        .map(|s| s.trim().trim_matches(['\'', '"']).to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}
fn results(sig: &str) -> String {
    let lines: Vec<_> = sig
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = String::new();
    let mut trap_word = None;
    for (i, line) in lines.iter().enumerate() {
        assert!(
            line.len() == 8 && line.bytes().all(|b| b.is_ascii_hexdigit()),
            "bad signature word {line}"
        );
        if i + 1 == lines.len() {
            out.push_str("sig_end_canary:\n");
        }
        let word = u32::from_str_radix(line, 16).unwrap();
        // Hazard3's mtval is read-only zero (hazard3_csr.v:684); ACT4's
        // TRAP_SIGUPD_ADDR compares it exactly despite UDB_MTVAL_WIDTH=0.
        if trap_word.is_some_and(|(offset, _)| offset == 0 && word == 0xdead_beef) {
            trap_word = None;
        }
        let value = if let Some((offset, _)) = trap_word {
            if offset == 3 { 0 } else { word }
        } else {
            word
        };
        out.push_str(&format!(".word 0x{value:08x}\n"));
        if line.contains("4b8e2d17") {
            out.push_str("final_sig_offset:\n");
        }
        if line.contains("7a110ff5") {
            out.push_str("final_trap_sig_offset:\n");
        }
        if line.contains("d3a91f6c") {
            out.push_str("trap_sigptr:\n");
            trap_word = Some((0, 4));
        } else if let Some((offset, size)) = trap_word {
            if offset + 1 == size {
                trap_word = Some((0, 4));
            } else {
                trap_word = Some((offset + 1, size));
            }
        }
    }
    out
}

#[test]
fn zero_width_mtval_uses_zero_in_trap_expectations() {
    let output = results("d3a91f6c\n03000353\n00000007\n800015a8\n80005008\n");
    assert!(output.contains(".word 0x800015a8\nsig_end_canary:\n.word 0x00000000\n"));
}

fn build(case: &Case, out: &Path, signature: bool, result: Option<&Path>) -> Result<(), String> {
    let source = checkout().join("tests").join(&case.relative);
    let name = case.relative.file_name().unwrap().to_string_lossy();
    let mut cmd = Command::new(clang());
    cmd.args([
        "--target=riscv32-unknown-elf",
        "-mabi=ilp32",
        "-mcmodel=medany",
        "-nostdlib",
        "-O0",
        "-mno-relax",
        "-fuse-ld=lld",
        "-g",
    ])
    .arg(format!("-march={}", case.march))
    .arg(format!("-I{}", config_dir().display()))
    .arg(format!("-I{}", checkout().join("tests/env").display()))
    .arg(format!("-T{}", config_dir().join("link.ld").display()))
    .arg("-DTEST_FLEN=32")
    .arg(format!("-DTEST_FILE=\"{name}\""))
    .arg("-DXLEN=32");
    if signature {
        cmd.args(["-DSIGNATURE", "-DESSIUN_ACT_QEMU"]);
    } else if let Some(result) = result {
        cmd.arg("-DRVTEST_SELFCHECK")
            .arg(format!("-DSIGNATURE_FILE=\"{}\"", result.display()));
    } else {
        cmd.arg("-DRVTEST_SELFCHECK").arg("-DRVTEST_NOSIG");
    }
    let output = cmd
        .arg(&source)
        .arg("-o")
        .arg(out)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{}: {}",
            source.display(),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

struct Bus {
    mem: HashMap<u32, u8>,
    exit: Option<u32>,
    console: String,
    mtime: u64,
    mtimecmp: u64,
    msip: bool,
}
impl Bus {
    fn load_elf(data: &[u8]) -> Result<(Self, u32), String> {
        let elf = object::File::parse(data).map_err(|e| e.to_string())?;
        if elf.architecture() != object::Architecture::Riscv32 || elf.is_64() {
            return Err("expected RV32 ELF".into());
        }
        let mut bus = Self {
            mem: HashMap::new(),
            exit: None,
            console: String::new(),
            mtime: 0,
            mtimecmp: u64::MAX,
            msip: false,
        };
        for segment in elf.segments() {
            let addr = segment.address() as u32;
            let bytes = segment.data().map_err(|e| e.to_string())?;
            if addr < 0x8000_0000
                || addr
                    .checked_add(segment.size() as u32)
                    .is_none_or(|end| end > 0x8800_0000)
            {
                return Err("ELF segment outside RAM".into());
            }
            for (i, byte) in bytes.iter().enumerate() {
                bus.mem.insert(addr + i as u32, *byte);
            }
        }
        Ok((bus, elf.entry() as u32))
    }
    fn check(a: u32, n: usize) -> Result<(), BusError> {
        if (a >= 0x8000_0000
            && a.checked_add(n as u32)
                .is_some_and(|end| end <= 0x8800_0000))
            || matches!(
                a,
                0x02000000
                    | 0x02004000
                    | 0x02004004
                    | 0x0200bff8
                    | 0x0200bffc
                    | 0x10000000
                    | 0x10010000
            )
        {
            Ok(())
        } else {
            Err(BusError::Unmapped { address: a })
        }
    }
    fn read(&self, a: u32, n: usize) -> Result<u32, BusError> {
        Self::check(a, n)?;
        let v = match a {
            0x02000000 => u32::from(self.msip),
            0x02004000 => self.mtimecmp as u32,
            0x02004004 => (self.mtimecmp >> 32) as u32,
            0x0200bff8 => self.mtime as u32,
            0x0200bffc => (self.mtime >> 32) as u32,
            _ => (0..n).fold(0, |v, i| {
                v | (u32::from(*self.mem.get(&(a + i as u32)).unwrap_or(&0)) << (8 * i))
            }),
        };
        Ok(v)
    }
    fn write(&mut self, a: u32, n: usize, v: u32) -> Result<(), BusError> {
        Self::check(a, n)?;
        match a {
            0x10010000 => self.exit = Some(v),
            0x10000000 => self.console.push((v as u8) as char),
            0x02000000 => self.msip = v & 1 != 0,
            0x02004000 => self.mtimecmp = (self.mtimecmp & !0xffff_ffff) | u64::from(v),
            0x02004004 => self.mtimecmp = (self.mtimecmp & 0xffff_ffff) | (u64::from(v) << 32),
            0x0200bff8 => self.mtime = (self.mtime & !0xffff_ffff) | u64::from(v),
            0x0200bffc => self.mtime = (self.mtime & 0xffff_ffff) | (u64::from(v) << 32),
            _ => {
                for i in 0..n {
                    self.mem.insert(a + i as u32, (v >> (8 * i)) as u8);
                }
            }
        }
        Ok(())
    }
}
impl BusAccessor<()> for Bus {
    fn probe(&self, _: &(), a: u32, w: AccessWidth, _: BusAccessKind) -> Result<(), BusError> {
        let n = match w {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        Self::check(a, n)
    }
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.read(a, 4)
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.write(a, 1, u32::from(v))
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.write(a, 2, u32::from(v))
    }
    fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
        self.write(a, 4, v)
    }
    fn read_exclusive_status(
        &mut self,
        c: &(),
        a: u32,
        w: AccessWidth,
    ) -> Result<(u32, bool), BusError> {
        Ok((self.read_exclusive(c, a, w)?, true))
    }
    fn write_exclusive(
        &mut self,
        _: &(),
        a: u32,
        _: AccessWidth,
        v: u32,
    ) -> Result<bool, BusError> {
        self.write(a, 4, v)?;
        Ok(true)
    }
}
fn run(case: &Case) -> Result<(), String> {
    let temp = essiun_testkit::scratch::ScratchDir::new("act");
    let reference = config_dir()
        .join("refs")
        .join(&case.relative)
        .with_extension("sig");
    let result = temp.join("case.results");
    if case.needs_signature {
        let sig = fs::read_to_string(&reference)
            .map_err(|_| format!("missing reference: {}", reference.display()))?;
        fs::write(&result, results(&sig)).map_err(|e| e.to_string())?;
    }
    let elf = temp.join("case.elf");
    build(
        case,
        &elf,
        false,
        case.needs_signature.then_some(result.as_path()),
    )?;
    let (mut bus, entry) = Bus::load_elf(&fs::read(&elf).map_err(|e| e.to_string())?)?;
    let mut cfg = Hazard3Config {
        reset_vector: entry,
        pmp_standard_permissions: true,
        ..Hazard3Config::default()
    };
    cfg.pmp_regions = 8;
    let mut hart = Hart::new(cfg);
    hart.set_pc(entry);
    let mut cache = DecodeCache::new();
    for _ in 0..5_000_000 {
        bus.mtime = bus.mtime.wrapping_add(1);
        hart.set_soft_irq(bus.msip);
        hart.set_timer_irq(bus.mtime >= bus.mtimecmp);
        hart.step(&mut bus, &(), &mut cache);
        if let Some(code) = bus.exit {
            return if code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "exit={code}, pc={:#x}, console={}",
                    hart.pc(),
                    bus.console
                ))
            };
        }
    }
    Err(format!(
        "timeout pc={:#x}, mcause={:?}, console={}",
        hart.pc(),
        hart.csr_read_debug(0x342),
        bus.console
    ))
}
#[test]
fn arch_test() {
    if !available() {
        return;
    }
    let (cases, deselected) = selected();
    println!(
        "arch-test: {} selected, {deselected} deselected",
        cases.len()
    );
    let count = cases.len();
    let queue = Arc::new(Mutex::new(VecDeque::from(cases)));
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(count.max(1))
        {
            let queue = Arc::clone(&queue);
            let outcomes = Arc::clone(&outcomes);
            scope.spawn(move || {
                loop {
                    let Some(case) = queue.lock().unwrap().pop_front() else {
                        break;
                    };
                    let result = run(&case);
                    outcomes.lock().unwrap().push((case.relative, result));
                }
            });
        }
    });
    let mut pass = 0;
    let mut expected_fail = 0;
    let mut failed = Vec::new();
    for (path, result) in outcomes.lock().unwrap().drain(..) {
        let name = path.to_string_lossy();
        if let Some((_, reason)) = EXPECTED_FAIL.iter().find(|(p, _)| *p == name) {
            assert!(
                result.is_err(),
                "{name}: unexpectedly passed; remove EXPECTED_FAIL ({reason})"
            );
            expected_fail += 1;
        } else if let Err(err) = result {
            failed.push(format!("{name}: {err}"));
        } else {
            pass += 1;
        }
    }
    println!("arch-test: {pass} pass, {expected_fail} expected-fail, {deselected} deselected");
    assert!(
        failed.is_empty(),
        "{} failures:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn signature_and_selfcheck_layout_match() {
    if !available() {
        return;
    }
    let (cases, _) = selected();
    let case = cases
        .iter()
        .find(|c| c.relative.to_string_lossy() == "rv32i/Zaamo/Zaamo-amoadd.w-00.S")
        .unwrap();
    let temp = essiun_testkit::scratch::ScratchDir::new("act");
    let reference = config_dir()
        .join("refs")
        .join(&case.relative)
        .with_extension("sig");
    let result = temp.join("case.results");
    fs::write(&result, results(&fs::read_to_string(reference).unwrap())).unwrap();
    let signature = temp.join("signature.elf");
    let selfcheck = temp.join("selfcheck.elf");
    build(case, &signature, true, None).unwrap();
    build(case, &selfcheck, false, Some(&result)).unwrap();
    let symbols = |path: &Path| {
        let bytes = fs::read(path).unwrap();
        let elf = object::File::parse(&*bytes).unwrap();
        [
            "begin_signature",
            "end_signature",
            "__stack_bottom",
            "__stack_top",
        ]
        .map(|name| {
            elf.symbols()
                .find(|s| s.name().ok() == Some(name))
                .unwrap()
                .address()
        })
    };
    assert_eq!(symbols(&signature), symbols(&selfcheck));
}

#[test]
#[ignore]
fn validate_arch_test_build() {
    assert!(available());
    let (cases, _) = selected();
    for case in cases {
        let temp = essiun_testkit::scratch::ScratchDir::new("act");
        let sig_elf = temp.join("case.sig.elf");
        build(&case, &sig_elf, true, None).unwrap();
        let bytes = fs::read(sig_elf).unwrap();
        let elf = object::File::parse(&*bytes).unwrap();
        let symbol = |name| {
            elf.symbols()
                .find(|s| s.name().ok() == Some(name))
                .unwrap()
                .address()
        };
        let begin = symbol("begin_signature");
        let end = symbol("end_signature");
        let segment = elf
            .segments()
            .find(|s| s.address() <= begin && s.address() + s.size() >= end)
            .unwrap();
        let data = segment.data().unwrap();
        let start = (begin - segment.address()) as usize;
        let mut sig = String::new();
        for word in data[start..start + (end - begin) as usize].chunks_exact(4) {
            sig.push_str(&format!(
                "{:08x}\n",
                u32::from_le_bytes(word.try_into().unwrap())
            ));
        }
        let result = temp.join("case.results");
        fs::write(&result, results(&sig)).unwrap();
        build(&case, &temp.join("case.elf"), false, Some(&result)).unwrap();
    }
}

#[test]
#[ignore]
fn regenerate_arch_test_references() {
    assert!(available(), "ACT toolchain required");
    let qemu =
        std::env::var("ESSIUN_ACT_QEMU").expect("ESSIUN_ACT_QEMU=<qemu-system-riscv32> required");
    let (cases, _) = selected();
    let version = Command::new(&qemu)
        .arg("--version")
        .output()
        .expect("QEMU version");
    assert!(version.status.success());
    assert!(
        String::from_utf8_lossy(&version.stdout).contains("11.1.3"),
        "ACT references require QEMU 11.1.3"
    );
    let cpu = "rv32,i=true,m=true,a=true,c=true,zba=true,zbb=true,zbs=true,zbkb=true,zcb=true,zcmp=true,zicntr=true,u=true,pmp=true,num-pmp-regions=8,pmp-granularity=32,priv_spec=v1.12.0,s=false,h=false,f=false,d=false,v=false,zfa=false,zicond=false,zbc=false,zbkc=false,zbkx=false,zawrs=false,svpbmt=false,sstc=false,sscofpmf=false,smepmp=false,pmu-mask=0";
    let mut provenance = format!(
        "submodule: {COMMIT}\nQEMU: {}\nclang: {}\n",
        String::from_utf8_lossy(&version.stdout).trim(),
        String::from_utf8_lossy(
            &Command::new(clang())
                .arg("--version")
                .output()
                .unwrap()
                .stdout
        )
        .lines()
        .next()
        .unwrap_or("")
    );
    let mut provenance_command = None;
    for case in cases {
        if !case.needs_signature {
            continue;
        }
        let temp = essiun_testkit::scratch::ScratchDir::new("act");
        let elf = temp.join("case.sig.elf");
        build(&case, &elf, true, None).unwrap();
        // QEMU sends semihosting console output to stderr when stdin is not a
        // terminal, so route it to a dedicated chardev file instead.
        let semihost = temp.join("semihost.out");
        let chardev = format!("file,id=semi,path={}", semihost.display());
        let args = [
            "-machine",
            "virt",
            "-nographic",
            "-chardev",
            &chardev,
            "-semihosting-config",
            "enable=on,target=native,chardev=semi",
            "-icount",
            "shift=1",
            "-cpu",
            cpu,
            "-bios",
            elf.to_str().unwrap(),
        ];
        if provenance_command.is_none() {
            provenance_command = Some(
                args.join(" ")
                    .replace(&chardev, "file,id=semi,path=<signature-output>")
                    .replace(elf.to_str().unwrap(), "<test>.sig.elf"),
            );
        }
        provenance.push_str(&format!("{}\n", case.relative.display()));
        let stdout = temp.join("qemu.stdout");
        let stderr = temp.join("qemu.stderr");
        let mut child = Command::new(&qemu)
            .args(args)
            .stdout(fs::File::create(&stdout).unwrap())
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .expect("run QEMU");
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                panic!("QEMU timeout: {}", case.relative.display());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let status = child.wait().unwrap();
        assert!(
            status.success(),
            "{}: {}",
            case.relative.display(),
            fs::read_to_string(&stderr).unwrap()
        );
        let sig = fs::read_to_string(&semihost).unwrap_or_default();
        assert!(
            !sig.is_empty(),
            "empty QEMU signature: {}",
            case.relative.display()
        );
        assert!(
            sig.lines()
                .all(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())),
            "bad QEMU signature: {}",
            case.relative.display()
        );
        let path = config_dir()
            .join("refs")
            .join(&case.relative)
            .with_extension("sig");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, sig).unwrap();
    }
    if let Some(command) = provenance_command {
        provenance.insert_str(0, &format!("command: {qemu} {command}\n"));
    }
    fs::create_dir_all(config_dir().join("refs")).unwrap();
    fs::write(config_dir().join("refs/provenance.txt"), provenance).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_clang_major_version() {
        assert_eq!(
            clang_major_version("Ubuntu clang version 20.1.2 (build)\n"),
            Some(20)
        );
        assert_eq!(clang_major_version("clang version 23.1.5\n"), Some(23));
        assert_eq!(clang_major_version("garbage\n"), None);
    }
    #[test]
    fn constraint_language() {
        assert!(constraint_holds("NUM_PMP_ENTRIES", "'>0'"));
        assert!(constraint_holds("PMP_GRANULARITY", "'<=12'"));
        assert!(constraint_holds("MXLEN", "[32, 64]"));
        assert!(!constraint_holds("PMP_TOR_SUPPORTED", "true"));
    }
    #[test]
    fn signature_conversion() {
        assert_eq!(
            results("d3a91f6c\n4b8e2d17\n00000001\n"),
            ".word 0xd3a91f6c\ntrap_sigptr:\n.word 0x4b8e2d17\nfinal_sig_offset:\nsig_end_canary:\n.word 0x00000001\n"
        );
    }
}
