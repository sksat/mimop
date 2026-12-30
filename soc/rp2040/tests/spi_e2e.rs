//! SoC-level integration tests for SPI (PL022): exercise the full CPU bus
//! decode path (SystemBus route_read32 / route_write32) for both SPI blocks,
//! including the SSPDR side-effect read and IRQ settling into the NVIC.

use mimop_rp2040::spi::{SPI0_BASE, SPI1_BASE};
use mimop_rp2040::system::Rp2040System;

/// Load Thumb halfwords into SRAM and set PC/SP.
fn load(sys: &mut Rp2040System, pc: u32, code: &[u16]) {
    for (i, &hw) in code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = pc;
    sys.core0.cpu.sp_main = 0x20042000;
}

fn step_n(sys: &mut Rp2040System, n: usize) {
    for _ in 0..n {
        sys.step_one();
    }
}

// SSPDR is at offset 0x08; SSPSR at 0x0C; SSPCR0 0x00; SSPCR1 0x04.
const DR_OFF: u32 = 0x08;

/// Configure a block for 8-bit loopback via direct register writes on the
/// CPU bus, then push a frame through SSPDR using STR/LDR instructions and
/// verify the looped-back frame is read back.
fn loopback_via_bus(base: u32) {
    let mut sys = Rp2040System::new();

    // Configure CR0 = 0x07 (8-bit), CR1 = SSE|LBM = 0x03 via the CPU bus
    // using STR instructions. Set up pointer registers directly.
    // R4 = base, then STR immediates write to CR0/CR1.
    //
    // Program:
    //   STR R0, [R4, #0x00]   ; CR0 = R0 (0x07)
    //   STR R1, [R4, #0x04]   ; CR1 = R1 (0x03)
    //   STR R2, [R4, #0x08]   ; SSPDR = R2 (frame)  -> loopback to RX
    //   LDR R3, [R4, #0x08]   ; R3 = SSPDR (popped RX)
    //   B .
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6020, // STR R0, [R4, #0]
        0x6061, // STR R1, [R4, #4]
        0x60A2, // STR R2, [R4, #8]
        0x68A3, // LDR R3, [R4, #8]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[0] = 0x07; // CR0: DSS=7 (8-bit)
    sys.core0.cpu.r[1] = 0x03; // CR1: SSE | LBM
    sys.core0.cpu.r[2] = 0xA5; // frame
    sys.core0.cpu.r[4] = base;

    sys.periph
        .clocks
        .write(0x48, 2048, mimop_rp2040::bus::WriteKind::Normal);
    sys.periph.spi0.write(16, 2);
    sys.periph.spi1.write(16, 2);
    load(&mut sys, 0x20000006, &[0xbf00; 17]);
    load(&mut sys, 0x20000028, &code[3..]);
    sys.core0.cpu.pc = 0x20000000;
    step_n(&mut sys, 21);

    assert_eq!(
        sys.core0.cpu.r[3], 0xA5,
        "loopback frame must be read back from SSPDR via the CPU bus (base {base:#X})"
    );
}

#[test]
fn spi0_loopback_via_cpu_bus() {
    loopback_via_bus(SPI0_BASE);
}

#[test]
fn spi1_loopback_via_cpu_bus() {
    loopback_via_bus(SPI1_BASE);
}

#[test]
fn spi_blocks_are_independent() {
    // A frame written to SPI0 must not appear on SPI1.
    let mut sys = Rp2040System::new();
    sys.periph.spi0.write(0x00, 0x07);
    sys.periph.spi0.write(0x04, 0x03); // SSE | LBM
    sys.periph.spi0.write(DR_OFF, 0x5A);

    sys.periph.spi0.write(16, 2);
    for t in [0, 16] {
        sys.periph.spi0.sync(t, 1, 1, |_, _| 0);
    }
    // SPI1 untouched -> RX empty.
    assert!(
        !sys.periph.spi1.rx_available(),
        "SPI1 RX must stay empty when only SPI0 is used"
    );
    assert_eq!(sys.periph.spi0.read_dr(), 0x5A);
}

