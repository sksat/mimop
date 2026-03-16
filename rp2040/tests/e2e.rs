//! End-to-end tests using Rp2040System.
//!
//! These test realistic scenarios: multi-instruction programs, peripheral interaction,
//! Timer IRQ handling, SIO HW divider, UART TX, and GPIO control.

use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;

/// Assert that the system has not halted, with debug context on failure.
fn assert_not_halted(sys: &Rp2040System, test_name: &str) {
    assert!(
        !sys.is_halted(),
        "{}: system halted unexpectedly\n  {}",
        test_name,
        sys.debug_summary()
    );
}

/// Assert that UART0 TX output matches expected bytes, with debug context.
fn assert_uart_tx(sys: &mut Rp2040System, expected: &[u8], test_name: &str) {
    let tx_data = sys.uart0.drain_tx();
    assert_eq!(
        tx_data,
        expected,
        "{}: UART0 TX mismatch\n  expected: {:?}\n  got:      {:?}\n  {}",
        test_name,
        String::from_utf8_lossy(expected),
        String::from_utf8_lossy(&tx_data),
        sys.debug_summary()
    );
}

fn load_instructions(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
    for (i, &hw) in instructions.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.cpu.pc = pc;
    sys.cpu.sp_main = 0x20042000;
}

/// Encode a BL instruction as two halfwords.
/// `from_pc` is the address of the BL instruction, `to` is the target address.
fn encode_bl(from_pc: u32, to: u32) -> (u16, u16) {
    let offset = to.wrapping_sub(from_pc + 4) as i32;
    let s = if offset < 0 { 1u32 } else { 0 };
    let uoffset = offset as u32;
    let imm10 = (uoffset >> 12) & 0x3FF;
    let imm11 = (uoffset >> 1) & 0x7FF;
    let j1 = ((uoffset >> 23) & 1) ^ s ^ 1;
    let j2 = ((uoffset >> 22) & 1) ^ s ^ 1;
    let hw1 = 0xF000 | (s << 10) | imm10;
    let hw2 = 0xD000 | (j1 << 13) | (j2 << 11) | imm11;
    (hw1 as u16, hw2 as u16)
}

fn step_n(sys: &mut Rp2040System, n: usize) {
    for i in 0..n {
        assert!(
            !sys.is_halted(),
            "system halted unexpectedly at step {}/{}",
            i,
            n
        );
        sys.step_one();
    }
}

// === Basic program execution ===

#[test]
fn fibonacci_loop() {
    // Compute fib(10) = 55
    // R0 = fib(n-2), R1 = fib(n-1), R2 = counter, R3 = temp
    let mut sys = Rp2040System::new();
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x2001, // MOVS R0, #1     ; fib(0) = 1
        0x2101, // MOVS R1, #1     ; fib(1) = 1
        0x2208, // MOVS R2, #8     ; count = 8 (compute fib(2)..fib(9), result is fib(10-1)=fib(9)..no)
                //                  ; actually we want 8 iterations: fib(2)=2..fib(9)=55? No, fib(10)=55
                //                  ; fib(0)=0, fib(1)=1, fib(2)=1... Let's use fib(1)=1,fib(2)=1 convention
                //                  ; After 8 iters: R1 = fib(10) = 55
        // loop:
        0x1843, // ADDS R3, R0, R1 ; temp = a + b
        0x4608, // MOV  R0, R1     ; a = b
        0x4619, // MOV  R1, R3     ; b = temp
        0x3A01, // SUBS R2, #1     ; count--
        0xD1FA, // BNE loop        ; if count != 0, branch back
                //                  ; BNE: cond=1, imm8=0xFA => offset = sign_extend(0xFA,8)<<1 = -6<<1 = -12
                //                  ; target = (pc+4) + (-12) = back to ADDS R3,R0,R1
        0xE7FE, // B .             ; infinite loop (halt)
    ];
    load_instructions(&mut sys, 0x20000000, code);

    // 3 setup + 8*5 loop body (4 insns + BNE) + BNE not-taken = 44 steps
    step_n(&mut sys, 44);

    // fib sequence with a=1,b=1: after 8 iters b = fib(10)=89
    // (using 1-indexed: fib(1)=1,fib(2)=1,fib(3)=2,...fib(10)=55)
    // But with a=1,b=1 and 8 iterations of (temp=a+b; a=b; b=temp):
    // iter 1: b=2, iter 2: b=3, iter 3: b=5, iter 4: b=8
    // iter 5: b=13, iter 6: b=21, iter 7: b=34, iter 8: b=55
    assert_eq!(sys.cpu.r[1], 55, "fib(10) should be 55");
}

#[test]
fn subroutine_call_and_return() {
    // Main: BL subroutine, then store R0 to memory
    // Subroutine: MOVS R0, #42; BX LR
    let mut sys = Rp2040System::new();

    let main_pc = 0x20000000u32;
    let sub_pc = 0x20000100u32;

    // Subroutine at 0x20000100: MOVS R0, #42; BX LR
    sys.bus.sram_mut().load(sub_pc, &0x202Au16.to_le_bytes()); // MOVS R0, #42
    sys.bus
        .sram_mut()
        .load(sub_pc + 2, &0x4770u16.to_le_bytes()); // BX LR

    let (bl_hw1, bl_hw2) = encode_bl(main_pc, sub_pc);

    #[rustfmt::skip]
    let main_code: &[u16] = &[
        bl_hw1,  // BL 0x20000100 (first half)
        bl_hw2,  // BL 0x20000100 (second half)
        0x6008,  // STR R0, [R1, #0]
        0xE7FE,  // B .
    ];
    load_instructions(&mut sys, main_pc, main_code);
    sys.cpu.r[1] = 0x20000200; // store target

    // Execute: BL (1 step) -> MOVS R0,#42 (1) -> BX LR (1) -> STR (1)
    step_n(&mut sys, 4);

    assert_eq!(sys.cpu.r[0], 42);
    assert_eq!(sys.bus.sram().read32(0x20000200), Some(42));
}

// === SIO HW divider via system ===

