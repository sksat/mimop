//! Board-level end-to-end tests using PicoSystem.
//!
//! These test board-specific behavior: LED observation via GPIO25,
//! VBUS sense via GPIO24, and interaction between board and external GPIO layers.

use std::sync::LazyLock;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;

static BLINK_SIMPLE_ELF: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
    essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
});

/// Blinky: configure GPIO25 as SIO output, drive high, step, check LED.
///
/// Inline assembly equivalent:
///   LDR R0, =0x40014000 + 25*8 + 4  ; GPIO25_CTRL
///   MOVS R1, #5                      ; FUNCSEL = SIO
///   STR R1, [R0]                     ; Set function select
///   LDR R0, =0xD0000024              ; SIO GPIO_OE_SET
///   LDR R1, =(1 << 25)              ; Bit 25
///   STR R1, [R0]                     ; Enable output
///   LDR R0, =0xD0000014              ; SIO GPIO_OUT_SET
///   STR R1, [R0]                     ; Drive high
///   (step and observe led_on)
#[test]
fn blinky_led_on_via_mmio() {
    let mut sys = PicoSystem::new();

    // Configure GPIO25 FUNCSEL = SIO (5) via direct register write
    // GPIO25_CTRL = 0x40014000 + 25*8 + 4 = 0x400140CC
    sys.soc_mut().write_io_bank0(0x400140CC, 5);

    // Enable GPIO25 output via SIO GPIO_OE_SET (0xD0000024)
    // SIO offset 0x24 = GPIO_OE_SET
    sys.soc_mut().write_sio(0x24, 1 << 25);

    // Drive GPIO25 high via SIO GPIO_OUT_SET (0xD0000014)
    // SIO offset 0x14 = GPIO_OUT_SET
    sys.soc_mut().write_sio(0x14, 1 << 25);

    // Step to trigger resolve_gpio
    sys.step_one();

    assert!(sys.led_on(), "LED should be on after blinky setup");
}

/// Blinky toggle: turn LED on, then off.
#[test]
fn blinky_led_toggle() {
    let mut sys = PicoSystem::new();

    // Setup: FUNCSEL = SIO, OE = on, OUT = high
    sys.soc_mut().write_io_bank0(0x400140CC, 5);
    sys.soc_mut().write_sio(0x24, 1 << 25); // OE set
    sys.soc_mut().write_sio(0x14, 1 << 25); // OUT set
    sys.step_one();
    assert!(sys.led_on(), "LED should be on initially");

    // Toggle off via GPIO_OUT_CLR (SIO offset 0x18)
    sys.soc_mut().write_sio(0x18, 1 << 25);
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off after toggle");

    // Toggle back on
    sys.soc_mut().write_sio(0x14, 1 << 25);
    sys.step_one();
    assert!(sys.led_on(), "LED should be on again after second toggle");
}

/// VBUS sense: firmware reads GPIO24 input to detect USB attach.
#[test]
fn vbus_sense_reflects_usb_attached() {
    let mut sys = PicoSystem::new();

    // Configure GPIO24 FUNCSEL = SIO (5) for input reading
    // GPIO24_CTRL = 0x40014000 + 24*8 + 4 = 0x400140C4
    sys.soc_mut().write_io_bank0(0x400140C4, 5);
    sys.step_one();

    // Initially USB is detached — GPIO24 input should be low
    let input_before = sys.soc().periph.sio.gpio.input();
    assert!(
        input_before & (1 << 24) == 0,
        "GPIO24 should be low when USB detached"
    );

    // Attach USB
    sys.set_usb_attached(true);
    sys.step_one();

    // GPIO24 input should now be high
    let input_after = sys.soc().periph.sio.gpio.input();
    assert!(
        input_after & (1 << 24) != 0,
        "GPIO24 should be high when USB attached"
    );
}

/// USB attach and external GPIO input coexist without interference.
#[test]
fn usb_attach_and_external_gpio_coexist() {
    let mut sys = PicoSystem::new();

    // Inject external GPIO input on bit 0 (simulating an external button)
    sys.set_gpio_input(1 << 0);

    // Attach USB (sets board GPIO bit 24)
    sys.set_usb_attached(true);

    // Configure both GPIO0 and GPIO24 as SIO inputs
    sys.soc_mut().write_io_bank0(0x40014004, 5); // GPIO0_CTRL = SIO
    sys.soc_mut().write_io_bank0(0x400140C4, 5); // GPIO24_CTRL = SIO
    sys.step_one();

    let input = sys.soc().periph.sio.gpio.input();
    assert!(
        input & (1 << 0) != 0,
        "external GPIO bit 0 should be visible"
    );
    assert!(
        input & (1 << 24) != 0,
        "USB attach (GPIO24) should be visible"
    );

    // Detach USB — bit 0 should survive
    sys.set_usb_attached(false);
    sys.step_one();

    let input_after = sys.soc().periph.sio.gpio.input();
    assert!(
        input_after & (1 << 0) != 0,
        "external GPIO bit 0 should survive USB detach"
    );
    assert!(
        input_after & (1 << 24) == 0,
        "GPIO24 should be low after USB detach"
    );
}

