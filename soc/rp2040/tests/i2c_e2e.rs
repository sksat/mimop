//! SoC-level integration tests for I2C (DW_apb_i2c): exercise the full CPU bus
//! decode path (SystemBus route_read32 / route_write32) for both I2C blocks,
//! including the IC_DATA_CMD side-effect read/write and IRQ settling into the
//! NVIC.

use essiun_rp2040::i2c::{I2C0_BASE, I2C1_BASE};
use essiun_rp2040::system::Rp2040System;

// DW_apb_i2c register offsets used by the tests.
const IC_DATA_CMD: u32 = 0x10;
const IC_INTR_MASK: u32 = 0x30;
const IC_RX_TL: u32 = 0x38;
const IC_ENABLE: u32 = 0x6c;
const IC_TXFLR: u32 = 0x74;
const IC_RXFLR: u32 = 0x78;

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

/// Enable a block and push a write command through IC_DATA_CMD via STR on the
/// CPU bus, then confirm the byte reached the TX FIFO (TXFLR == 1).
fn write_cmd_via_bus(base: u32) {
    let mut sys = Rp2040System::new();
    // Enable the block first (directly), so the bus DATA_CMD write takes effect.
    sys.periph.i2c0.write(IC_ENABLE, 1);
    sys.periph.i2c1.write(IC_ENABLE, 1);

    // Program:
    //   STR R0, [R4, #0x10]   ; IC_DATA_CMD = R0 (write command, data 0x5A)
    //   LDR R3, [R4, #0x74]   ; R3 = IC_TXFLR
    //   B .
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6120, // STR R0, [R4, #0x10]
        0x6F63, // LDR R3, [R4, #0x74]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[0] = 0x5A; // write command, data byte
    sys.core0.cpu.r[4] = base;

    step_n(&mut sys, 2);

    assert_eq!(
        sys.core0.cpu.r[3], 1,
        "IC_DATA_CMD write must enqueue one byte into TX FIFO (base {base:#X})"
    );
}

#[test]
fn i2c0_write_cmd_via_cpu_bus() {
    write_cmd_via_bus(I2C0_BASE);
}

#[test]
fn i2c1_write_cmd_via_cpu_bus() {
    write_cmd_via_bus(I2C1_BASE);
}