#[test]
fn hw_divider_via_cpu() {
    // Use CPU to write SIO divider registers and read result
    let mut sys = Rp2040System::new();

    // Plan: STR R0, [R2, #0]  (write dividend to 0xD0000060)
    //       STR R1, [R2, #4]  (write divisor to 0xD0000064, triggers compute)
    //       LDR R3, [R2, #16] (read quotient from 0xD0000070)
    //       LDR R4, [R2, #20] (read remainder from 0xD0000074)
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6010, // STR R0, [R2, #0]   ; dividend
        0x6051, // STR R1, [R2, #4]   ; divisor (triggers)
        0x6913, // LDR R3, [R2, #16]  ; quotient (offset 0x10 = 16)
        0x6954, // LDR R4, [R2, #20]  ; remainder (offset 0x14 = 20)
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[0] = 100; // dividend
    sys.cpu.r[1] = 7; // divisor
    sys.cpu.r[2] = 0xD0000060; // SIO DIV_UDIVIDEND

    step_n(&mut sys, 4);

    assert_eq!(sys.cpu.r[3], 14, "100/7 quotient should be 14");
    assert_eq!(sys.cpu.r[4], 2, "100/7 remainder should be 2");
}

// === GPIO set/clr via SIO ===

#[test]
fn gpio_set_via_sio() {
    let mut sys = Rp2040System::new();

    // Write to GPIO_OE (0xD0000020) to enable output
    // Write to GPIO_OUT_SET (0xD0000014) to set pin 25 (LED)
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]  ; GPIO_OE = R0
        0x6048, // STR R0, [R1, #4]  ; GPIO_OE_SET (but we use different base)
        0xE7FE,
    ];
    load_instructions(&mut sys, 0x20000000, code);

    // First: set GPIO_OE to enable pin 25
    sys.cpu.r[0] = 1 << 25;
    sys.cpu.r[1] = 0xD0000020; // GPIO_OE
    step_n(&mut sys, 1); // STR -> OE

    // Now set GPIO_OUT via SET register
    sys.cpu.r[1] = 0xD0000010; // GPIO_OUT base
    sys.cpu.pc = 0x20000000; // reuse STR R0, [R1, #0]
    step_n(&mut sys, 1);

    assert_eq!(sys.sio.gpio.oe() & (1 << 25), 1 << 25);
    assert_eq!(sys.sio.gpio.out() & (1 << 25), 1 << 25);
}

// === Timer alarm + IRQ ===

#[test]
fn timer_alarm_fires_irq() {
    let mut sys = Rp2040System::new();

    // Set up vector table in SRAM
    let vtor = 0x20010000u32;
    // IRQ0 = exception 16, vector at VTOR + 16*4 = VTOR + 0x40
    let handler_addr: u32 = 0x20020001; // Thumb bit set
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler code at 0x20020000: MOVS R5, #99; BX LR (EXC_RETURN)
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2563u16.to_le_bytes()); // MOVS R5, #99
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Main code: infinite loop
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]); // B .

    // Configure NVIC
    sys.nvic.write_reg(0xE000ED08, vtor); // VTOR
    sys.nvic.write_reg(0xE000E100, 1); // enable IRQ0

    // Configure Timer: set ALARM0 to fire very soon
    // Writing ALARM0 (offset 0x10) auto-arms it, ARMED register is at offset 0x20
    sys.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0 interrupt
    sys.timer.write(sys.current_tick, 0x10, 1); // ALARM0 target = 1us (auto-arms)

    // Run for a bunch of ticks - timer should fire and handler should execute
    sys.run_until(Tick(500));

    assert_eq!(sys.cpu.r[5], 99, "IRQ handler should have set R5=99");
}

// === PUSH/POP with LR/PC ===