/// SSI and USB stubs are present in the system.
#[test]
fn ssi_and_usb_stubs_present() {
    let sys = PicoSystem::new();

    let ssi_found = sys
        .soc()
        .periph
        .stubs
        .iter()
        .any(|s| s.contains(0x18000000));
    assert!(ssi_found, "SSI stub should be in stubs list");

    let usb_dpram_found = sys
        .soc()
        .periph
        .stubs
        .iter()
        .any(|s| s.contains(0x50100000));
    assert!(usb_dpram_found, "USB DPRAM stub should be in stubs list");

    let usb_regs_found = sys
        .soc()
        .periph
        .stubs
        .iter()
        .any(|s| s.contains(0x50110000));
    assert!(usb_regs_found, "USBCTRL_REGS stub should be in stubs list");
}

/// run_until without a circuit must behave exactly like a manual step_one
/// loop: same final tick, halt state, and GPIO output. Guards the no-circuit
/// fast path (direct SoC run_until delegation) against semantic drift.
#[test]
fn run_until_no_circuit_matches_manual_stepping() {
    let elf_data = match BLINK_SIMPLE_ELF.as_ref() {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };
    let limit = Tick(5000);

    // Reference: manual step_one loop (always takes the per-step path)
    let mut manual = PicoSystem::new();
    manual.load_elf(elf_data).unwrap();
    while manual.soc().current_tick < limit && !manual.is_halted() {
        if manual.step_one().is_none() {
            break;
        }
    }

    // run_until (no circuit loaded — eligible for the fast path)
    let mut fast = PicoSystem::new();
    fast.load_elf(elf_data).unwrap();
    fast.run_until(limit);

    assert_eq!(
        fast.soc().current_tick,
        manual.soc().current_tick,
        "final tick must match"
    );
    assert_eq!(
        fast.is_halted(),
        manual.is_halted(),
        "halt state must match"
    );
    let (fast_gpio, manual_gpio) = (fast.gpio_output_state(), manual.gpio_output_state());
    assert_eq!(
        fast_gpio.output, manual_gpio.output,
        "GPIO output must match"
    );
    assert_eq!(
        fast_gpio.output_enable, manual_gpio.output_enable,
        "GPIO output enable must match"
    );
    assert_eq!(fast.led_on(), manual.led_on(), "LED state must match");
}

// ---- UI-5: integrated debug snapshot envelope ----

/// Pico (RP2040) uses the trait's default `snapshot_all_json`. Because
/// there's no DMA/PIO exporter on RP2040 today, both sections must stay
/// at the default `{}` while `board`/`cpu`/`profile` are populated.
#[test]
fn snapshot_all_json_reports_pico_board_with_default_dma_pio() {
    let sys = PicoSystem::new();
    let json = sys.snapshot_all_json();
    let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

    assert_eq!(v["board"].as_str(), Some("pico"));
    assert_eq!(v["schema_version"].as_u64(), Some(1));
    assert_eq!(v["tick"].as_u64(), Some(0));
    // RP2040 board profile advertises no DMA/PIO capabilities today.
    assert_eq!(v["capabilities"], serde_json::json!({}));
    assert_eq!(v["dma"], serde_json::json!({}));
    assert_eq!(v["pio"], serde_json::json!({}));
    // CPU section still fills with the SoC's ARM register schema.
    let arch = v["cpu"]["arch_name"].as_str().unwrap();
    assert!(
        arch.contains("ARM"),
        "RP2040 CPU arch_name expected to name ARM, got {arch:?}"
    );
    let regs = v["cpu"]["registers"].as_array().unwrap();
    assert!(
        !regs.is_empty(),
        "Pico CPU register schema must not be empty"
    );
    // Profile schema must include total_steps (UI-4 wiring).
    assert!(v["profile"]["total_steps"].is_number());
}

// ---- UI-4.5 (c): unified RTT capability advertisement ----

#[test]
fn rtt_capability_advertises_rp2040_window_and_working_memory() {
    use essiun_core::rtt_poller::RttScanRange;

    let mut sys = PicoSystem::new();
    let cap = sys
        .rtt_capability()
        .expect("Pico must advertise an RTT capability");

    // The window travels with the accessor: a board cannot hand out one
    // without the other (UI-4.5 (c)).
    assert_eq!(cap.scan_range, RttScanRange::rp2040());
    assert_eq!(cap.scan_range.sram_base, 0x2000_0000);
    assert_eq!(cap.scan_range.sram_size, 264 * 1024);

    // ... and the accessor really reaches SRAM.
    let addr = 0x2000_1500u32;
    assert_eq!(cap.memory.write_memory(addr, b"pico"), 4);
    let mut buf = [0u8; 4];
    assert_eq!(cap.memory.read_memory(addr, &mut buf), 4);
    assert_eq!(&buf, b"pico");
}