#[test]
fn i2c_read_command_response_via_bus() {
    // Master queues a read command via the CPU bus; a device model services it;
    // the CPU reads back the injected byte through IC_DATA_CMD.
    let mut sys = Rp2040System::new();
    sys.periph.i2c0.write(IC_ENABLE, 1);

    // Program:
    //   STR R0, [R4, #0x10]   ; IC_DATA_CMD = read command (CMD bit set)
    //   B .
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6120, // STR R0, [R4, #0x10]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[0] = 1 << 8; // CMD=read
    sys.core0.cpu.r[4] = I2C0_BASE;
    step_n(&mut sys, 1);

    assert_eq!(sys.periph.i2c0.pending_reads(), 1, "read request queued");
    // Device model responds with 0x7E.
    assert!(sys.periph.i2c0.service_read(0x7E));
    assert_eq!(sys.periph.i2c0.read(IC_RXFLR), 1);

    // CPU reads IC_DATA_CMD -> popped value via destructive bus read.
    #[rustfmt::skip]
    let code2: &[u16] = &[
        0x6923, // LDR R3, [R4, #0x10]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000100, code2);
    sys.core0.cpu.r[4] = I2C0_BASE;
    step_n(&mut sys, 1);

    assert_eq!(
        sys.core0.cpu.r[3], 0x7E,
        "CPU must read the injected response byte from IC_DATA_CMD"
    );
    assert_eq!(sys.periph.i2c0.read(IC_RXFLR), 0, "RX FIFO popped");
}

#[test]
fn i2c_blocks_are_independent() {
    let mut sys = Rp2040System::new();
    sys.periph.i2c0.write(IC_ENABLE, 1);
    sys.periph.i2c0.write(IC_DATA_CMD, 0x11);
    assert_eq!(sys.periph.i2c0.read(IC_TXFLR), 1);
    assert_eq!(
        sys.periph.i2c1.read(IC_TXFLR),
        0,
        "I2C1 TX must stay empty when only I2C0 is used"
    );
}

#[test]
fn i2c0_irq_settles_into_nvic() {
    // I2C0_IRQ = NVIC IRQ 23. Latch an RX_FULL interrupt and mask it in, then
    // step once so the post-step settle propagates it to the NVIC.
    let mut sys = Rp2040System::new();
    sys.periph.i2c0.write(IC_ENABLE, 1);
    sys.periph.i2c0.write(IC_RX_TL, 0); // RX_FULL asserts at level >= 1
    sys.periph.i2c0.write(IC_INTR_MASK, 1 << 2); // INT_RX_FULL
    sys.periph.i2c0.inject_rx(0xAB);
    assert!(sys.periph.i2c0.has_pending_interrupt());

    load(&mut sys, 0x20000000, &[0xE7FE]); // B .
    sys.step_one();

    assert!(
        sys.core0.scs.nvic.pending() & (1 << 23) != 0,
        "I2C0 combined interrupt must set NVIC IRQ 23 pending"
    );
}

#[test]
fn i2c1_irq_uses_irq24() {
    let mut sys = Rp2040System::new();
    sys.periph.i2c1.write(IC_ENABLE, 1);
    sys.periph.i2c1.write(IC_RX_TL, 0);
    sys.periph.i2c1.write(IC_INTR_MASK, 1 << 2);
    sys.periph.i2c1.inject_rx(0xCD);

    load(&mut sys, 0x20000000, &[0xE7FE]);
    sys.step_one();

    assert!(
        sys.core0.scs.nvic.pending() & (1 << 24) != 0,
        "I2C1 combined interrupt must set NVIC IRQ 24 pending"
    );
}

#[test]
fn i2c_apb_atomic_alias_write() {
    // Writing IC_TX_TL via the SET alias (+0x2000) must OR bits, exercising the
    // APB atomic-alias RMW path for I2C (non-side-effect register), driven by
    // STR instructions on the CPU bus.
    let mut sys = Rp2040System::new();
    // IC_TX_TL is at 0x3c. SET alias base is +0x2000.
    // R4 = I2C0_BASE + 0x3c (normal), R5 = I2C0_BASE + 0x2000 + 0x3c (SET).
    //   STR R0, [R4]          ; IC_TX_TL = 0x04
    //   STR R1, [R5]          ; SET alias: OR in 0x01
    //   LDR R3, [R4]          ; read back
    //   B .
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6020, // STR R0, [R4]
        0x6029, // STR R1, [R5]
        0x6823, // LDR R3, [R4]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[0] = 0x04;
    sys.core0.cpu.r[1] = 0x01;
    sys.core0.cpu.r[4] = I2C0_BASE + 0x3c;
    sys.core0.cpu.r[5] = I2C0_BASE + 0x2000 + 0x3c;
    step_n(&mut sys, 3);

    assert_eq!(
        sys.core0.cpu.r[3], 0x05,
        "SET alias must OR into IC_TX_TL via the CPU bus"
    );
}

#[test]
fn i2c_combined_reg_read_preserves_command_order_via_bus() {
    // Typical I2C register-read: the firmware writes the register address, then
    // issues a repeated-start read, then a trailing write. The single ordered
    // hardware TX FIFO must surface these to the device model in program order:
    // the address write is drained first, the read is serviced second (and
    // cannot overtake the write), and the trailing write comes last.
    const CMD_READ: u32 = 1 << 8;
    const CMD_RESTART: u32 = 1 << 10;

    let mut sys = Rp2040System::new();
    sys.periph.i2c0.write(IC_ENABLE, 1);

    // Program: three STR R0..R2 to IC_DATA_CMD, queuing addr-write, read, write.
    //   STR R0, [R4, #0x10]   ; write register address (0xA0)
    //   STR R1, [R4, #0x10]   ; repeated-start read command
    //   STR R2, [R4, #0x10]   ; trailing write (0xB7)
    //   B .
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6120, // STR R0, [R4, #0x10]
        0x6121, // STR R1, [R4, #0x10]
        0x6122, // STR R2, [R4, #0x10]
        0xE7FE, // B .
    ];
    load(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[0] = 0xA0; // write register address
    sys.core0.cpu.r[1] = CMD_READ | CMD_RESTART; // repeated-start read
    sys.core0.cpu.r[2] = 0xB7; // trailing write
    sys.core0.cpu.r[4] = I2C0_BASE;
    step_n(&mut sys, 3);

    assert_eq!(sys.periph.i2c0.read(IC_TXFLR), 3, "three queued commands");
    assert_eq!(sys.periph.i2c0.pending_reads(), 1);

    // Device model drains: only the leading address write is delivered first.
    let first = sys.periph.i2c0.drain_tx();
    assert_eq!(
        first.iter().map(|t| t.data).collect::<Vec<_>>(),
        vec![0xA0],
        "address write must be delivered before the read"
    );

    // The read is now at the head and must be serviced before the trailing
    // write becomes drainable (order preservation).
    assert!(
        sys.periph.i2c0.service_read(0x42),
        "head read serviced after the write"
    );
    assert_eq!(sys.periph.i2c0.read(IC_RXFLR), 1);

    let rest = sys.periph.i2c0.drain_tx();
    assert_eq!(
        rest.iter().map(|t| t.data).collect::<Vec<_>>(),
        vec![0xB7],
        "trailing write must be delivered last, after the read"
    );
}