#[test]
fn push_lr_pop_pc() {
    // Test PUSH {R0, LR} / POP {R0, PC} pattern
    let mut sys = Rp2040System::new();

    // Subroutine that pushes LR, does work, pops PC
    let sub_pc = 0x20000100u32;
    #[rustfmt::skip]
    let sub_code: &[u16] = &[
        0xB501, // PUSH {R0, LR}
        0x202A, // MOVS R0, #42
        0xBD01, // POP {R0, PC}    ; returns to caller, R0 restored
    ];
    for (i, &hw) in sub_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(sub_pc + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Main: set R0, call subroutine, check R0 restored
    // BL at pc=0x20000002
    let (bl_hw1, bl_hw2) = encode_bl(0x20000002, sub_pc);

    #[rustfmt::skip]
    let main_code: &[u16] = &[
        0x2005, // MOVS R0, #5     ; R0 = 5
        bl_hw1,  // BL 0x20000100
        bl_hw2,
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, main_code);

    // Execute: MOVS (1) + BL (1) + PUSH (1) + MOVS (1) + POP (1) + done
    step_n(&mut sys, 5);

    // After POP {R0, PC}: R0 should be restored to 5 (pushed value),
    // PC should be back at caller (LR was 0x20000006 | 1 = 0x20000007, PC = 0x20000006)
    assert_eq!(sys.cpu.r[0], 5, "R0 should be restored by POP");
    assert_eq!(sys.cpu.pc, 0x20000006, "PC should return after BL");
}

// === Memory copy loop ===

#[test]
fn memcpy_loop() {
    // Copy 4 words from src to dst using a loop
    let mut sys = Rp2040System::new();

    let src = 0x20001000u32;
    let dst = 0x20002000u32;

    // Set up source data
    for i in 0u32..4 {
        sys.bus
            .sram_mut()
            .load(src + i * 4, &(0xDEAD0000 + i).to_le_bytes());
    }

    // R0 = src, R1 = dst, R2 = count (4)
    #[rustfmt::skip]
    let code: &[u16] = &[
        // loop:
        0x6803, // LDR R3, [R0, #0]   ; load from src
        0x600B, // STR R3, [R1, #0]   ; store to dst
        0x3004, // ADDS R0, #4        ; src += 4
        0x3104, // ADDS R1, #4        ; dst += 4
        0x3A01, // SUBS R2, #1        ; count--
        0xD1F9, // BNE loop           ; branch back if not zero
                //                     ; offset = sign_extend(0xF9, 8) << 1 = -7*2 = -14
                //                     ; target = (pc+4) + (-14) = pc - 10 (back to LDR)
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[0] = src;
    sys.cpu.r[1] = dst;
    sys.cpu.r[2] = 4;

    // 4 iterations * 5 instructions + final BNE not taken = ~25 steps
    step_n(&mut sys, 30);

    for i in 0u32..4 {
        assert_eq!(
            sys.bus.sram().read32(dst + i * 4),
            Some(0xDEAD0000 + i),
            "word {} not copied correctly",
            i
        );
    }
}

// === Conditional execution ===

#[test]
fn if_else_pattern() {
    // if (R0 == 0) { R1 = 1 } else { R1 = 2 }
    let mut sys = Rp2040System::new();

    #[rustfmt::skip]
    let code: &[u16] = &[
        0x2800, // CMP R0, #0
        0xD101, // BNE else         ; skip if not zero (offset = 1*2 = +2 from pc+4)
        0x2101, // MOVS R1, #1      ; then
        0xE000, // B end            ; skip else
        0x2102, // MOVS R1, #2      ; else
        0xE7FE, // B .              ; end
    ];

    // Test case 1: R0 == 0 -> R1 = 1
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[0] = 0;
    step_n(&mut sys, 4);
    assert_eq!(sys.cpu.r[1], 1, "R0==0 should take then-branch");

    // Test case 2: R0 != 0 -> R1 = 2
    let mut sys2 = Rp2040System::new();
    load_instructions(&mut sys2, 0x20000000, code);
    sys2.cpu.r[0] = 5;
    step_n(&mut sys2, 3); // CMP + BNE(taken) + MOVS
    assert_eq!(sys2.cpu.r[1], 2, "R0!=0 should take else-branch");
}

// === RESETS / clock stubs don't hang ===

#[test]
fn poll_resets_done_loop() {
    // Simulate SDK pattern: poll RESET_DONE until all bits set
    // LDR R0, [R1, #0]     ; read RESET_DONE
    // MVNS R0, R0           ; invert (if all-ones, becomes 0)
    // BNE loop              ; loop if not zero
    let mut sys = Rp2040System::new();

    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6808, // LDR R0, [R1, #0]
        0x43C0, // MVNS R0, R0
        0xD1FC, // BNE -4 (back to LDR)
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[1] = 0x4000C008; // RESET_DONE

    // Should exit loop immediately (RESET_DONE = 0xFFFFFFFF)
    step_n(&mut sys, 4);

    // If we got past the loop, PC should be at B . (0x20000006)
    assert_eq!(sys.cpu.pc, 0x20000006, "should exit poll loop immediately");
}

// === Timer MMIO via CPU instructions ===

#[test]
fn timer_mmio_via_cpu() {
    // CPU writes to Timer INTE and ALARM0 via MMIO, then spins.
    // Timer fires alarm -> IRQ handler sets R5 = 77.
    let mut sys = Rp2040System::new();

    // Set up vector table and handler
    let vtor = 0x20010000u32;
    let handler_addr: u32 = 0x20020001; // Thumb bit set
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler: MOVS R5, #77; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x254Du16.to_le_bytes()); // MOVS R5, #77
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Configure NVIC (directly, not via CPU — only Timer config is via CPU)
    sys.nvic.write_reg(0xE000ED08, vtor);
    sys.nvic.write_reg(0xE000E100, 1); // enable IRQ0

    // Main code: write Timer registers via CPU, then spin
    // R0 = value to write, R1 = Timer base (0x40054000)
    // STR R0, [R1, #offset] for INTE (0x38) and ALARM0 (0x10)
    //
    // Timer INTE is at base+0x38 = 14*4, but LDR/STR imm5 max offset = 31*4 = 124
    // 0x38 = 56 = 14*4 -> imm5 = 14 -> STR R0, [R1, #56] = 0x6388 (but we need to check encoding)
    // Actually: STR Rt, [Rn, #imm5*4] => encoding: 0110_0 imm5 Rn Rt
    // STR R0, [R1, #56]: imm5=14=0b01110, Rn=R1=001, Rt=R0=000 -> 0110_0 01110 001 000 = 0x6388
    // STR R2, [R1, #16]: imm5=4=0b00100, Rn=R1=001, Rt=R2=010 -> 0110_0 00100 001 010 = 0x610A
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6388, // STR R0, [R1, #0x38]  ; INTE = 1 (enable alarm0 interrupt)
        0x610A, // STR R2, [R1, #0x10]  ; ALARM0 = target_us (auto-arms)
        0xE7FE, // B .                  ; spin
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[0] = 1; // INTE value
    sys.cpu.r[1] = 0x40054000; // Timer base
    sys.cpu.r[2] = 1; // ALARM0 target = 1us

    // Run enough ticks for CPU to write registers and timer to fire
    sys.run_until(Tick(500));

    assert_eq!(
        sys.cpu.r[5], 77,
        "IRQ handler should have set R5=77 after Timer MMIO write"
    );
}

#[test]
fn timer_same_tick_alarm() {
    // Test that an alarm set to the current TIMERAWL fires on the same step.
    // Pre-configure INTE and advance time so TIMERAWL = target, then CPU
    // writes ALARM0 = current TIMERAWL. The alarm should fire immediately
    // via step_timer() + check_pending_irqs() in the same step_one().
    let mut sys = Rp2040System::new();

    // Set up vector table and handler
    let vtor = 0x20010000u32;
    let handler_addr: u32 = 0x20020001;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler: MOVS R6, #88; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2658u16.to_le_bytes()); // MOVS R6, #88
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    sys.nvic.write_reg(0xE000ED08, vtor);
    sys.nvic.write_reg(0xE000E100, 1);

    // Pre-configure INTE via direct write (not CPU)
    sys.timer.write(sys.current_tick, 0x38, 0x01);

    // Advance time to 10us so TIMERAWL = 10
    let target_us = 10u32;
    sys.current_tick = Tick(target_us as u64 * 125);

    // CPU writes ALARM0 = 10 (same as current TIMERAWL)
    // STR R0, [R1, #16] = 0x610A... but we need offset 0x10 from Timer base
    // Actually let's use the same encoding: STR R2, [R1, #0x10]
    #[rustfmt::skip]
    let code: &[u16] = &[
        0x610A, // STR R2, [R1, #0x10]  ; ALARM0 = target_us (same as TIMERAWL)
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.cpu.r[1] = 0x40054000;
    sys.cpu.r[2] = target_us;

    // After 1 step: CPU writes ALARM0, step_timer fires it,
    // check_pending_irqs enters handler.
    // After a few more steps the handler runs and returns.
    step_n(&mut sys, 4); // STR + handler(MOVS + BX LR) + return to B.

    assert_eq!(sys.cpu.r[6], 88, "same-tick alarm should fire immediately");
}

#[test]
fn timer_irq_repends_without_intr_clear() {
    // Handler does NOT clear INTR, so raw_ints stays set.
    // After exception return, INTS is still asserted and step_timer()
    // should re-pend the IRQ to NVIC, causing the handler to fire again.
    let mut sys = Rp2040System::new();

    let vtor = 0x20010000u32;
    let handler_addr: u32 = 0x20020001; // Thumb bit set
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler: ADDS R7, R7, #1; BX LR
    // Does NOT clear INTR — raw_ints stays set, INTS remains asserted.
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x3701u16.to_le_bytes()); // ADDS R7, #1
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Main: infinite loop
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]); // B .

    sys.nvic.write_reg(0xE000ED08, vtor);
    sys.nvic.write_reg(0xE000E100, 1); // enable IRQ0

    // Set up timer alarm to fire at 1us
    sys.timer.write(sys.current_tick, 0x38, 0x01); // INTE
    sys.timer.write(sys.current_tick, 0x10, 1); // ALARM0 = 1us

    sys.cpu.r[7] = 0;

    // Run long enough for alarm to fire and handler to be called multiple times
    // (each time handler returns without clearing INTR, IRQ should re-pend)
    sys.run_until(Tick(1000));

    assert!(
        sys.cpu.r[7] > 1,
        "handler should fire more than once due to re-pending (got {})",
        sys.cpu.r[7]
    );
}

