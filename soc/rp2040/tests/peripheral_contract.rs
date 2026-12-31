//! Peripheral contract tests using the testkit harness.
//!
//! These tests verify register-level contracts for Timer, UART, and NVIC
//! independently of the CPU. Trace emission is out of scope here (tested at
//! the system/e2e level).

use mimop::time::Tick;
use mimop::trace::{TraceFilter, TraceRecorder};
use mimop_testkit::peripheral::{
    PeripheralAdapter, PeripheralTestCaseBuilder, TestInput, run_peripheral_test_with_adapter,
};

// ============================================================================
// Timer contract tests
// ============================================================================

mod timer_tests {
    use super::*;
    use mimop_rp2040::timer::Timer;

    const TIMER_BASE: u32 = 0x40054000;
    const TICKS_PER_US: u64 = 125;

    // Register offsets
    const TIMEHW: u32 = TIMER_BASE;
    const TIMELW: u32 = TIMER_BASE + 0x04;
    const TIMEHR: u32 = TIMER_BASE + 0x08;
    const TIMELR: u32 = TIMER_BASE + 0x0C;
    const ALARM0: u32 = TIMER_BASE + 0x10;
    const ARMED: u32 = TIMER_BASE + 0x20;
    const TIMERAWH: u32 = TIMER_BASE + 0x24;
    const TIMERAWL: u32 = TIMER_BASE + 0x28;
    const INTR: u32 = TIMER_BASE + 0x34;
    const INTE: u32 = TIMER_BASE + 0x38;
    const INTF: u32 = TIMER_BASE + 0x3C;
    const INTS: u32 = TIMER_BASE + 0x40;

    fn us(n: u64) -> u64 {
        n * TICKS_PER_US
    }

    struct TimerAdapter {
        timer: Timer,
    }

    impl TimerAdapter {
        fn new() -> Self {
            Self {
                timer: Timer::new(),
            }
        }
    }

    impl PeripheralAdapter for TimerAdapter {
        fn bus_read(&mut self, tick: Tick, addr: u32, _width: u8) -> Option<u32> {
            Some(self.timer.read(tick, addr - TIMER_BASE))
        }

        fn bus_write(&mut self, tick: Tick, addr: u32, _width: u8, value: u32) {
            self.timer.write(tick, addr - TIMER_BASE, value);
        }

        fn tick(&mut self, tick: Tick) {
            self.timer.step(tick);
        }
    }

