use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

use essiun_testkit::firmware::{SdkElfs, build_pico_sdk_rp2350};

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

#[test]
fn rp2350_boards_report_leniencies_and_trace_pc() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let start = Instant::now();
    let path = std::env::temp_dir().join(format!(
        "essiun-sdk-cli-{}-{:?}.elf",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, &fw.hello_serial).unwrap();
    for board in ["pico2", "xiao-rp2350"] {
        let verbose = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .args([
                "run",
                path.to_str().unwrap(),
                "--board",
                board,
                "--timeout",
                "1500000",
                "--verbose",
            ])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&verbose.stderr);
        assert!(verbose.status.success(), "{board}: {stderr}");
        assert!(stderr.contains("model leniency: "), "{board}: {stderr}");
        let trace = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .args([
                "run",
                path.to_str().unwrap(),
                "--board",
                board,
                "--steps",
                "8",
                "--trace",
            ])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&trace.stderr);
        assert!(trace.status.success(), "{board}: {stderr}");
        assert!(stderr.contains("PC=0x"), "{board}: {stderr}");
    }
    std::fs::remove_file(path).unwrap();
    eprintln!("cli RP2350 flags: {:.3}s", start.elapsed().as_secs_f64());
}