#[test]
fn timer_irq_no_spurious_reentry_after_intr_clear() {
    // Handler clears INTR (with a NOP before the clear to exercise the
    // "active IRQ should not latch pending" path), then returns.
    // The handler should fire exactly once — no spurious re-entry.
    let mut sys = Rp2040System::new();

    let vtor = 0x20010000u32;
    let handler_addr: u32 = 0x20020001;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler code at 0x20020000:
    //   ADDS R7, R7, #1     ; count handler invocations
    //   NOP                  ; delay before clearing (exercises the bug path)
    //   LDR R4, [R3, #0]    ; R3 = &INTR_CLEAR_VALUE (set below via literal pool)
    //   STR R4, [R5, #0]    ; R5 = TIMER_BASE + 0x34 (INTR), write 1 to clear alarm0
    //   BX LR
    //
    // We pre-load R3 -> pointer to a word containing 0x01
    // We pre-load R5 -> 0x40054034 (TIMER INTR register)
    let handler_pc = 0x20020000u32;
    let literal_addr = 0x20020100u32;
    sys.bus.sram_mut().load(literal_addr, &1u32.to_le_bytes()); // value to write to INTR

    #[rustfmt::skip]
    let handler_code: &[u16] = &[
        0x3701, // ADDS R7, #1
        0xBF00, // NOP
        0x681C, // LDR R4, [R3, #0]
        0x602C, // STR R4, [R5, #0]
        0x4770, // BX LR
    ];
    for (i, &hw) in handler_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler_pc + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Main: infinite loop
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]); // B .

    sys.nvic.write_reg(0xE000ED08, vtor);
    sys.nvic.write_reg(0xE000E100, 1);

    sys.timer.write(sys.current_tick, 0x38, 0x01);
    sys.timer.write(sys.current_tick, 0x10, 1); // ALARM0 = 1us

    sys.cpu.r[3] = literal_addr;
    sys.cpu.r[5] = 0x40054034; // TIMER INTR
    sys.cpu.r[7] = 0;

    sys.run_until(Tick(2000));

    assert_eq!(
        sys.cpu.r[7], 1,
        "handler should fire exactly once when INTR is cleared (got {})",
        sys.cpu.r[7]
    );
}

// === ELF loading ===

/// Create a minimal ELF32 with a vector table and code in SRAM.
fn make_test_elf(code: &[u8]) -> Vec<u8> {
    let base = 0x20000000u32;
    let sp = 0x20042000u32;
    let reset_vector = base + 8; // code starts right after 2-word vector table

    // Build segment data: vector table + code
    let mut segment = Vec::new();
    segment.extend_from_slice(&sp.to_le_bytes()); // word 0: initial SP
    segment.extend_from_slice(&(reset_vector | 1).to_le_bytes()); // word 1: reset vector (Thumb)
    segment.extend_from_slice(code);

    // Build ELF
    let mut elf = Vec::new();

    // ELF header (52 bytes)
    elf.extend_from_slice(&[0x7F, b'E', b'L', b'F']); // magic
    elf.push(1); // ELFCLASS32
    elf.push(1); // ELFDATA2LSB
    elf.push(1); // EV_CURRENT
    elf.push(0); // OSABI
    elf.extend_from_slice(&[0; 8]); // padding

    elf.extend_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    elf.extend_from_slice(&40u16.to_le_bytes()); // EM_ARM
    elf.extend_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
    elf.extend_from_slice(&base.to_le_bytes()); // e_entry (vector table base)
    elf.extend_from_slice(&52u32.to_le_bytes()); // e_phoff
    elf.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
    elf.extend_from_slice(&0u32.to_le_bytes()); // e_flags
    elf.extend_from_slice(&52u16.to_le_bytes()); // e_ehsize
    elf.extend_from_slice(&32u16.to_le_bytes()); // e_phentsize
    elf.extend_from_slice(&1u16.to_le_bytes()); // e_phnum
    elf.extend_from_slice(&40u16.to_le_bytes()); // e_shentsize
    elf.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
    elf.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx

    // Program header (32 bytes)
    let data_offset = 52 + 32;
    elf.extend_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    elf.extend_from_slice(&(data_offset as u32).to_le_bytes()); // p_offset
    elf.extend_from_slice(&base.to_le_bytes()); // p_vaddr
    elf.extend_from_slice(&base.to_le_bytes()); // p_paddr
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes()); // p_filesz
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes()); // p_memsz
    elf.extend_from_slice(&5u32.to_le_bytes()); // PF_R|PF_X
    elf.extend_from_slice(&4u32.to_le_bytes()); // p_align

    elf.extend_from_slice(&segment);
    elf
}

