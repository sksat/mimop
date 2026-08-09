//! Board-level end-to-end tests using XiaoRp2040System.
//!
//! These test board-specific behavior: 3-color LED observation (active-low),
//! NeoPixel power/data observation, BOOTSEL state, and GPIO layer interaction.

use essiun_xiao_rp2040::XiaoRp2040System;

// --- Helper: configure GPIO as SIO output via MMIO ---

/// Configure a GPIO pin as SIO function, enable output, and set output value.
fn setup_gpio_output(sys: &mut XiaoRp2040System, gpio: u8, high: bool) {
    // GPIOx_CTRL = 0x40014000 + gpio*8 + 4, FUNCSEL = SIO (5)
    let ctrl_addr = 0x40014000 + (gpio as u32) * 8 + 4;
    sys.soc_mut().write_io_bank0(ctrl_addr, 5);

    // SIO GPIO_OE_SET = offset 0x24
    sys.soc_mut().write_sio(0x24, 1 << gpio);

    if high {
        // SIO GPIO_OUT_SET = offset 0x14
        sys.soc_mut().write_sio(0x14, 1 << gpio);
    } else {
        // SIO GPIO_OUT_CLR = offset 0x18
        sys.soc_mut().write_sio(0x18, 1 << gpio);
    }
}

/// Configure a GPIO pin as SIO function with output enabled but OE disabled.
fn setup_gpio_no_oe(sys: &mut XiaoRp2040System, gpio: u8) {
    let ctrl_addr = 0x40014000 + (gpio as u32) * 8 + 4;
    sys.soc_mut().write_io_bank0(ctrl_addr, 5);
    // Don't set OE — leave it disabled
    // Set OUT bit (but OE=0 means it shouldn't be visible as output)
    sys.soc_mut().write_sio(0x14, 1 << gpio);
}

// --- System creation ---

#[test]
fn xiao_system_new_works() {
    let _sys = XiaoRp2040System::new();
}

// --- Red LED (GPIO17, active-low) ---

#[test]
fn xiao_led_red_off_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.led_red_on());
}

#[test]
fn xiao_led_red_on_when_gpio17_low() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 17, false); // OE=1, OUT=0 (active-low → LED on)
    sys.step_one();
    assert!(
        sys.led_red_on(),
        "Red LED should be on when GP17 is driven LOW"
    );
}

#[test]
fn xiao_led_red_off_when_gpio17_high() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 17, true); // OE=1, OUT=1 (active-low → LED off)
    sys.step_one();
    assert!(
        !sys.led_red_on(),
        "Red LED should be off when GP17 is driven HIGH"
    );
}

#[test]
fn xiao_led_red_off_when_oe_disabled() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_no_oe(&mut sys, 17); // OE=0, OUT=1
    sys.step_one();
    assert!(
        !sys.led_red_on(),
        "Red LED should be off when GP17 OE is disabled"
    );
}

// --- Green LED (GPIO16, active-low) ---

#[test]
fn xiao_led_green_off_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.led_green_on());
}

#[test]
fn xiao_led_green_on_when_gpio16_low() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 16, false);
    sys.step_one();
    assert!(
        sys.led_green_on(),
        "Green LED should be on when GP16 is driven LOW"
    );
}

#[test]
fn xiao_led_green_off_when_gpio16_high() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 16, true);
    sys.step_one();
    assert!(
        !sys.led_green_on(),
        "Green LED should be off when GP16 is driven HIGH"
    );
}

#[test]
fn xiao_led_green_off_when_oe_disabled() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_no_oe(&mut sys, 16);
    sys.step_one();
    assert!(
        !sys.led_green_on(),
        "Green LED should be off when GP16 OE is disabled"
    );
}

// --- Blue LED (GPIO25, active-low) ---

#[test]
fn xiao_led_blue_off_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.led_blue_on());
}

#[test]
fn xiao_led_blue_on_when_gpio25_low() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 25, false);
    sys.step_one();
    assert!(
        sys.led_blue_on(),
        "Blue LED should be on when GP25 is driven LOW"
    );
}

#[test]
fn xiao_led_blue_off_when_gpio25_high() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 25, true);
    sys.step_one();
    assert!(
        !sys.led_blue_on(),
        "Blue LED should be off when GP25 is driven HIGH"
    );
}