#[test]
fn spi0_irq_settles_into_nvic() {
    // SPI0_IRQ = NVIC IRQ 18. Latch a receive-overrun interrupt and mask it
    // in, then step once so post-step settle propagates it to the NVIC.
    let mut sys = Rp2040System::new();
    sys.periph.spi0.write(0x00, 0x07);
    // Overrun: fill RX (8) + 1 extra.
    for _ in 0..9 {
        sys.periph.spi0.inject_rx(0x11);
    }
    // Mask in ROR (bit 0).
    sys.periph.spi0.write(0x14, 0x01);
    assert!(sys.periph.spi0.has_pending_interrupt());

    // Run a benign instruction so the post-step settle runs.
    load(&mut sys, 0x20000000, &[0xE7FE]); // B .
    sys.step_one();

    assert!(
        sys.core0.scs.nvic.pending() & (1 << 18) != 0,
        "SPI0 combined interrupt must set NVIC IRQ 18 pending"
    );
}

#[test]
fn spi1_irq_uses_irq19() {
    let mut sys = Rp2040System::new();
    sys.periph.spi1.write(0x00, 0x07);
    for _ in 0..9 {
        sys.periph.spi1.inject_rx(0x22);
    }
    sys.periph.spi1.write(0x14, 0x01);

    load(&mut sys, 0x20000000, &[0xE7FE]);
    sys.step_one();

    assert!(
        sys.core0.scs.nvic.pending() & (1 << 19) != 0,
        "SPI1 combined interrupt must set NVIC IRQ 19 pending"
    );
}

#[test]
fn routed_spi_pads_and_saved_response() {
    use mimop_core::state::SaveState;
    use mimop_rp2040::bus::WriteKind;
    let mut sys = Rp2040System::new();
    sys.periph
        .spi_bus
        .attach(
            &"spi-loopback,sck=GP18,mosi=GP19,miso=GP16,cs=GP17"
                .parse()
                .unwrap(),
        )
        .unwrap();
    sys.periph.clocks.write(0x48, 2048, WriteKind::Normal);
    for n in 16..=19 {
        sys.periph.io_bank0.write(0x40014004 + 8 * n, 1);
    }
    sys.periph.spi0.write(0, 0xc7);
    sys.periph.spi0.write(4, 2);
    sys.periph.spi0.write(16, 2);
    load(&mut sys, 0x20000000, &[0x60a2, 0xe7fe]);
    sys.core0.cpu.r[4] = SPI0_BASE;
    sys.core0.cpu.r[2] = 0xab;
    sys.step_one();
    assert_eq!(sys.resolved_gpio.out() & 0xe0000, 0x80000);
    step_n(&mut sys, 14);
    let bytes = sys.save_state().unwrap();
    sys.restore_state(&bytes).unwrap();
    step_n(&mut sys, 2);
    assert_eq!(sys.periph.spi0.read_dr(), 0xab);
    assert_eq!(sys.resolved_gpio.out() & 0xe0000, 0x60000);
}

#[test]
fn bare_rx_samples_the_pad_at_completion() {
    use mimop_rp2040::bus::WriteKind;
    let mut sys = Rp2040System::new();
    sys.periph.clocks.write(0x48, 2048, WriteKind::Normal);
    sys.periph.io_bank0.write(0x40014084, 1);
    sys.periph.spi0.write(0, 7);
    sys.periph.spi0.write(4, 2);
    sys.periph.spi0.write(16, 2);
    load(&mut sys, 0x20000000, &[0x60a2, 0xe7fe]);
    sys.core0.cpu.r[4] = SPI0_BASE;
    step_n(&mut sys, 16);
    assert!(!sys.periph.spi0.rx_available());
    sys.set_gpio_input(1 << 16);
    sys.step_one();
    assert_eq!(sys.periph.spi0.read_dr(), 0xff);
}

#[test]
fn strict_rejects_unmodelled_spi_register_and_mode() {
    for (instr, reason) in [(0x62a2, "register 0x28"), (0x60a2, "Microwire")] {
        let mut sys = Rp2040System::new();
        sys.periph.spi0.write(0, 0x27);
        sys.periph.spi0.write(4, 2);
        sys.periph.spi0.write(16, 2);
        load(&mut sys, 0x20000000, &[instr, 0xe7fe]);
        sys.core0.cpu.r[4] = SPI0_BASE;
        sys.step_one();
        assert!(sys.is_halted());
        assert!(sys.halt_reason().unwrap().contains(reason));
    }
}