#[test]
fn elf_load_and_execute() {
    // Minimal ELF: MOVS R0, #42; STR R0, [R1, #0]; B .
    // R1 is pre-set to a SRAM address (we cheat by setting it after load)
    let code: &[u8] = &[
        0x2A, 0x20, // MOVS R0, #42
        0x08, 0x60, // STR R0, [R1, #0]
        0xFE, 0xE7, // B .
    ];
    let elf_data = make_test_elf(code);

    let mut sys = Rp2040System::new();
    let result = sys.load_elf(&elf_data).unwrap();

    assert_eq!(result.entry_point, 0x20000008, "reset vector");
    assert_eq!(result.initial_sp, 0x20042000, "initial SP");
    assert_eq!(sys.cpu.pc, 0x20000008);
    assert_eq!(sys.cpu.sp_main, 0x20042000);

    // Set R1 to target address (in real firmware this would be via LDR literal)
    sys.cpu.r[1] = 0x20001000;

    step_n(&mut sys, 2); // MOVS + STR
    assert_eq!(sys.cpu.r[0], 42);
    assert_eq!(sys.bus.sram().read32(0x20001000), Some(42));
}

/// Build a firmware ELF from assembly source using arm-none-eabi toolchain.
/// Returns the ELF bytes, or None if the toolchain is not available.
fn build_firmware(name: &str) -> Option<Vec<u8>> {
    use std::process::Command;

    let firmware_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/firmware");
    let src = firmware_dir.join(format!("{}.s", name));
    let obj = firmware_dir.join(format!("{}.o", name));
    let elf = firmware_dir.join(format!("{}.elf", name));
    let ld_script = firmware_dir.join("minimal.ld");

    // Check toolchain availability
    if Command::new("arm-none-eabi-as")
        .arg("--version")
        .output()
        .is_err()
    {
        return None;
    }

    let as_status = Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .ok()?;
    if !as_status.success() {
        return None;
    }

    let ld_status = Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(&ld_script)
        .arg(&obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?;
    if !ld_status.success() {
        return None;
    }

    std::fs::read(&elf).ok()
}

/// Build a C firmware ELF with a separate startup assembly file.
/// Expects `{name}_startup.s` and `{name}.c` in the firmware directory.
fn build_firmware_c(name: &str) -> Option<Vec<u8>> {
    use std::process::Command;

    let firmware_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/firmware");
    let c_src = firmware_dir.join(format!("{}.c", name));
    let s_src = firmware_dir.join(format!("{}_startup.s", name));
    let c_obj = firmware_dir.join(format!("{}.o", name));
    let s_obj = firmware_dir.join(format!("{}_startup.o", name));
    let elf = firmware_dir.join(format!("{}.elf", name));
    let ld_script = firmware_dir.join("minimal.ld");

    if Command::new("arm-none-eabi-gcc")
        .arg("--version")
        .output()
        .is_err()
    {
        return None;
    }

    let gcc = Command::new("arm-none-eabi-gcc")
        .args([
            "-mcpu=cortex-m0plus",
            "-mthumb",
            "-nostdlib",
            "-ffreestanding",
            "-Os",
            "-c",
        ])
        .arg(&c_src)
        .arg("-o")
        .arg(&c_obj)
        .status()
        .ok()?;
    if !gcc.success() {
        return None;
    }

    let asm = Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(&s_src)
        .arg("-o")
        .arg(&s_obj)
        .status()
        .ok()?;
    if !asm.success() {
        return None;
    }

    let ld = Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(&ld_script)
        .arg(&s_obj)
        .arg(&c_obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?;
    if !ld.success() {
        return None;
    }

    std::fs::read(&elf).ok()
}

#[test]
fn elf_toolchain_firmware() {
    let elf_data = match build_firmware("store42") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    let result = sys.load_elf(&elf_data).unwrap();

    assert_eq!(result.initial_sp, 0x20042000);
    assert_eq!(result.entry_point, 0x20000008);
    assert_eq!(sys.cpu.pc, 0x20000008);
    assert_eq!(sys.cpu.sp_main, 0x20042000);

    step_n(&mut sys, 3);

    assert_eq!(sys.cpu.r[0], 42);
    assert_eq!(
        sys.bus.sram().read32(0x20010000),
        Some(42),
        "firmware should store 42 to 0x20010000"
    );
}

#[test]
fn elf_blink_simple() {
    let elf_data = match build_firmware("blink_simple") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(500));

    assert!(!sys.is_halted(), "firmware should not halt");
    assert_eq!(
        sys.bus.sram().read32(0x20010000),
        Some(0xAA),
        "firmware should complete and store marker 0xAA"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 (LED) should be set high"
    );
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_timer_irq() {
    let elf_data = match build_firmware("timer_irq") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "firmware should not halt");
    assert_eq!(
        sys.bus.sram().read32(0x20010004),
        Some(0xBB),
        "main loop should have written marker 0xBB"
    );
    let counter = sys.bus.sram().read32(0x20010000).unwrap_or(0);
    assert_eq!(
        counter, 1,
        "timer IRQ handler should fire exactly once (got {})",
        counter
    );
}

#[test]
fn elf_bare_blink_c() {
    // Bare-metal C firmware compiled with arm-none-eabi-gcc:
    // Poll RESET_DONE, set GPIO25 function/OE/OUT, store marker 0xCAFE.
    let elf_data = match build_firmware_c("bare_blink") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(500));

    assert!(!sys.is_halted(), "C firmware should not halt");
    assert_eq!(
        sys.bus.sram().read32(0x20010000),
        Some(0xCAFE),
        "C firmware should store marker 0xCAFE"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high"
    );
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be output"
    );
}