#[test]
fn xiao_led_blue_off_when_oe_disabled() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_no_oe(&mut sys, 25);
    sys.step_one();
    assert!(
        !sys.led_blue_on(),
        "Blue LED should be off when GP25 OE is disabled"
    );
}

// --- NeoPixel power (GPIO11, active-high) ---

#[test]
fn xiao_neopixel_power_off_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.neopixel_power_on());
}

#[test]
fn xiao_neopixel_power_on_when_gpio11_high() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 11, true);
    sys.step_one();
    assert!(
        sys.neopixel_power_on(),
        "NeoPixel power should be on when GP11 is driven HIGH"
    );
}

#[test]
fn xiao_neopixel_power_off_when_gpio11_low() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 11, false);
    sys.step_one();
    assert!(
        !sys.neopixel_power_on(),
        "NeoPixel power should be off when GP11 is driven LOW"
    );
}

// --- NeoPixel data (GPIO12, active-high) ---

#[test]
fn xiao_neopixel_data_low_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.neopixel_data_high());
}

#[test]
fn xiao_neopixel_data_high_when_gpio12_high() {
    let mut sys = XiaoRp2040System::new();
    setup_gpio_output(&mut sys, 12, true);
    sys.step_one();
    assert!(
        sys.neopixel_data_high(),
        "NeoPixel data should be high when GP12 is driven HIGH"
    );
}

// --- BOOTSEL ---

#[test]
fn xiao_bootsel_not_pressed_initially() {
    let sys = XiaoRp2040System::new();
    assert!(!sys.bootsel_pressed());
}

#[test]
fn xiao_bootsel_press_and_release() {
    let mut sys = XiaoRp2040System::new();
    sys.set_bootsel(true);
    assert!(sys.bootsel_pressed());
    sys.set_bootsel(false);
    assert!(!sys.bootsel_pressed());
}

// --- External GPIO input ---

#[test]
fn xiao_external_gpio_input() {
    let mut sys = XiaoRp2040System::new();
    sys.set_gpio_input(1 << 0);

    // Configure GPIO0 as SIO input
    sys.soc_mut().write_io_bank0(0x40014004, 5); // GPIO0_CTRL = SIO
    sys.step_one();

    let input = sys.soc().periph.sio.gpio.input();
    assert!(
        input & (1 << 0) != 0,
        "external GPIO bit 0 should be visible"
    );
}

// ---- UI-5: integrated debug snapshot envelope ----

#[test]
fn snapshot_all_json_reports_xiao_rp2040_board_with_default_dma_pio() {
    use essiun_core::board::BoardSystem;
    let sys = essiun_xiao_rp2040::XiaoRp2040System::new();
    let json = sys.snapshot_all_json();
    let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

    assert_eq!(v["board"].as_str(), Some("xiao-rp2040"));
    assert_eq!(v["schema_version"].as_u64(), Some(1));
    assert_eq!(v["capabilities"], serde_json::json!({}));
    assert_eq!(v["dma"], serde_json::json!({}));
    assert_eq!(v["pio"], serde_json::json!({}));
    let arch = v["cpu"]["arch_name"].as_str().unwrap();
    assert!(arch.contains("ARM"), "xiao-rp2040 arch_name = {arch:?}");
    let regs = v["cpu"]["registers"].as_array().unwrap();
    assert!(!regs.is_empty(), "cpu register list must not be empty");
}

// ---- UI-4.5 (c): unified RTT capability advertisement ----

#[test]
fn rtt_capability_advertises_rp2040_window_and_working_memory() {
    use essiun_core::board::BoardSystem;
    use essiun_core::rtt_poller::RttScanRange;

    let mut sys = XiaoRp2040System::new();
    let cap = sys
        .rtt_capability()
        .expect("XIAO RP2040 must advertise an RTT capability");

    // Same SoC geometry as the Pico — both are RP2040 boards.
    assert_eq!(cap.scan_range, RttScanRange::rp2040());

    let addr = 0x2000_1500u32;
    assert_eq!(cap.memory.write_memory(addr, b"xiao"), 4);
    let mut buf = [0u8; 4];
    assert_eq!(cap.memory.read_memory(addr, &mut buf), 4);
    assert_eq!(&buf, b"xiao");
}