    fn run_timer_test(tc: &mimop_testkit::peripheral::PeripheralTestCase) {
        let mut adapter = TimerAdapter::new();
        let mut recorder = TraceRecorder::new(TraceFilter::all());

        let errors = run_peripheral_test_with_adapter(tc, &mut recorder, &mut adapter);

        assert!(
            errors.is_empty(),
            "test '{}' failed:\n{}",
            tc.name,
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn timer_initial_zero() {
        let tc = PeripheralTestCaseBuilder::new("timer_initial_zero")
            .read32(TIMELR, 0)
            .read32(TIMEHR, 0)
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_time_advances() {
        let tc = PeripheralTestCaseBuilder::new("timer_time_advances")
            .advance(us(1000))
            .read32(TIMELR, 1000)
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_latch_read() {
        // Read TIMELR first (latches high), then read TIMEHR
        let tc = PeripheralTestCaseBuilder::new("timer_latch_read")
            .advance(us(0x1_00000042))
            .read32(TIMELR, 0x00000042)
            .read32(TIMEHR, 0x00000001)
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_raw_read() {
        let tc = PeripheralTestCaseBuilder::new("timer_raw_read")
            .advance(us(1000))
            .read32(TIMERAWL, 1000)
            .read32(TIMERAWH, 0)
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_alarm_arm_disarm() {
        let tc = PeripheralTestCaseBuilder::new("timer_alarm_arm_disarm")
            .write32(ALARM0, 100)
            .read32(ARMED, 1) // alarm0 armed
            .write32(ARMED, 1) // disarm alarm0
            .read32(ARMED, 0)
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_alarm_fires() {
        let tc = PeripheralTestCaseBuilder::new("timer_alarm_fires")
            .write32(INTE, 1) // enable alarm0 interrupt
            .write32(ALARM0, 100) // arm alarm0 at 100us
            .advance(us(100)) // tick_callback calls step() → alarm fires
            .read32(ARMED, 0) // disarmed after firing
            .read32(INTS, 1) // INTS = (raw | force) & enable
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_alarm_does_not_fire_early() {
        let tc = PeripheralTestCaseBuilder::new("timer_alarm_does_not_fire_early")
            .write32(INTE, 1)
            .write32(ALARM0, 100)
            .advance(us(99))
            .read32(ARMED, 1) // still armed
            .read32(INTS, 0) // no interrupt
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_intr_w1c() {
        let tc = PeripheralTestCaseBuilder::new("timer_intr_w1c")
            .write32(INTE, 1)
            .write32(ALARM0, 100)
            .advance(us(100)) // alarm fires
            .read32(INTS, 1) // interrupt pending
            .write32(INTR, 1) // W1C clear
            .read32(INTS, 0) // cleared
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_ints_masked() {
        // Alarm fires but INTE is 0 → INTS should be 0
        let tc = PeripheralTestCaseBuilder::new("timer_ints_masked")
            .write32(ALARM0, 100)
            .advance(us(100))
            .read32(INTS, 0) // no interrupt because INTE=0
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_time_set_readback() {
        // Write TIMELW to set counter, then read back via TIMELR
        let tc = PeripheralTestCaseBuilder::new("timer_time_set_readback")
            .write32(TIMELW, 5000) // set counter low to 5000us
            .read32(TIMELR, 5000) // should read back 5000
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_time_set_high_low() {
        // Write TIMEHW then TIMELW to set full 64-bit counter
        let tc = PeripheralTestCaseBuilder::new("timer_time_set_high_low")
            .write32(TIMEHW, 0x02) // high word
            .write32(TIMELW, 1000) // low word (triggers latch)
            .read32(TIMELR, 1000) // low read (latches high)
            .read32(TIMEHR, 0x02) // high readback
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_intf_contributes_to_ints() {
        // INTF force should appear in INTS when INTE is set
        let tc = PeripheralTestCaseBuilder::new("timer_intf_contributes_to_ints")
            .write32(INTE, 1) // enable alarm0 interrupt
            .write32(INTF, 1) // force alarm0 interrupt
            .read32(INTS, 1) // INTS = (raw | force) & enable
            .build();
        run_timer_test(&tc);
    }

    #[test]
    fn timer_intf_without_inte() {
        // INTF force without INTE → INTS should be 0
        let tc = PeripheralTestCaseBuilder::new("timer_intf_without_inte")
            .write32(INTF, 1) // force alarm0 interrupt
            .read32(INTS, 0) // INTS = (raw | force) & enable = 0
            .build();
        run_timer_test(&tc);
    }
}

// ============================================================================
// UART contract tests
// ============================================================================

mod uart_tests {
    use super::*;
    use mimop_rp2040::uart::Uart;

    const UART0_BASE: u32 = 0x40034000;

    // Register offsets
    const UARTDR: u32 = UART0_BASE;
    const UARTFR: u32 = UART0_BASE + 0x018;
    const UARTIBRD: u32 = UART0_BASE + 0x024;
    const UARTFBRD: u32 = UART0_BASE + 0x028;
    const UARTLCR_H: u32 = UART0_BASE + 0x02C;
    const UARTCR: u32 = UART0_BASE + 0x030;
    const UARTIMSC: u32 = UART0_BASE + 0x038;
    const UARTRIS: u32 = UART0_BASE + 0x03C;
    const UARTMIS: u32 = UART0_BASE + 0x040;
    const UARTICR: u32 = UART0_BASE + 0x044;

    // Flag register bits
    const FR_TXFE: u32 = 1 << 7;
    const FR_RXFF: u32 = 1 << 6;
    const FR_RXFE: u32 = 1 << 4;
    const FR_BUSY: u32 = 8;

    // Interrupt bits
    const INT_TX: u32 = 1 << 5;
    const INT_RX: u32 = 1 << 4;

    struct UartAdapter {
        uart: Uart,
    }

    impl UartAdapter {
        fn new() -> Self {
            Self { uart: Uart::new() }
        }
    }

    impl PeripheralAdapter for UartAdapter {
        fn bus_read(&mut self, _tick: Tick, addr: u32, _width: u8) -> Option<u32> {
            let offset = addr - UART0_BASE;
            if offset == 0x000 {
                Some(self.uart.read_dr()) // destructive pop (matches real hardware)
            } else {
                Some(self.uart.read(offset))
            }
        }

        fn bus_write(&mut self, _tick: Tick, addr: u32, _width: u8, value: u32) {
            self.uart.write(addr - UART0_BASE, value);
        }

        fn inject(&mut self, _tick: Tick, input: &TestInput) -> bool {
            match input {
                TestInput::UartRx { uart_id: 0, byte } => {
                    self.uart.inject_rx(*byte);
                    true
                }
                _ => false,
            }
        }

        fn tick(&mut self, tick: Tick) {
            self.uart.commit_due_tx(tick.0);
        }
    }

    fn run_uart_test(tc: &mimop_testkit::peripheral::PeripheralTestCase) {
        let mut adapter = UartAdapter::new();
        let mut recorder = TraceRecorder::new(TraceFilter::all());

        let errors = run_peripheral_test_with_adapter(tc, &mut recorder, &mut adapter);

        assert!(
            errors.is_empty(),
            "test '{}' failed:\n{}",
            tc.name,
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn uart_default_flags() {
        let tc = PeripheralTestCaseBuilder::new("uart_default_flags")
            .read32(UARTFR, 1 | FR_TXFE | FR_RXFE) // TX empty, RX empty
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_enable_readback() {
        let tc = PeripheralTestCaseBuilder::new("uart_enable_readback")
            .write32(UARTCR, 0x301) // UARTEN + TXE + RXE
            .read32(UARTCR, 0x301)
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_write_dr_clears_txfe() {
        let tc = PeripheralTestCaseBuilder::new("uart_write_dr_clears_txfe")
            .write32(UARTCR, 0x301)
            .write32(UARTDR, 0x41) // write 'A'
            .read32(UARTFR, 1 | FR_RXFE | FR_BUSY) // TXFE cleared; transmitter busy
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_read_dr_pops_fifo() {
        let tc = PeripheralTestCaseBuilder::new("uart_read_dr_pops_fifo")
            .inject(TestInput::UartRx {
                uart_id: 0,
                byte: b'A',
            })
            .read32(UARTDR, b'A' as u32) // destructive read
            .read32(UARTDR, 0) // FIFO empty
            .read32(UARTFR, 1 | FR_TXFE | FR_RXFE) // both empty
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_baud_rate_readback() {
        let tc = PeripheralTestCaseBuilder::new("uart_baud_rate_readback")
            .write32(UARTIBRD, 67)
            .write32(UARTFBRD, 52)
            .read32(UARTIBRD, 67)
            .read32(UARTFBRD, 52)
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_lcr_readback() {
        let tc = PeripheralTestCaseBuilder::new("uart_lcr_readback")
            .write32(UARTLCR_H, 0x70) // 8N1 + FIFO enable
            .read32(UARTLCR_H, 0x70)
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_tx_interrupt() {
        let tc = PeripheralTestCaseBuilder::new("uart_tx_interrupt")
            .write32(UARTCR, 0x301)
            .write32(UARTIMSC, INT_TX)
            .write32(UARTIBRD, 1)
            .write32(UARTDR, 0x41)
            .read32(UARTRIS, 0) // no interrupt merely from writing
            .advance(1) // holding register empties into the shift register
            .read32(UARTRIS, INT_TX) // RIS has TX bit
            .read32(UARTMIS, INT_TX) // MIS = RIS & IMSC
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_interrupt_clear() {
        let tc = PeripheralTestCaseBuilder::new("uart_interrupt_clear")
            .write32(UARTCR, 0x301)
            .write32(UARTIMSC, INT_TX)
            .write32(UARTIBRD, 1)
            .write32(UARTDR, 0x41)
            .advance(1)
            .read32(UARTRIS, INT_TX)
            .write32(UARTICR, INT_TX) // W1C clear
            .read32(UARTRIS, 0) // cleared
            .read32(UARTMIS, 0)
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_rx_interrupt() {
        let tc = PeripheralTestCaseBuilder::new("uart_rx_interrupt")
            .inject(TestInput::UartRx {
                uart_id: 0,
                byte: b'Z',
            })
            .write32(UARTIMSC, INT_RX)
            .read32(UARTMIS, INT_RX) // MIS = RIS & IMSC
            .build();
        run_uart_test(&tc);
    }

    #[test]
    fn uart_rxfe_after_drain() {
        let tc = PeripheralTestCaseBuilder::new("uart_rxfe_after_drain")
            .inject(TestInput::UartRx {
                uart_id: 0,
                byte: b'X',
            })
            .read32(UARTFR, 1 | FR_TXFE | FR_RXFF)
            .read32(UARTDR, b'X' as u32) // pop
            .read32(UARTFR, 1 | FR_TXFE | FR_RXFE) // both empty
            .build();
        run_uart_test(&tc);
    }
}

// ============================================================================
// NVIC contract tests
// ============================================================================

mod nvic_tests {
    use super::*;
    use mimop_rp2040::nvic::Nvic;

    // NVIC registers (absolute PPB addresses)
    const ISER: u32 = 0xE000E100;
    const ICER: u32 = 0xE000E180;
    const ISPR: u32 = 0xE000E200;
    const ICPR: u32 = 0xE000E280;
    const IPR0: u32 = 0xE000E400;
    const VTOR: u32 = 0xE000ED08;
    const AIRCR: u32 = 0xE000ED0C;
    const SCR: u32 = 0xE000ED10;

    const IRQ_MASK: u32 = u32::MAX;

    struct NvicAdapter {
        nvic: Nvic,
    }

    impl NvicAdapter {
        fn new() -> Self {
            Self { nvic: Nvic::new() }
        }
    }

    impl PeripheralAdapter for NvicAdapter {
        fn bus_read(&mut self, _tick: Tick, addr: u32, _width: u8) -> Option<u32> {
            self.nvic.read_reg(addr)
        }

        fn bus_write(&mut self, _tick: Tick, addr: u32, _width: u8, value: u32) {
            self.nvic.write_reg(addr, value);
        }
    }

    fn run_nvic_test(tc: &mimop_testkit::peripheral::PeripheralTestCase) {
        let mut adapter = NvicAdapter::new();
        let mut recorder = TraceRecorder::new(TraceFilter::all());

        let errors = run_peripheral_test_with_adapter(tc, &mut recorder, &mut adapter);

        assert!(
            errors.is_empty(),
            "test '{}' failed:\n{}",
            tc.name,
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn nvic_iser_enables() {
        let tc = PeripheralTestCaseBuilder::new("nvic_iser_enables")
            .write32(ISER, 0x20) // enable IRQ5
            .read32(ISER, 0x20)
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_icer_disables() {
        let tc = PeripheralTestCaseBuilder::new("nvic_icer_disables")
            .write32(ISER, 0xFF) // enable IRQ0-7
            .write32(ICER, 0x0F) // disable IRQ0-3
            .read32(ISER, 0xF0)
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_ispr_sets_pending() {
        let tc = PeripheralTestCaseBuilder::new("nvic_ispr_sets_pending")
            .write32(ISPR, 0x04) // set IRQ2 pending
            .read32(ISPR, 0x04)
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_icpr_clears_pending() {
        let tc = PeripheralTestCaseBuilder::new("nvic_icpr_clears_pending")
            .write32(ISPR, 0x0F) // set IRQ0-3 pending
            .write32(ICPR, 0x05) // clear IRQ0 and IRQ2
            .read32(ISPR, 0x0A) // IRQ1 and IRQ3 remain
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_priority_readback() {
        let tc = PeripheralTestCaseBuilder::new("nvic_priority_readback")
            .write32(IPR0, 0xC0804000)
            .read32(IPR0, 0xC0804000)
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_vtor_alignment() {
        let tc = PeripheralTestCaseBuilder::new("nvic_vtor_alignment")
            .write32(VTOR, 0x20000142)
            .read32(VTOR, 0x20000100) // low 8 bits masked
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_all_32_lines_writable() {
        // Software IRQs 26-31 must survive ISER writes.
        let tc = PeripheralTestCaseBuilder::new("nvic_all_32_lines_writable")
            .write32(ISER, 0xFFFFFFFF)
            .read32(ISER, IRQ_MASK)
            .build();
        run_nvic_test(&tc);
    }

    #[test]
    fn nvic_stub_registers() {
        let tc = PeripheralTestCaseBuilder::new("nvic_stub_registers")
            .read32(AIRCR, 0) // stub reads 0
            .read32(SCR, 0)
            .build();
        run_nvic_test(&tc);
    }
}