/// Build an embedded Rust firmware ELF from the firmware-rs project.
/// Returns the ELF bytes, or None if build fails.
fn build_firmware_rs(bin_name: &str) -> Option<Vec<u8>> {
    use std::process::Command;

    let firmware_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/firmware-rs");
    let output = Command::new("cargo")
        .args(["build", "--release", "--bin", bin_name])
        .current_dir(&firmware_dir)
        .output()
        .ok()?;
    if !output.status.success() {
        eprintln!(
            "firmware-rs build failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return None;
    }

    let elf_path = firmware_dir.join(format!("target/thumbv6m-none-eabi/release/{}", bin_name));
    std::fs::read(&elf_path).ok()
}

#[test]
fn elf_rust_blink() {
    // Embedded Rust firmware using cortex-m-rt + rp2040-pac:
    // Standard GPIO25 init and LED on, no emulator-specific markers.
    let elf_data = match build_firmware_rs("blink") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1000));

    assert!(!sys.is_halted(), "Rust firmware should not halt");
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high (LED on)"
    );
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_rust_timer_irq() {
    // Embedded Rust firmware using rp2040-pac #[interrupt]:
    // Sets GPIO25 high, then timer IRQ toggles it. After interrupt fires,
    // GPIO25 should be low (toggled off by handler).
    let elf_data = match build_firmware_rs("timer_irq") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "Rust timer_irq firmware should not halt");
    // GPIO25 was set high in main, then toggled off by the IRQ handler
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        0,
        "GPIO25 should be toggled off by timer IRQ handler"
    );
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_rust_uart_hello() {
    let elf_data = match build_firmware_rs("uart_hello") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "uart_hello should not halt");
    let tx_data = sys.uart0.drain_tx();
    assert_eq!(
        tx_data, b"Hello\n",
        "UART0 should have transmitted 'Hello\\n'"
    );
}

#[test]
fn elf_rust_timer_periodic() {
    let elf_data = match build_firmware_rs("timer_periodic") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    // Run 50us = 6250 ticks. First alarm at 10us, then re-armed periodically.
    sys.run_until(Tick(6250));

    assert!(!sys.is_halted(), "timer_periodic should not halt");
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_rust_multi_gpio() {
    // Final state: GPIO0=0 (set then cleared), GPIO1=0, GPIO2=1 (XOR), GPIO25=1.
    let elf_data = match build_firmware_rs("multi_gpio") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1000));

    assert!(!sys.is_halted(), "multi_gpio should not halt");
    let pin_mask = (1u32 << 0) | (1 << 1) | (1 << 2) | (1 << 25);
    assert_eq!(
        sys.sio.gpio.oe() & pin_mask,
        pin_mask,
        "all four pins should be configured as output"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 0),
        0,
        "GPIO0 should be low (cleared)"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 1),
        0,
        "GPIO1 should be low (never set)"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 2),
        1 << 2,
        "GPIO2 should be high (XOR toggled)"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be high"
    );
}

#[test]
fn elf_rust_hw_divider() {
    // 100/7=14 via SIO HW divider, quotient output on GPIO[7:0].
    let elf_data = match build_firmware_rs("hw_divider") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "hw_divider should not halt");
    assert_eq!(
        sys.sio.gpio.out() & 0xFF,
        14,
        "GPIO[7:0] should show quotient 14 (100/7)"
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be high (done)"
    );
}

#[test]
fn elf_rust_uart_counter() {
    // Timer IRQ fires every 100us, increments counter, prints to UART, toggles LED.
    // Run for 500us (62500 ticks) → expect ~5 IRQs.
    let elf_data = match build_firmware_rs("uart_counter") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(62500));

    assert!(!sys.is_halted(), "uart_counter should not halt");

    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);

    // Should start with "start\r\n"
    assert!(
        output.starts_with("start\r\n"),
        "should print startup message, got: {:?}",
        output
    );

    // Should have counter lines "1\r\n", "2\r\n", etc.
    let lines: Vec<&str> = output.trim_end().split("\r\n").collect();
    assert!(
        lines.len() >= 4,
        "expected at least startup + 3 counter lines, got {} lines: {:?}",
        lines.len(),
        lines
    );

    // Verify counter values are sequential
    for (i, &line) in lines[1..].iter().enumerate() {
        let expected = format!("{}", i + 1);
        assert_eq!(
            line, expected,
            "counter line {} should be '{}', got '{}'",
            i, expected, line
        );
    }
}

#[test]
fn elf_rust_gpio_uart_status() {
    // Reads GPIO[3:0] input, reports via UART, sets LED based on GPIO0.
    let elf_data = match build_firmware_rs("gpio_uart_status") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    // Test case 1: GPIO0 = 1, GPIO1 = 1 → pins = 0b0011
    let mut sys = Rp2040System::new();
    sys.set_gpio_input(0b0011); // simulate external input
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "gpio_uart_status should not halt");
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(
        output.contains("GPIO[3:0]=0011"),
        "should report GPIO input 0011, got: {:?}",
        output
    );
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "LED should be ON when GPIO0=1"
    );

    // Test case 2: GPIO0 = 0 → LED off
    let mut sys2 = Rp2040System::new();
    sys2.set_gpio_input(0b1010); // GPIO0=0, GPIO1=1, GPIO2=0, GPIO3=1
    sys2.load_elf(&elf_data).unwrap();

    sys2.run_until(Tick(2000));

    assert!(!sys2.is_halted());
    let tx_data2 = sys2.uart0.drain_tx();
    let output2 = String::from_utf8_lossy(&tx_data2);
    assert!(
        output2.contains("GPIO[3:0]=1010"),
        "should report GPIO input 1010, got: {:?}",
        output2
    );
    assert_eq!(
        sys2.sio.gpio.out() & (1 << 25),
        0,
        "LED should be OFF when GPIO0=0"
    );
}

