use mimop_testkit::{
    firmware::thumbv6m_rust_std_installed, scratch::ScratchDir,
    toolchain::require_toolchain_or_skip,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn run(cmd: &mut Command) -> Vec<u8> {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

pub fn firmware() -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = root.join("third_party/pico-boot");
    if !dir.join("Cargo.toml").exists()
        || !thumbv6m_rust_std_installed()
        || Command::new("arm-none-eabi-objcopy")
            .arg("--version")
            .output()
            .is_err()
    {
        require_toolchain_or_skip(
            "pico-boot needs the submodule, thumbv6m-none-eabi and ARM binutils",
        );
        return None;
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let target = std::path::absolute(target).unwrap();
    let out = target.join("thumbv6m-none-eabi/release");
    let build = |path: &Path, extra: &[&str]| {
        run(Command::new("cargo")
            .current_dir(path)
            .env("PICO_BOOT_SLOT", "b")
            .env("DEFMT_LOG", "info")
            .args([
                "build",
                "--locked",
                "--release",
                "--message-format=json-render-diagnostics",
                "--target-dir",
            ])
            .arg(&target)
            .args(extra))
    };
    build(&dir, &["--no-default-features", "-F", "usb"]);
    let artifacts = build(&dir.join("examples/heartbeat"), &[]);
    let scratch = ScratchDir::new("pico-boot");
    run(Command::new("arm-none-eabi-objcopy")
        .current_dir(&out)
        .args(["-O", "binary", "heartbeat"])
        .arg(scratch.join("heartbeat.bin")));

    // Link the tiny guest against the exact libraries Cargo built for heartbeat.
    let mut rustc = Command::new("rustc");
    rustc
        .current_dir(root.join("soc/rp2040/tests/pico_boot"))
        .args([
            "--edition=2024",
            "--target",
            "thumbv6m-none-eabi",
            "-Clto=fat",
            "-Copt-level=s",
            "-Clink-arg=-Treboot.x",
            "-Clink-arg=--oformat=binary",
            "reboot.rs",
            "-o",
        ])
        .arg(scratch.join("reboot.bin"));
    for line in artifacts.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let msg: serde_json::Value = serde_json::from_slice(line).unwrap();
        if let Some(file) = msg["filenames"][0].as_str() {
            rustc.arg("-L").arg(Path::new(file).parent().unwrap());
            if msg["target"]["name"] == "pico_boot_guest" {
                rustc.arg("--extern").arg(format!("pico_boot_guest={file}"));
            }
        }
    }
    run(&mut rustc);
    Some((
        fs::read(out.join("pico-boot")).unwrap(),
        fs::read(scratch.join("reboot.bin")).unwrap(),
        fs::read(scratch.join("heartbeat.bin")).unwrap(),
    ))
}
