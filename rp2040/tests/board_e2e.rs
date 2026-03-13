//! Board-level end-to-end tests using PicoSystem.
//!
//! These test board-specific behavior: LED observation via GPIO25,
//! VBUS sense via GPIO24, and interaction between board and external GPIO layers.

use essiun_rp2040::board::PicoSystem;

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
    sys.soc_mut().io_bank0.write(0x400140CC, 5);

    // Enable GPIO25 output via SIO GPIO_OE_SET (0xD0000024)
    // SIO offset 0x24 = GPIO_OE_SET
    sys.soc_mut().sio.write(0x24, 1 << 25);

    // Drive GPIO25 high via SIO GPIO_OUT_SET (0xD0000014)
    // SIO offset 0x14 = GPIO_OUT_SET
    sys.soc_mut().sio.write(0x14, 1 << 25);

    // Step to trigger resolve_gpio
    sys.step_one();

    assert!(sys.led_on(), "LED should be on after blinky setup");
}

/// Blinky toggle: turn LED on, then off.
#[test]
fn blinky_led_toggle() {
    let mut sys = PicoSystem::new();

    // Setup: FUNCSEL = SIO, OE = on, OUT = high
    sys.soc_mut().io_bank0.write(0x400140CC, 5);
    sys.soc_mut().sio.write(0x24, 1 << 25); // OE set
    sys.soc_mut().sio.write(0x14, 1 << 25); // OUT set
    sys.step_one();
    assert!(sys.led_on(), "LED should be on initially");

    // Toggle off via GPIO_OUT_CLR (SIO offset 0x18)
    sys.soc_mut().sio.write(0x18, 1 << 25);
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off after toggle");

    // Toggle back on
    sys.soc_mut().sio.write(0x14, 1 << 25);
    sys.step_one();
    assert!(sys.led_on(), "LED should be on again after second toggle");
}

/// VBUS sense: firmware reads GPIO24 input to detect USB attach.
#[test]
fn vbus_sense_reflects_usb_attached() {
    let mut sys = PicoSystem::new();

    // Configure GPIO24 FUNCSEL = SIO (5) for input reading
    // GPIO24_CTRL = 0x40014000 + 24*8 + 4 = 0x400140C4
    sys.soc_mut().io_bank0.write(0x400140C4, 5);
    sys.step_one();

    // Initially USB is detached — GPIO24 input should be low
    let input_before = sys.soc().sio.gpio.input();
    assert!(
        input_before & (1 << 24) == 0,
        "GPIO24 should be low when USB detached"
    );

    // Attach USB
    sys.set_usb_attached(true);
    sys.step_one();

    // GPIO24 input should now be high
    let input_after = sys.soc().sio.gpio.input();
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
    sys.soc_mut().io_bank0.write(0x40014004, 5); // GPIO0_CTRL = SIO
    sys.soc_mut().io_bank0.write(0x400140C4, 5); // GPIO24_CTRL = SIO
    sys.step_one();

    let input = sys.soc().sio.gpio.input();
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

    let input_after = sys.soc().sio.gpio.input();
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

    let ssi_found = sys.soc().stubs.iter().any(|s| s.contains(0x18000000));
    assert!(ssi_found, "SSI stub should be in stubs list");

    let usb_dpram_found = sys.soc().stubs.iter().any(|s| s.contains(0x50100000));
    assert!(usb_dpram_found, "USB DPRAM stub should be in stubs list");

    let usb_regs_found = sys.soc().stubs.iter().any(|s| s.contains(0x50110000));
    assert!(usb_regs_found, "USBCTRL_REGS stub should be in stubs list");
}