// === rp2040-hal firmware tests ===

#[test]
fn elf_hal_blink() {
    // rp2040-hal GPIO blink: uses Pins::new(), into_push_pull_output(), set_high()
    let elf_data = match build_firmware_rs("hal_blink") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert_not_halted(&sys, "hal_blink");
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high (LED on) via HAL\n  {}",
        sys.debug_summary()
    );
    assert_eq!(
        sys.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be output via HAL\n  {}",
        sys.debug_summary()
    );
}

#[test]
fn elf_hal_uart_hello() {
    // rp2040-hal UART: init_clocks_and_plls() + UartPeripheral::new() + write!()
    let elf_data = match build_firmware_rs("hal_uart_hello") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(50000));

    assert_not_halted(&sys, "hal_uart_hello");
    assert_uart_tx(&mut sys, b"Hello HAL\r\n", "hal_uart_hello");
}

#[test]
fn elf_hal_peripherals_take() {
    // Smoke test: Peripherals::take() (which internally uses critical-section
    // via SPINLOCK31) completes without hanging. This exercises the spinlock
    // MMIO path but does not prove acquire actually occurred — a PRIMASK-only
    // critical-section would also pass. See sio::tests for direct spinlock tests.
    let elf_data = match build_firmware_rs("hal_peripherals_take") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert_not_halted(&sys, "hal_peripherals_take");
    assert_eq!(
        sys.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high via Peripherals::take()\n  {}",
        sys.debug_summary()
    );
    // Verify SPINLOCK31 was released after critical section completed.
    // Peripherals::take() acquires SPINLOCK31, so it must be released afterward.
    let spinlock_st = sys.sio.read(0, 0x05C);
    assert_eq!(
        spinlock_st & (1 << 31),
        0,
        "SPINLOCK31 should be released after Peripherals::take() completes, SPINLOCK_ST={:#010x}\n  {}",
        spinlock_st,
        sys.debug_summary()
    );
}

/// Helper: run hal_gpio_input_output firmware with given gpio_in, return (gpio_out, gpio_oe, uart_output).
fn run_hal_gpio_input_output(elf_data: &[u8], gpio_in: u32) -> (u32, u32, Vec<u8>) {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf_data).unwrap();
    sys.set_gpio_input(gpio_in);
    sys.run_until(Tick(50000));
    assert_not_halted(
        &sys,
        &format!("hal_gpio_input_output(gpio_in={:#06b})", gpio_in),
    );
    let tx = sys.uart0.drain_tx();
    (sys.sio.gpio.out(), sys.sio.gpio.oe(), tx)
}

#[test]
fn elf_hal_gpio_input_output() {
    let elf_data = match build_firmware_rs("hal_gpio_input_output") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    // Case 1: Both GPIO2 and GPIO3 high
    let (gpio_out, gpio_oe, tx) = run_hal_gpio_input_output(&elf_data, 0b1100);
    assert_eq!(
        gpio_out & (1 << 25),
        1 << 25,
        "GPIO25 should be high when GPIO2=high"
    );
    assert_eq!(
        gpio_out & (1 << 16),
        1 << 16,
        "GPIO16 should be high when GPIO3=high"
    );
    assert_eq!(
        gpio_oe & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
    assert_eq!(
        gpio_oe & (1 << 16),
        1 << 16,
        "GPIO16 should be configured as output"
    );
    assert_eq!(tx, b"IN:0C\r\n", "UART should report IN:0C");

    // Case 2: Only GPIO2 high (GPIO3 low) — distinguishes GPIO2 vs GPIO3 mapping
    let (gpio_out, gpio_oe, tx) = run_hal_gpio_input_output(&elf_data, 0b0100);
    assert_eq!(
        gpio_out & (1 << 25),
        1 << 25,
        "GPIO25 should be high when GPIO2=high"
    );
    assert_eq!(
        gpio_out & (1 << 16),
        0,
        "GPIO16 should be low when GPIO3=low"
    );
    assert_eq!(gpio_oe & (1 << 25), 1 << 25, "GPIO25 output enable");
    assert_eq!(
        gpio_oe & (1 << 16),
        1 << 16,
        "GPIO16 output enable even when low"
    );
    assert_eq!(tx, b"IN:04\r\n", "UART should report IN:04");

    // Case 3: Only GPIO3 high (GPIO2 low) — confirms independent control
    let (gpio_out, _gpio_oe, tx) = run_hal_gpio_input_output(&elf_data, 0b1000);
    assert_eq!(
        gpio_out & (1 << 25),
        0,
        "GPIO25 should be low when GPIO2=low"
    );
    assert_eq!(
        gpio_out & (1 << 16),
        1 << 16,
        "GPIO16 should be high when GPIO3=high"
    );
    assert_eq!(tx, b"IN:08\r\n", "UART should report IN:08");

    // Case 4: Both inputs low
    let (gpio_out, _gpio_oe, tx) = run_hal_gpio_input_output(&elf_data, 0b0000);
    assert_eq!(
        gpio_out & (1 << 25),
        0,
        "GPIO25 should be low when GPIO2=low"
    );
    assert_eq!(
        gpio_out & (1 << 16),
        0,
        "GPIO16 should be low when GPIO3=low"
    );
    assert_eq!(tx, b"IN:00\r\n", "UART should report IN:00");
}

#[test]
fn elf_hal_timer_read() {
    // HAL Timer: init timer, read counter, report via UART.
    let elf_data = match build_firmware_rs("hal_timer_read") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(50000));

    assert_not_halted(&sys, "hal_timer_read");
    // Firmware reads timer counter and writes "T:<us>\r\n" via UART.
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(
        output.starts_with("T:"),
        "hal_timer_read: expected output starting with 'T:', got: {:?}\n  {}",
        output,
        sys.debug_summary()
    );
    assert!(
        output.ends_with("\r\n"),
        "hal_timer_read: expected output ending with '\\r\\n', got: {:?}\n  {}",
        output,
        sys.debug_summary()
    );
    // Parse the timer value and verify it's a valid positive number.
    // We only check > 0 (timer has advanced), not an upper bound, because
    // the exact value depends on codegen (number of instructions before
    // get_counter()), which can change with toolchain/HAL updates.
    let num_str = output.trim_start_matches("T:").trim_end_matches("\r\n");
    let timer_us: u64 = num_str.parse().unwrap_or_else(|_| {
        panic!(
            "hal_timer_read: could not parse timer value {:?}\n  {}",
            num_str,
            sys.debug_summary()
        )
    });
    assert!(
        timer_us > 0,
        "hal_timer_read: timer should have advanced past 0, got {}\n  {}",
        timer_us,
        sys.debug_summary()
    );
}

// =======================================================================
// Phase C firmware integration tests (C7)
// =======================================================================

#[test]
fn elf_dma_memcpy() {
    // DMA memory-to-memory copy: 4 words via channel 0, unpaced.
    // Firmware verifies dst == src and prints "ok\r\n" via UART.
    let elf_data = match build_firmware_c("dma_memcpy") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert!(
        !sys.is_halted(),
        "dma_memcpy: firmware should not halt\n  {}",
        sys.debug_summary()
    );
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert_eq!(
        output,
        "ok\r\n",
        "dma_memcpy: expected 'ok\\r\\n', got {:?}\n  {}",
        output,
        sys.debug_summary()
    );
}

#[test]
fn elf_dma_uart_tx() {
    // DMA transfers "hello\r\n" to UART0 DR (byte-sized, unpaced, no write increment).
    let elf_data = match build_firmware_c("dma_uart_tx") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert!(
        !sys.is_halted(),
        "dma_uart_tx: firmware should not halt\n  {}",
        sys.debug_summary()
    );
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert_eq!(
        output,
        "hello\r\n",
        "dma_uart_tx: expected 'hello\\r\\n', got {:?}\n  {}",
        output,
        sys.debug_summary()
    );
}

#[test]
fn elf_pio_blink() {
    // PIO0 SM0 toggles GPIO25 every tick (clkdiv=1, SET PINS 1/0 loop).
    // Observe resolved_gpio for toggling pattern after SM enable.
    let elf_data = match build_firmware_c("pio_blink") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    // Run enough ticks for firmware init + PIO toggling.
    // Record GPIO25 state after each step.
    let mut gpio25_history: Vec<bool> = Vec::new();
    sys.run_until_with(Tick(2000), |sys| {
        // Check resolved pin level (out & oe), not just OUT latch
        let pin25 = (sys.resolved_gpio.out() & sys.resolved_gpio.oe()) & (1 << 25) != 0;
        gpio25_history.push(pin25);
    });

    assert!(
        !sys.is_halted(),
        "pio_blink: firmware should not halt\n  {}",
        sys.debug_summary()
    );

    // Find the first rising edge (false → true transition)
    let first_rise = gpio25_history
        .windows(2)
        .position(|w| !w[0] && w[1])
        .unwrap_or_else(|| {
            panic!(
                "pio_blink: no rising edge found in GPIO25 history\n  {}",
                sys.debug_summary()
            )
        });

    // After the first rise, verify alternating 1,0,1,0 pattern
    let pattern = &gpio25_history[first_rise + 1..];
    assert!(
        pattern.len() >= 8,
        "pio_blink: not enough samples after first edge ({} samples)\n  {}",
        pattern.len(),
        sys.debug_summary()
    );

    for (i, &val) in pattern[..8].iter().enumerate() {
        let expected = i % 2 == 0; // true, false, true, false, ...
        assert_eq!(
            val,
            expected,
            "pio_blink: GPIO25 pattern mismatch at offset {} (expected {}, got {})\n  history[{}..{}]: {:?}\n  {}",
            i,
            expected,
            val,
            first_rise + 1,
            first_rise + 9,
            &pattern[..8],
            sys.debug_summary()
        );
    }
}

#[test]
fn elf_pio_loopback() {
    // PIO0 SM0: pull → OUT pins → IN pins → autopush to RX FIFO.
    // Write 0x42 to TX, expect "00000042\r\n" on UART (hex of looped-back value).
    let elf_data = match build_firmware_c("pio_loopback") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert!(
        !sys.is_halted(),
        "pio_loopback: firmware should not halt\n  {}",
        sys.debug_summary()
    );
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert_eq!(
        output,
        "00000042\r\n",
        "pio_loopback: expected '00000042\\r\\n', got {:?}\n  {}",
        output,
        sys.debug_summary()
    );
}

#[test]
fn elf_dma_pio_tx() {
    // DMA transfers 8 words to PIO0 TXF0 (DREQ-paced on PIO0_TX0).
    // PIO pulls each word and outputs low 8 bits to GPIO0-7.
    // DMA must wait for TX FIFO space (backpressure), so all 8 transfers complete.
    let elf_data = match build_firmware_c("dma_pio_tx") {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    // Record distinct GPIO output values to verify PIO actually received data.
    // DMA data is {0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80}.
    let mut gpio_values_seen: Vec<u8> = Vec::new();
    let mut prev_gpio = 0u8;
    sys.run_until_with(Tick(10000), |sys| {
        let gpio_low8 = (sys.resolved_gpio.out() & sys.resolved_gpio.oe() & 0xFF) as u8;
        if gpio_low8 != prev_gpio && gpio_low8 != 0 {
            gpio_values_seen.push(gpio_low8);
            prev_gpio = gpio_low8;
        }
    });

    assert!(
        !sys.is_halted(),
        "dma_pio_tx: firmware should not halt\n  {}",
        sys.debug_summary()
    );
    let tx_data = sys.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert_eq!(
        output,
        "ok\r\n",
        "dma_pio_tx: expected 'ok\\r\\n', got {:?}\n  {}",
        output,
        sys.debug_summary()
    );
    // Verify PIO actually output the DMA data values on GPIO
    let expected: Vec<u8> = vec![0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];
    assert_eq!(
        gpio_values_seen,
        expected,
        "dma_pio_tx: GPIO output values should match DMA data\n  seen: {:?}\n  expected: {:?}\n  {}",
        gpio_values_seen,
        expected,
        sys.debug_summary()
    );
}
