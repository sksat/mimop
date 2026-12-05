//! End-to-end tests using Rp2040System.
//!
//! These test realistic scenarios: multi-instruction programs, peripheral interaction,
//! Timer IRQ handling, SIO HW divider, UART TX, GPIO control, and SRAM bank contention.

use essiun_core::board::FaultPolicy;
use essiun_core::time::Tick;
use essiun_rp2040::bus::WriteKind;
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
    let tx_data = sys.periph.uart0.drain_tx();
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
    sys.core0.cpu.pc = pc;
    sys.core0.cpu.sp_main = 0x20042000;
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
    assert_eq!(sys.core0.cpu.r[1], 55, "fib(10) should be 55");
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
    sys.core0.cpu.r[1] = 0x20000200; // store target

    // Execute: BL (1 step) -> MOVS R0,#42 (1) -> BX LR (1) -> STR (1)
    step_n(&mut sys, 4);

    assert_eq!(sys.core0.cpu.r[0], 42);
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
    sys.core0.cpu.r[0] = 100; // dividend
    sys.core0.cpu.r[1] = 7; // divisor
    sys.core0.cpu.r[2] = 0xD0000060; // SIO DIV_UDIVIDEND

    step_n(&mut sys, 4);

    assert_eq!(sys.core0.cpu.r[3], 14, "100/7 quotient should be 14");
    assert_eq!(sys.core0.cpu.r[4], 2, "100/7 remainder should be 2");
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
    sys.core0.cpu.r[0] = 1 << 25;
    sys.core0.cpu.r[1] = 0xD0000020; // GPIO_OE
    step_n(&mut sys, 1); // STR -> OE

    // Now set GPIO_OUT via SET register
    sys.core0.cpu.r[1] = 0xD0000010; // GPIO_OUT base
    sys.core0.cpu.pc = 0x20000000; // reuse STR R0, [R1, #0]
    step_n(&mut sys, 1);

    assert_eq!(sys.periph.sio.gpio.oe() & (1 << 25), 1 << 25);
    assert_eq!(sys.periph.sio.gpio.out() & (1 << 25), 1 << 25);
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
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor); // VTOR
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ0

    // Configure Timer: set ALARM0 to fire very soon
    // Writing ALARM0 (offset 0x10) auto-arms it, ARMED register is at offset 0x20
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0 interrupt
    sys.periph.timer.write(sys.current_tick, 0x10, 1); // ALARM0 target = 1us (auto-arms)

    // Run for a bunch of ticks - timer should fire and handler should execute
    sys.run_until(Tick(500));

    assert_eq!(sys.core0.cpu.r[5], 99, "IRQ handler should have set R5=99");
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
    assert_eq!(sys.core0.cpu.r[0], 5, "R0 should be restored by POP");
    assert_eq!(sys.core0.cpu.pc, 0x20000006, "PC should return after BL");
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
    sys.core0.cpu.r[0] = src;
    sys.core0.cpu.r[1] = dst;
    sys.core0.cpu.r[2] = 4;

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
    sys.core0.cpu.r[0] = 0;
    step_n(&mut sys, 4);
    assert_eq!(sys.core0.cpu.r[1], 1, "R0==0 should take then-branch");

    // Test case 2: R0 != 0 -> R1 = 2
    let mut sys2 = Rp2040System::new();
    load_instructions(&mut sys2, 0x20000000, code);
    sys2.core0.cpu.r[0] = 5;
    step_n(&mut sys2, 3); // CMP + BNE(taken) + MOVS
    assert_eq!(sys2.core0.cpu.r[1], 2, "R0!=0 should take else-branch");
}

// === RESETS / clock initialization ===

#[test]
fn poll_resets_done_loop() {
    // Poll the 25 implemented RESET_DONE bits after releasing reset.
    // LDR R0, [R1, #0]     ; read RESET_DONE
    // CMP R0, R2           ; compare with implemented mask
    // BNE loop             ; loop until released
    let mut sys = Rp2040System::new();
    sys.periph.resets.write(0, 0, WriteKind::Normal);

    #[rustfmt::skip]
    let code: &[u16] = &[
        0x6808, // LDR R0, [R1, #0]
        0x4290, // CMP R0, R2
        0xD1FC, // BNE -4 (back to LDR)
        0xE7FE, // B .
    ];
    load_instructions(&mut sys, 0x20000000, code);
    sys.core0.cpu.r[1] = 0x4000C008; // RESET_DONE
    sys.core0.cpu.r[2] = 0x01ff_ffff;

    // Should exit loop immediately after all 25 reset releases.
    step_n(&mut sys, 4);

    // If we got past the loop, PC should be at B . (0x20000006)
    assert_eq!(
        sys.core0.cpu.pc, 0x20000006,
        "should exit poll loop immediately"
    );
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
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ0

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
    sys.core0.cpu.r[0] = 1; // INTE value
    sys.core0.cpu.r[1] = 0x40054000; // Timer base
    sys.core0.cpu.r[2] = 1; // ALARM0 target = 1us

    // Run enough ticks for CPU to write registers and timer to fire
    sys.run_until(Tick(500));

    assert_eq!(
        sys.core0.cpu.r[5], 77,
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

    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1);

    // Pre-configure INTE via direct write (not CPU)
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01);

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
    sys.core0.cpu.r[1] = 0x40054000;
    sys.core0.cpu.r[2] = target_us;

    // After 1 step: CPU writes ALARM0, step_timer fires it,
    // check_pending_irqs enters handler.
    // After a few more steps the handler runs and returns.
    step_n(&mut sys, 4); // STR + handler(MOVS + BX LR) + return to B.

    assert_eq!(
        sys.core0.cpu.r[6], 88,
        "same-tick alarm should fire immediately"
    );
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

    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ0

    // Set up timer alarm to fire at 1us
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE
    sys.periph.timer.write(sys.current_tick, 0x10, 1); // ALARM0 = 1us

    sys.core0.cpu.r[7] = 0;

    // Run long enough for alarm to fire and handler to be called multiple times
    // (each time handler returns without clearing INTR, IRQ should re-pend)
    sys.run_until(Tick(1000));

    assert!(
        sys.core0.cpu.r[7] > 1,
        "handler should fire more than once due to re-pending (got {})",
        sys.core0.cpu.r[7]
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

    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1);

    sys.periph.timer.write(sys.current_tick, 0x38, 0x01);
    sys.periph.timer.write(sys.current_tick, 0x10, 1); // ALARM0 = 1us

    sys.core0.cpu.r[3] = literal_addr;
    sys.core0.cpu.r[5] = 0x40054034; // TIMER INTR
    sys.core0.cpu.r[7] = 0;

    sys.run_until(Tick(2000));

    assert_eq!(
        sys.core0.cpu.r[7], 1,
        "handler should fire exactly once when INTR is cleared (got {})",
        sys.core0.cpu.r[7]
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
    assert_eq!(sys.core0.cpu.pc, 0x20000008);
    assert_eq!(sys.core0.cpu.sp_main, 0x20042000);

    // Set R1 to target address (in real firmware this would be via LDR literal)
    sys.core0.cpu.r[1] = 0x20001000;

    step_n(&mut sys, 2); // MOVS + STR
    assert_eq!(sys.core0.cpu.r[0], 42);
    assert_eq!(sys.bus.sram().read32(0x20001000), Some(42));
}

fn build_firmware(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
}

fn build_firmware_c(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name)
}

#[test]
fn elf_toolchain_firmware() {
    let elf_data = match build_firmware("store42") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    let result = sys.load_elf(&elf_data).unwrap();

    assert_eq!(result.initial_sp, 0x20042000);
    assert_eq!(result.entry_point, 0x20000008);
    assert_eq!(sys.core0.cpu.pc, 0x20000008);
    assert_eq!(sys.core0.cpu.sp_main, 0x20042000);

    step_n(&mut sys, 3);

    assert_eq!(sys.core0.cpu.r[0], 42);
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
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
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 (LED) should be set high"
    );
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_timer_irq() {
    let elf_data = match build_firmware("timer_irq") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high"
    );
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be output"
    );
}

fn build_firmware_rs(bin_name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_rs(env!("CARGO_MANIFEST_DIR"), bin_name)
}

#[test]
fn elf_rust_blink() {
    // Embedded Rust firmware using cortex-m-rt + rp2040-pac:
    // Standard GPIO25 init and LED on, no emulator-specific markers.
    let elf_data = match build_firmware_rs("blink") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1000));

    assert!(!sys.is_halted(), "Rust firmware should not halt");
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high (LED on)"
    );
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "Rust timer_irq firmware should not halt");
    // GPIO25 was set high in main, then toggled off by the IRQ handler
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        0,
        "GPIO25 should be toggled off by timer IRQ handler"
    );
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
        1 << 25,
        "GPIO25 should be configured as output"
    );
}

#[test]
fn elf_rust_uart_hello() {
    let elf_data = match build_firmware_rs("uart_hello") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1_000_000));

    assert!(!sys.is_halted(), "uart_hello should not halt");
    let tx_data = sys.periph.uart0.drain_tx();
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    // Run 50us = 6250 ticks. First alarm at 10us, then re-armed periodically.
    sys.run_until(Tick(6250));

    assert!(!sys.is_halted(), "timer_periodic should not halt");
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1000));

    assert!(!sys.is_halted(), "multi_gpio should not halt");
    let pin_mask = (1u32 << 0) | (1 << 1) | (1 << 2) | (1 << 25);
    assert_eq!(
        sys.periph.sio.gpio.oe() & pin_mask,
        pin_mask,
        "all four pins should be configured as output"
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 0),
        0,
        "GPIO0 should be low (cleared)"
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 1),
        0,
        "GPIO1 should be low (never set)"
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 2),
        1 << 2,
        "GPIO2 should be high (XOR toggled)"
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(2000));

    assert!(!sys.is_halted(), "hw_divider should not halt");
    assert_eq!(
        sys.periph.sio.gpio.out() & 0xFF,
        14,
        "GPIO[7:0] should show quotient 14 (100/7)"
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be high (done)"
    );
}

#[test]
fn elf_rust_uart_counter() {
    // Timer IRQ fires every 100us, increments counter, prints to UART, toggles LED.
    let elf_data = match build_firmware_rs("uart_counter") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1_000_000));

    assert!(!sys.is_halted(), "uart_counter should not halt");

    let tx_data = sys.periph.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);

    // Should start with "start\r\n"
    assert!(
        output.starts_with("start\r\n"),
        "should print startup message, got: {:?}",
        output
    );

    // Should have counter lines "1\r\n", "2\r\n", etc.
    let mut lines: Vec<&str> = output.split("\r\n").collect();
    lines.pop();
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };

    // Test case 1: GPIO0 = 1, GPIO1 = 1 → pins = 0b0011
    let mut sys = Rp2040System::new();
    sys.set_gpio_input(0b0011); // simulate external input
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1_000_000));

    assert!(!sys.is_halted(), "gpio_uart_status should not halt");
    let tx_data = sys.periph.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(
        output.contains("GPIO[3:0]=0011"),
        "should report GPIO input 0011, got: {:?}",
        output
    );
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "LED should be ON when GPIO0=1"
    );

    // Test case 2: GPIO0 = 0 → LED off
    let mut sys2 = Rp2040System::new();
    sys2.set_gpio_input(0b1010); // GPIO0=0, GPIO1=1, GPIO2=0, GPIO3=1
    sys2.load_elf(&elf_data).unwrap();

    sys2.run_until(Tick(1_000_000));

    assert!(!sys2.is_halted());
    let tx_data2 = sys2.periph.uart0.drain_tx();
    let output2 = String::from_utf8_lossy(&tx_data2);
    assert!(
        output2.contains("GPIO[3:0]=1010"),
        "should report GPIO input 1010, got: {:?}",
        output2
    );
    assert_eq!(
        sys2.periph.sio.gpio.out() & (1 << 25),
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert_not_halted(&sys, "hal_blink");
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high (LED on) via HAL\n  {}",
        sys.debug_summary()
    );
    assert_eq!(
        sys.periph.sio.gpio.oe() & (1 << 25),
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(18_000_000));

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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(5000));

    assert_not_halted(&sys, "hal_peripherals_take");
    assert_eq!(
        sys.periph.sio.gpio.out() & (1 << 25),
        1 << 25,
        "GPIO25 should be set high via Peripherals::take()\n  {}",
        sys.debug_summary()
    );
    // Verify SPINLOCK31 was released after critical section completed.
    // Peripherals::take() acquires SPINLOCK31, so it must be released afterward.
    let spinlock_st = sys.periph.sio.read(0, 0x05C);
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
    sys.run_until(Tick(18_000_000));
    assert_not_halted(
        &sys,
        &format!("hal_gpio_input_output(gpio_in={:#06b})", gpio_in),
    );
    let tx = sys.periph.uart0.drain_tx();
    (sys.periph.sio.gpio.out(), sys.periph.sio.gpio.oe(), tx)
}

#[test]
fn elf_hal_gpio_input_output() {
    let elf_data = match build_firmware_rs("hal_gpio_input_output") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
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
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(18_000_000));

    assert_not_halted(&sys, "hal_timer_read");
    // Firmware reads timer counter and writes "T:<us>\r\n" via UART.
    let tx_data = sys.periph.uart0.drain_tx();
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
    let tx_data = sys.periph.uart0.drain_tx();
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
    let tx_data = sys.periph.uart0.drain_tx();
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
fn elf_uart_dual_echo() {
    // WF-D: banner on both UARTs, then per-port echo. This firmware backs
    // the web UI's per-port terminal e2e, where "the UART1 pane is empty"
    // is ambiguous between a broken UI and a broken firmware. Pinning the
    // firmware's behaviour here settles that: if this test passes and the
    // browser still shows nothing on UART1, the bug is in the UI.
    let elf_data = match build_firmware_c("uart_dual_echo") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    sys.run_until(Tick(1_000_000));

    assert!(
        !sys.is_halted(),
        "uart_dual_echo: firmware should not halt\n  {}",
        sys.debug_summary()
    );

    // Distinct banners: a firmware that wrote the same text to both, or
    // wrote both to UART0, could not distinguish a port-routing bug in
    // the UI from correct behaviour.
    let uart0 = String::from_utf8_lossy(&sys.periph.uart0.drain_tx()).into_owned();
    let uart1 = String::from_utf8_lossy(&sys.periph.uart1.drain_tx()).into_owned();
    assert_eq!(
        uart0,
        "port0 ready\r\n",
        "uart_dual_echo: UART0 banner\n  {}",
        sys.debug_summary()
    );
    assert_eq!(
        uart1,
        "port1 ready\r\n",
        "uart_dual_echo: UART1 banner\n  {}",
        sys.debug_summary()
    );

    // Echo stays on the port the byte arrived on. Injecting a different
    // byte per port catches a firmware that echoed both to one UART as
    // well as one that crossed them.
    sys.periph.uart0.inject_rx(b'A');
    sys.periph.uart1.inject_rx(b'B');
    sys.run_until(Tick(1_200_000));

    let echo0 = String::from_utf8_lossy(&sys.periph.uart0.drain_tx()).into_owned();
    let echo1 = String::from_utf8_lossy(&sys.periph.uart1.drain_tx()).into_owned();
    assert_eq!(
        echo0,
        "A",
        "uart_dual_echo: UART0 echo\n  {}",
        sys.debug_summary()
    );
    assert_eq!(
        echo1,
        "B",
        "uart_dual_echo: UART1 echo\n  {}",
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
    let tx_data = sys.periph.uart0.drain_tx();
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
            essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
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
    let tx_data = sys.periph.uart0.drain_tx();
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

// === Dual-core (F5) ===

/// launch_core1() sets Core 1 state correctly.
#[test]
fn launch_core1_sets_state() {
    let mut sys = Rp2040System::new();
    let entry = 0x20000100u32;
    let sp = 0x20041000u32;
    let vtor = 0x10000000u32;

    sys.launch_core1(entry, sp, vtor);

    assert_eq!(sys.core1.cpu.pc, entry);
    assert_eq!(sys.core1.cpu.sp_main, sp);
    // VTOR is at 0xE000ED08 — read via NVIC
    assert_eq!(sys.core1.scs.nvic.read_reg(0xE000ED08), Some(vtor));
}

/// Core 1 does not execute when not launched.
#[test]
fn core1_not_running_by_default() {
    let mut sys = Rp2040System::new();
    // Place a MOV R0, #1 at address 0 for core1
    sys.core1.cpu.pc = 0x20000000;
    sys.bus
        .sram_mut()
        .load(0x20000000, &0x2001u16.to_le_bytes()); // MOVS R0, #1

    // Place NOP for core0
    sys.core0.cpu.pc = 0x20000100;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.bus
        .sram_mut()
        .load(0x20000100, &0xBF00u16.to_le_bytes()); // NOP
    // Put an infinite loop after NOP for core0
    // B . (branch to self): encoding 0xE7FE
    sys.bus
        .sram_mut()
        .load(0x20000102, &0xE7FEu16.to_le_bytes());

    step_n(&mut sys, 1);

    // Core 1 should NOT have executed (R0 still 0)
    assert_eq!(
        sys.core1.cpu.r[0], 0,
        "Core 1 should not execute when not launched"
    );
}

/// Both cores execute each tick when Core 1 is launched.
/// Core 0 increments R0, Core 1 increments R1 — after N steps, both should be N.
#[test]
fn dual_core_both_step() {
    let mut sys = Rp2040System::new();

    // Core 0 code at 0x20000000: ADDS R0, #1 then B .-2
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x3001, // ADDS R0, #1
        0xE7FD, // B .-2 (back to ADDS)
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1 code at 0x20001000: ADDS R1, #1 then B .-2
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x3101, // ADDS R1, #1
        0xE7FD, // B .-2 (back to ADDS)
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Step 10 times
    step_n(&mut sys, 10);

    // Each core should have executed its ADDS some number of times.
    // With the loop, each step executes one instruction per core.
    // Step 1: ADDS, Step 2: B (back), Step 3: ADDS, etc.
    // So in 10 steps: 5 ADDS per core.
    assert_eq!(
        sys.core0.cpu.r[0], 5,
        "Core 0 should increment R0 each iteration"
    );
    assert_eq!(
        sys.core1.cpu.r[1], 5,
        "Core 1 should increment R1 each iteration"
    );
}

/// Core 0 writes to SRAM, Core 1 reads it via shared memory.
#[test]
fn dual_core_shared_sram() {
    let mut sys = Rp2040System::new();

    // Write a known value to SRAM that Core 1 will read
    let shared_addr = 0x20002000u32;
    sys.bus
        .sram_mut()
        .load(shared_addr, &0xDEADBEEFu32.to_le_bytes());

    // Core 0: NOP loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes()); // B .
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: LDR R0, [R1, #0] then B .
    // Set R1 = shared_addr before launching
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6808, // LDR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[1] = shared_addr;

    step_n(&mut sys, 2);

    assert_eq!(
        sys.core1.cpu.r[0], 0xDEADBEEF,
        "Core 1 should read value written to shared SRAM"
    );
}

/// Each core has independent NVIC (enable on one doesn't affect the other).
#[test]
fn dual_core_independent_nvic() {
    let mut sys = Rp2040System::new();

    // Enable IRQ 0 on NVIC0 only
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // IRQ 0 should be enabled on NVIC0 but not NVIC1
    assert_ne!(
        sys.core0.scs.nvic.read_reg(0xE000E100).unwrap() & 1,
        0,
        "IRQ 0 should be enabled on NVIC0"
    );
    assert_eq!(
        sys.core1.scs.nvic.read_reg(0xE000E100).unwrap() & 1,
        0,
        "IRQ 0 should NOT be enabled on NVIC1"
    );

    // Enable a different IRQ on NVIC1
    sys.core1.scs.nvic.write_reg(0xE000E100, 2); // ISER: enable IRQ 1

    assert_eq!(
        sys.core0.scs.nvic.read_reg(0xE000E100).unwrap() & 2,
        0,
        "IRQ 1 should NOT be enabled on NVIC0"
    );
    assert_ne!(
        sys.core1.scs.nvic.read_reg(0xE000E100).unwrap() & 2,
        0,
        "IRQ 1 should be enabled on NVIC1"
    );
}

/// SIO CPUID returns the correct core ID for each core.
#[test]
fn sio_cpuid_per_core() {
    let mut sys = Rp2040System::new();

    // Core 0: read CPUID (SIO 0x000) into R0
    // LDR R0, [R1, #0] where R1 = 0xD0000000
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6808, // LDR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[1] = 0xD0000000; // SIO base

    // Core 1: same code, read CPUID into R0
    let core1_base = 0x20001000u32;
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[1] = 0xD0000000; // SIO base

    step_n(&mut sys, 2);

    assert_eq!(sys.core0.cpu.r[0], 0, "Core 0 CPUID should be 0");
    assert_eq!(sys.core1.cpu.r[0], 1, "Core 1 CPUID should be 1");
}

// === Boot protocol (F6) ===

/// SDK multicore boot protocol: Core 0 sends sequence via FIFO,
/// boot protocol handler launches Core 1.
#[test]
fn boot_protocol_launches_core1() {
    let mut sys = Rp2040System::new();
    sys.periph.sio.fifo.drain_rx(0); // Consume the ROM power-on ready zero.

    let vtor = 0x10000000u32;
    let sp = 0x20041000u32;

    // Core 0 just loops
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1 entry: MOVS R5, #42; B .
    let core1_entry = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x252A, // MOVS R5, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_entry + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Drive the boot protocol by writing to SIO FIFO and stepping
    let boot_seq: &[u32] = &[0, 0, 1, vtor, sp, core1_entry];
    for &val in boot_seq {
        sys.write_sio_core(0, 0x054, val); // Core 0 writes FIFO_WR → boot protocol
        sys.step_one();
    }

    // After the 6th step_one, Core 1 should be launched and may have
    // already executed one instruction (MOVS R5, #42).
    assert_eq!(sys.core1.cpu.sp_main, sp, "Core 1 SP should be set");
    assert_eq!(
        sys.core1.scs.nvic.read_reg(0xE000ED08),
        Some(vtor),
        "Core 1 VTOR should be set"
    );

    // Verify echo values were pushed to Core 0's RX FIFO: the boot ROM
    // echoes all six words, ENTRY included (pico-sdk's
    // multicore_launch_core1_raw waits for that last echo too).
    for &expected in boot_seq {
        let val = sys.periph.sio.read(0, 0x058); // Core 0 reads FIFO_RD
        assert_eq!(val, expected, "Echo mismatch");
    }
    assert_eq!(
        sys.periph.sio.read(0, 0x050) & 1,
        0,
        "exactly one reply per word"
    );

    // Core 1 should have executed MOVS R5, #42 (launched during last step_one)
    assert_eq!(
        sys.core1.cpu.r[5], 42,
        "Core 1 should have executed after boot"
    );
}

/// Firmware E2E: Core 0 launches Core 1 via FIFO boot protocol (assembly).
/// Core 0 writes 0xC0C0 to 0x20010000, Core 1 writes 0xC1C1 to 0x20010004.
#[test]
fn firmware_multicore_simple() {
    let elf_data = match build_firmware("multicore_simple") {
        Some(d) => d,
        None => {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
            return;
        }
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();

    // Run enough steps for Core 0 to execute boot protocol and both cores to write markers.
    // Boot protocol: 6 STR + 5 LDR (echo reads) + marker write = ~15 instructions for Core 0.
    // Core 1: 3 instructions (LDR + LDR + STR).
    // Give plenty of headroom.
    sys.run_until(Tick(200));

    assert_not_halted(&sys, "firmware_multicore_simple");

    // Core 0 marker
    assert_eq!(
        sys.bus.sram().read32(0x20010000),
        Some(0xC0C0),
        "Core 0 should write 0xC0C0 marker\n  {}",
        sys.debug_summary()
    );

    // Core 1 marker
    assert_eq!(
        sys.bus.sram().read32(0x20010004),
        Some(0xC1C1),
        "Core 1 should write 0xC1C1 marker\n  {}",
        sys.debug_summary()
    );

    // Core 0 popped the ROM's echo of ENTRY (core1_main | Thumb bit).
    let echo = sys.bus.sram().read32(0x20010008).unwrap();
    assert_eq!(echo & 1, 1, "ENTRY echo {echo:#x} keeps the Thumb bit");
    assert!(
        (0x2000_0000..0x2004_2000).contains(&echo),
        "ENTRY echo {echo:#x} is the SRAM entry point"
    );
    assert_eq!(
        sys.periph.sio.read(0, 0x050) & 0b1001,
        0,
        "core0 RX FIFO empty and no ROE"
    );
}

// === Dual-core edge case tests ===

/// FIFO WR wakes a WFE-sleeping core.
/// Core 1 executes WFE → sleeps. Core 0 pushes FIFO → Core 1 wakes and reads the value.
#[test]
fn fifo_wr_wakes_wfe_sleeping_core() {
    let mut sys = Rp2040System::new();

    // Core 0: NOP loop (we'll manually push FIFO from test)
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes()); // B .
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: WFE, then LDR R0 from FIFO_RD, then store to marker, then B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x6870, // LDR R0, [R6, #4]  (R6+4 = FIFO_RD at 0xD0000058)
        // Store R0 to marker at 0x20010004
        0x6010, // STR R0, [R2, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    // Set Core 1 registers after launch (launch resets CPU state)
    sys.core1.cpu.r[6] = 0xD0000054; // FIFO_WR base
    sys.core1.cpu.r[2] = 0x20010004; // marker address

    // Step 1: Core 1 executes WFE → goes to sleep (no event pending)
    sys.step_one();
    assert!(
        sys.is_wfe_sleeping(1),
        "Core 1 should be WFE-sleeping after executing WFE"
    );

    // Core 0 pushes value to FIFO (Core 0 → Core 1)
    sys.write_sio_core(0, 0x054, 0xBEEF);
    // Step: FIFO event signals Core 1, wakes it, then step_cpu(1) runs
    sys.step_one();

    // Core 1 should be awake now
    assert!(
        !sys.is_wfe_sleeping(1),
        "Core 1 should wake up after FIFO push"
    );

    // Step more to let Core 1 execute: WFE (re-executes, event consumed → continues),
    // LDR from FIFO_RD, STR to marker
    step_n(&mut sys, 5);

    assert_eq!(
        sys.bus.sram().read32(0x20010004),
        Some(0xBEEF),
        "Core 1 should read FIFO value after waking from WFE"
    );
}

/// After Core 1 is launched, FIFO writes work normally (no boot protocol interference).
#[test]
fn fifo_works_after_boot() {
    let mut sys = Rp2040System::new();
    sys.periph.sio.fifo.drain_rx(0); // Consume the ROM power-on ready zero.

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: infinite loop
    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0xE7FEu16.to_le_bytes());
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Step once to confirm both running
    sys.step_one();

    // Core 0 pushes to FIFO (should NOT trigger boot protocol since core1 is running)
    sys.write_sio_core(0, 0x054, 0xCAFE);
    sys.step_one();

    // Core 1 should be able to read the value from FIFO
    let val = sys.periph.sio.read(1, 0x058); // FIFO_RD
    assert_eq!(val, 0xCAFE, "FIFO should work normally after boot");

    // Reverse direction: Core 1 pushes, Core 0 reads
    sys.write_sio_core(1, 0x054, 0xDEAD);
    sys.step_one();
    let val = sys.periph.sio.read(0, 0x058);
    assert_eq!(
        val, 0xDEAD,
        "FIFO Core1→Core0 should work normally after boot"
    );
}

/// Both cores write FIFO in the same tick (cross-push).
/// Core 0 pushes to Core 1 and Core 1 pushes to Core 0 in the same step_one.
#[test]
fn fifo_cross_push_same_tick() {
    let mut sys = Rp2040System::new();
    sys.periph.sio.fifo.drain_rx(0); // Consume the ROM power-on ready zero.

    // Core 0 code: STR R0, [R6, #0] (push to FIFO_WR); then B .
    // R0 = 0xAAAA, R6 = 0xD0000054
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6030, // STR R0, [R6, #0]  — push to FIFO_WR
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAAAA;
    sys.core0.cpu.r[6] = 0xD0000054;

    // Core 1 code: STR R0, [R6, #0] (push to FIFO_WR); then B .
    // R0 = 0xBBBB, R6 = 0xD0000054
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6030, // STR R0, [R6, #0]  — push to FIFO_WR
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[0] = 0xBBBB;
    sys.core1.cpu.r[6] = 0xD0000054;

    // One step: Core 0 pushes 0xAAAA to Core 1, Core 1 pushes 0xBBBB to Core 0
    sys.step_one();

    // Both values should be readable from the respective FIFO_RD
    let core0_received = sys.periph.sio.read(0, 0x058); // Core 0 reads from 1→0 FIFO
    let core1_received = sys.periph.sio.read(1, 0x058); // Core 1 reads from 0→1 FIFO

    assert_eq!(
        core0_received, 0xBBBB,
        "Core 0 should receive 0xBBBB from Core 1"
    );
    assert_eq!(
        core1_received, 0xAAAA,
        "Core 1 should receive 0xAAAA from Core 0"
    );

    // Verify event registers were set by FIFO push (SEV-like signal)
    // Core 0's event_register should be set by Core 1's FIFO push
    assert!(
        sys.event_register(0),
        "Core 0 event register should be set after receiving FIFO push from Core 1"
    );
    // Core 1's event_register should be set by Core 0's FIFO push
    assert!(
        sys.event_register(1),
        "Core 1 event register should be set after receiving FIFO push from Core 0"
    );
}

/// Code write by one core invalidates BOTH decode caches.
/// Core 0 uses STRH to write a 16-bit instruction at Core 1's code address.
#[test]
fn decode_cache_invalidated_on_cross_core_write() {
    let mut sys = Rp2040System::new();

    // Core 1: MOVS R5, #1; B .-2
    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0x2501u16.to_le_bytes()); // MOVS R5, #1
    sys.bus
        .sram_mut()
        .load(core1_base + 2, &0xE7FDu16.to_le_bytes()); // B .-2

    // Core 0: STRH R0, [R1, #0]; B .
    // R0 = 0x2563 (MOVS R5, #99), R1 = core1_base
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x800A, // STRH R2, [R1, #0]  — halfword store, preserves adjacent bytes
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[2] = 0x2563; // MOVS R5, #99
    sys.core0.cpu.r[1] = core1_base;
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Step 1: Core 0 writes MOVS R5, #99 (STRH, 16-bit) to core1_base.
    //         Core 1 fetches from core1_base — decode cache was invalidated
    //         by Core 0's write, so Core 1 sees the NEW instruction.
    sys.step_one();
    assert_eq!(
        sys.core1.cpu.r[5], 99,
        "Core 1 should see new instruction (Core 0 STRH first in same tick)"
    );

    // Step 2: Core 0 B .; Core 1 B .-2 (back to core1_base)
    sys.step_one();

    // Step 3: Core 0 B .; Core 1 re-executes MOVS R5, #99 (cache invalidated again? No,
    //         no new write happened. But the value is still 0x2563 in memory.)
    sys.step_one();
    assert_eq!(
        sys.core1.cpu.r[5], 99,
        "Core 1 should still execute patched instruction"
    );
}

/// Same IRQ line pending on both NVICs — each core handles independently.
#[test]
fn irq_pending_on_both_nvics() {
    let mut sys = Rp2040System::new();

    // Set up both cores with simple code and IRQ handlers
    // Core 0: B . at base, IRQ handler writes R5 = 0xC0
    let core0_base = 0x20000000u32;
    let core0_handler = core0_base + 0x100;

    // Vector table for Core 0 at SRAM base
    // word 0: SP, word 1: reset, words 2-15: exceptions, word 16+: IRQ handlers
    // IRQ0 handler is at vector offset 16+0 = word 16 = byte offset 0x40
    sys.bus
        .sram_mut()
        .load(core0_base, &0x20042000u32.to_le_bytes()); // SP
    sys.bus
        .sram_mut()
        .load(core0_base + 4, &(core0_base + 0x80 + 1).to_le_bytes()); // Reset (main code)
    sys.bus
        .sram_mut()
        .load(core0_base + 0x40, &(core0_handler + 1).to_le_bytes()); // IRQ0 handler

    // Main code for Core 0 at +0x80: B .
    sys.bus
        .sram_mut()
        .load(core0_base + 0x80, &0xE7FEu16.to_le_bytes());

    // IRQ handler for Core 0: MOVS R5, #0xC0; BX LR
    sys.bus
        .sram_mut()
        .load(core0_handler, &0x25C0u16.to_le_bytes()); // MOVS R5, #0xC0
    // BX LR = 0x4770
    sys.bus
        .sram_mut()
        .load(core0_handler + 2, &0x4770u16.to_le_bytes());

    sys.core0.cpu.pc = core0_base + 0x80;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, core0_base); // VTOR

    // Enable IRQ 0 on NVIC0
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // Core 1: similar setup
    let core1_base = 0x20002000u32;
    let core1_handler = core1_base + 0x100;

    sys.bus
        .sram_mut()
        .load(core1_base, &0x20041000u32.to_le_bytes()); // SP
    sys.bus
        .sram_mut()
        .load(core1_base + 4, &(core1_base + 0x80 + 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(core1_base + 0x40, &(core1_handler + 1).to_le_bytes()); // IRQ0 handler

    // Main code for Core 1 at +0x80: B .
    sys.bus
        .sram_mut()
        .load(core1_base + 0x80, &0xE7FEu16.to_le_bytes());

    // IRQ handler for Core 1: MOVS R5, #0xC1; BX LR
    sys.bus
        .sram_mut()
        .load(core1_handler, &0x25C1u16.to_le_bytes()); // MOVS R5, #0xC1
    sys.bus
        .sram_mut()
        .load(core1_handler + 2, &0x4770u16.to_le_bytes());

    sys.launch_core1(core1_base + 0x80, 0x20041000, core1_base);

    // Enable IRQ 0 on NVIC1
    sys.core1.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // Pend IRQ 0 on BOTH NVICs
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // ISPR: pend IRQ 0
    sys.core1.scs.nvic.write_reg(0xE000E200, 1);

    // Run enough steps for both cores to enter and return from IRQ handler
    step_n(&mut sys, 20);

    // Both cores should have executed their IRQ handler
    assert_eq!(
        sys.core0.cpu.r[5], 0xC0,
        "Core 0 should have executed its IRQ 0 handler"
    );
    assert_eq!(
        sys.core1.cpu.r[5], 0xC1,
        "Core 1 should have executed its IRQ 0 handler"
    );
}

/// WFE with event already pending consumes the event and continues (no sleep).
#[test]
fn wfe_with_pending_event_continues() {
    let mut sys = Rp2040System::new();

    // Core 0: SEV then WFE then MOVS R5, #42 then B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF40, // SEV
        0xBF20, // WFE
        0x252A, // MOVS R5, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Step 1: SEV → sets event registers for both cores
    sys.step_one();
    assert!(
        sys.event_register(0),
        "event register should be set after SEV"
    );

    // Step 2: WFE → event is pending, so consume it and continue (no sleep)
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "should NOT sleep because event was pending"
    );
    assert!(
        !sys.event_register(0),
        "event register should be consumed by WFE"
    );

    // Step 3: MOVS R5, #42
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.r[5], 42,
        "should continue execution after WFE"
    );
}

/// WFE without pending event enters sleep; SEV from other core wakes it.
#[test]
fn wfe_sleep_then_sev_wake() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Core 0: WFE; MOVS R5, #42; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF20, // WFE
        0x252A, // MOVS R5, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: NOP; NOP; SEV; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF00, // NOP
        0xBF00, // NOP
        0xBF40, // SEV
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.clear_event();

    // Step 1: Core 0 executes WFE → sleeps; Core 1 executes NOP
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "Core 0 should be sleeping");
    assert_eq!(sys.core0.cpu.r[5], 0, "Core 0 R5 still 0");

    // Step 2: Core 0 skipped (sleeping); Core 1 executes NOP
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "Core 0 still sleeping");

    // Step 3: Core 0 skipped; Core 1 executes SEV → wakes Core 0
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "Core 0 should wake after Core 1's SEV"
    );

    // Step 4: Core 0 re-executes WFE (event pending → consumes, continues)
    sys.step_one();
    assert!(!sys.is_wfe_sleeping(0));

    // Step 5: Core 0 executes MOVS R5, #42
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[5], 42, "Core 0 should execute after waking");
}

/// Spinlock contention: Core 0 acquires lock, Core 1 fails to acquire in same tick.
/// After Core 0 releases, Core 1 can acquire.
#[test]
fn spinlock_contention_across_cores() {
    let mut sys = Rp2040System::new();

    // Core 0: read SPINLOCK0 (acquire); B .
    // LDR R0, [R6, #0] where R6 = 0xD0000100 (SPINLOCK0)
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6830, // LDR R0, [R6, #0]  — acquire SPINLOCK0
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[6] = 0xD0000100; // SPINLOCK0

    // Core 1: read SPINLOCK0 (try acquire); store R0 to marker; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6830, // LDR R0, [R6, #0]  — try acquire SPINLOCK0
        0x6008, // STR R0, [R1, #0]  — store result to marker
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[6] = 0xD0000100;
    sys.core1.cpu.r[1] = 0x20010000; // marker address

    // Step 1: Core 0 acquires SPINLOCK0 (R0 != 0); Core 1 tries to acquire (R0 == 0)
    sys.step_one();

    assert_ne!(
        sys.core0.cpu.r[0], 0,
        "Core 0 should successfully acquire spinlock"
    );
    assert_eq!(
        sys.core1.cpu.r[0], 0,
        "Core 1 should fail to acquire (lock held by Core 0)"
    );
}

/// FIFO overflow does NOT trigger event on receiving core.
#[test]
fn fifo_overflow_does_not_trigger_event() {
    let mut sys = Rp2040System::new();

    // Core 0/1 just loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0xE7FEu16.to_le_bytes());
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Fill FIFO (8 entries on RP2040)
    for i in 0..8 {
        let _ = sys.periph.sio.write(0, 0x054, i);
    }

    // Put Core 1 into WFE sleep by executing a WFE instruction
    // Place WFE (0xBF20) at Core 1's PC
    let wfe_addr = 0x20002000u32;
    sys.bus.sram_mut().load(wfe_addr, &0xBF20u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(wfe_addr + 2, &0xE7FEu16.to_le_bytes()); // B . (loop after wake)
    sys.core1.cpu.pc = wfe_addr;
    // Clear any pending event so WFE actually sleeps
    sys.step_one(); // Core 0 loops, Core 1 executes WFE → sleeps
    assert!(
        sys.is_wfe_sleeping(1),
        "Core 1 should be WFE sleeping after WFE instruction"
    );

    // 9th push: overflow, should NOT trigger event
    let effect = sys.periph.sio.write(0, 0x054, 999);
    assert_eq!(
        effect,
        essiun_rp2040::sio::SioWriteEffect::None,
        "FIFO overflow should NOT trigger event"
    );

    // WOF should be set
    assert_eq!(
        sys.periph.sio.read(0, 0x050) & 4,
        4,
        "WOF should be set after overflow"
    );
}

/// Core 1 error halts the entire system (design choice).
#[test]
fn core1_error_halts_system() {
    let mut sys = Rp2040System::new();

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: LDR from unmapped address → BusError
    // LDR R0, [R1, #0] where R1 = 0x30000000 (unmapped region)
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6808, // LDR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[1] = 0x30000000; // unmapped address

    // Step: Core 0 executes fine, Core 1 hits BusError → system halts
    sys.step_one();

    assert!(sys.is_halted(), "System should halt when Core 1 errors");
    let reason = sys.halt_reason().unwrap_or_default();
    assert!(
        reason.contains("core 1") || reason.contains("Core 1"),
        "Halt reason should mention core 1: {}",
        reason
    );
}

/// Decode cache: Core 1 executes instruction (cached), Core 0 overwrites it,
/// Core 1 must see the new instruction on next execution.
#[test]
fn decode_cache_stale_after_cross_core_write() {
    let mut sys = Rp2040System::new();

    // Core 1: MOVS R5, #1; B .-2
    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0x2501u16.to_le_bytes()); // MOVS R5, #1
    sys.bus
        .sram_mut()
        .load(core1_base + 2, &0xE7FDu16.to_le_bytes()); // B .-2

    // Core 0: first NOP (to let Core 1 cache), then STRH R2, [R1, #0]; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF00, // NOP (tick 1: let Core 1 execute and cache)
        0x800A, // STRH R2, [R1, #0] (tick 2: overwrite Core 1's code)
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[2] = 0x2563; // MOVS R5, #99
    sys.core0.cpu.r[1] = core1_base;
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Step 1: Core 0 NOP; Core 1 MOVS R5, #1 (cached)
    sys.step_one();
    assert_eq!(
        sys.core1.cpu.r[5], 1,
        "Core 1 executes original MOVS R5, #1"
    );

    // Step 2: Core 0 STRH → overwrites core1_base with MOVS R5, #99;
    //         Core 1 B .-2 (loops back)
    sys.step_one();

    // Step 3: Core 0 B .; Core 1 re-fetches core1_base
    //         Cache was invalidated by Core 0's write → Core 1 sees new instruction
    sys.step_one();
    assert_eq!(
        sys.core1.cpu.r[5], 99,
        "Core 1 should see new instruction after cache invalidation"
    );
}

/// FIFO overflow recovery: after overflow+WOF, draining restores normal operation.
#[test]
fn fifo_overflow_then_recovery() {
    let mut sys = Rp2040System::new();

    // Fill Core 1's RX FIFO (8 entries on RP2040) via Core 0 writes
    for i in 0u32..8 {
        let _ = sys.periph.sio.write(0, 0x054, 100 + i);
    }

    // 9th push: overflow
    let _ = sys.periph.sio.write(0, 0x054, 999);
    let st = sys.periph.sio.read(0, 0x050);
    assert_eq!(st & 4, 4, "WOF should be set after overflow");

    // Core 1 drains all 8 values
    for i in 0u32..8 {
        let val = sys.periph.sio.read(1, 0x058);
        assert_eq!(val, 100 + i, "FIFO should preserve order");
    }

    // Overflow value (999) was lost — FIFO is empty now
    let st_after = sys.periph.sio.read(1, 0x050);
    assert_eq!(st_after & 1, 0, "FIFO should be empty (VLD=0)");

    // Now push should work normally again
    let _ = sys.periph.sio.write(0, 0x054, 42);
    let val = sys.periph.sio.read(1, 0x058);
    assert_eq!(val, 42, "FIFO should work normally after recovery");
}

/// Double SEV: multiple SEVs don't consume event register twice.
#[test]
fn double_sev_does_not_double_consume() {
    let mut sys = Rp2040System::new();

    // Core 0: SEV; SEV; WFE; MOVS R0, #42; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF40, // SEV
        0xBF40, // SEV
        0xBF20, // WFE — event register is set, so it should consume and continue
        0x202A, // MOVS R0, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Step 1: SEV → sets event_register[0] and [1]
    sys.step_one();
    assert!(sys.event_register(0), "event_register[0] should be set");

    // Step 2: SEV again → event_register still set (idempotent)
    sys.step_one();
    assert!(
        sys.event_register(0),
        "event_register[0] still set after double SEV"
    );

    // Step 3: WFE → consumes event, continues execution
    sys.step_one();
    assert!(!sys.event_register(0), "event consumed by WFE");
    assert!(!sys.is_wfe_sleeping(0), "should NOT be sleeping");

    // Step 4: MOVS R0, #42 — proves WFE didn't sleep
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.r[0], 42,
        "Core 0 should have continued past WFE"
    );
}

/// Boot protocol: incomplete sequence followed by valid retry launches Core 1.
#[test]
fn boot_protocol_incomplete_then_retry() {
    let mut sys = Rp2040System::new();
    sys.periph.sio.fifo.drain_rx(0); // Consume the ROM power-on ready zero.

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1 code: MOVS R7, #77; B .
    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0x274Du16.to_le_bytes()); // MOVS R7, #77
    sys.bus
        .sram_mut()
        .load(core1_base + 2, &0xE7FEu16.to_le_bytes()); // B .

    // Send broken boot sequence: 0, then 99 where the ROM waits for the 1.
    // The ROM restarts its handshake loop, which answers 0 (so the SDK sees
    // reply != cmd and restarts from its first 0).
    sys.write_sio_core(0, 0x054, 0);
    sys.step_one();
    assert_eq!(sys.periph.sio.read(0, 0x058), 0, "echo of 0");

    sys.write_sio_core(0, 0x054, 99);
    sys.step_one();
    assert_eq!(sys.periph.sio.read(0, 0x058), 0, "restart reply to 99");

    assert!(
        !sys.core1.is_running(),
        "Core 1 should NOT be running after failed sequence"
    );
    assert_eq!(sys.periph.sio.read(0, 0x050) & 1, 0, "one reply per word");

    // Now send complete valid sequence
    let entry = core1_base | 1; // Thumb bit
    let boot_seq = [0u32, 0, 1, 0x20000000, 0x20041000, entry];
    for &val in &boot_seq {
        sys.write_sio_core(0, 0x054, val);
        sys.step_one();
    }

    assert!(
        sys.core1.is_running(),
        "Core 1 should be running after retry"
    );

    // Step and verify Core 1 executes
    sys.step_one();
    assert_eq!(sys.core1.cpu.r[7], 77, "Core 1 should execute MOVS R7, #77");
}

/// ARMv6-M B1.5.2: WFE-sleeping core must wake when an IRQ becomes pending.
/// Without the fix, exception_entry pushes a frame but the core stays sleeping
/// and never executes the handler.
#[test]
fn wfe_sleeping_core_wakes_on_irq() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Set up vector table in SRAM for Core 0
    let vtor = 0x20010000u32;
    // IRQ0 handler vector at VTOR + 0x40 (exception 16)
    let handler_addr = 0x20020001u32; // Thumb bit set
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

    // Main code: WFE; MOVS R6, #42; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Configure NVIC: set VTOR and enable IRQ 0
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // Step 1: Execute WFE → no event pending, core goes to sleep
    sys.step_one();
    assert!(
        sys.is_wfe_sleeping(0),
        "Core 0 should be WFE-sleeping after WFE with no pending event"
    );

    // Pend IRQ 0 on NVIC
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // ISPR: pend IRQ 0

    // Step 2: check_pending_irqs should wake the sleeping core and enter handler
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "Core 0 should wake up when IRQ becomes pending"
    );

    // The core should now be in Handler mode (entered IRQ handler)
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Handler,
        "Core 0 should be in Handler mode after IRQ entry"
    );

    // Run a few more steps to let the handler execute
    step_n(&mut sys, 5);

    // Handler should have set R5 = 99
    assert_eq!(
        sys.core0.cpu.r[5], 99,
        "IRQ handler should have executed and set R5=99"
    );
}

/// ARMv6-M B1.5.2: WFE-sleeping core wakes on pending IRQ even with PRIMASK=1.
/// PRIMASK blocks exception entry but not WFE wake-up. Core resumes from WFE+2.
#[test]
fn wfe_primask_wakes_without_exception_entry() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Main code: NOP; WFE; MOVS R6, #42; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF00, // NOP
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Configure NVIC: enable IRQ 0 (no VTOR/handler needed — we won't enter handler)
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // Step 1: NOP
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.pc,
        main_base + 2,
        "PC should advance past NOP"
    );

    // Step 2: WFE → sleep (no event pending)
    sys.step_one();
    assert!(
        sys.is_wfe_sleeping(0),
        "Core 0 should be WFE-sleeping after WFE"
    );

    // Set PRIMASK=1 (blocks exception entry)
    sys.core0.cpu.primask = true;

    // Pend IRQ 0
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // ISPR: pend IRQ 0

    // Step 3: should wake from WFE but NOT enter handler (PRIMASK=1)
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "Core 0 should wake even with PRIMASK=1"
    );
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Thread,
        "Should stay in Thread mode (PRIMASK blocks exception entry)"
    );

    // Run a few more steps — MOVS R6, #42 should execute
    step_n(&mut sys, 3);
    assert_eq!(
        sys.core0.cpu.r[6], 42,
        "WFE+2 instruction (MOVS R6, #42) should have executed"
    );
}

/// Core 1 WFE-sleeping wakes on pending IRQ (tests core_id=1 code path).
#[test]
fn wfe_sleeping_core1_wakes_on_irq() {
    let mut sys = Rp2040System::new();

    // Core 0: B . (spin forever)
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]);
    sys.core0.cpu.pc = 0x20000000;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1: WFE; MOVS R7, #55; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x2737, // MOVS R7, #55
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Set up vector table for Core 1
    let vtor1 = 0x20010000u32;
    let handler1_addr = 0x20020001u32; // Thumb bit
    sys.bus
        .sram_mut()
        .load(vtor1 + 0x40, &handler1_addr.to_le_bytes()); // IRQ0 vector

    // Handler: MOVS R5, #88; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2558u16.to_le_bytes()); // MOVS R5, #88
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Launch Core 1
    sys.launch_core1(core1_base, 0x20041000, vtor1);
    sys.core1.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0

    // Step: Core 1 executes WFE → sleep
    sys.step_one();
    assert!(sys.is_wfe_sleeping(1), "Core 1 should be WFE-sleeping");

    // Pend IRQ 0 on Core 1's NVIC
    sys.core1.scs.nvic.write_reg(0xE000E200, 1); // ISPR: pend IRQ 0

    // Step: Core 1 should wake and enter handler
    sys.step_one();
    assert!(!sys.is_wfe_sleeping(1), "Core 1 should wake on pending IRQ");
    assert_eq!(
        sys.core1.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Handler,
        "Core 1 should be in Handler mode"
    );

    // Run handler
    step_n(&mut sys, 5);
    assert_eq!(
        sys.core1.cpu.r[5], 88,
        "Core 1 IRQ handler should have set R5=88"
    );
}

/// WFE → IRQ handler → exception return → advances past WFE to next instruction.
/// ARMv6-M B1-226: ReturnAddress() for IRQ = "Address of Next Instruction to be executed".
/// WFE completed before sleep, so stacked PC = WFE+2. Exception return resumes at WFE+2.
#[test]
fn wfe_irq_handler_then_continues_past_wfe() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Vector table for Core 0
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32; // Thumb bit
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes()); // IRQ0 vector

    // Handler: MOVS R5, #99; BX LR (EXC_RETURN)
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2563u16.to_le_bytes()); // MOVS R5, #99
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Main code: WFE; MOVS R6, #42; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Phase 1: WFE → sleep
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "should sleep on WFE");

    // Phase 2: IRQ pending → wake + handler entry
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // pend IRQ 0
    sys.step_one(); // check_pending_irqs wakes core, enters handler
    assert!(!sys.is_wfe_sleeping(0));

    // Phase 3: Run handler (MOVS R5, #99; BX LR) and exception return
    // ARMv6-M: stacked PC = WFE+2 (next instruction), so exception return
    // resumes at MOVS R6, #42, NOT back at WFE.
    step_n(&mut sys, 10);
    assert_eq!(sys.core0.cpu.r[5], 99, "handler should have set R5=99");

    // Phase 4: After exception return, PC = WFE+2 (MOVS R6, #42), NOT WFE
    assert!(
        !sys.is_wfe_sleeping(0),
        "should NOT re-sleep — exception return goes to WFE+2"
    );
    assert_eq!(
        sys.core0.cpu.r[6], 42,
        "MOVS R6, #42 should have executed after exception return"
    );
}

/// ARMv6-M B1-226: ExceptionTaken() calls SetEventRegister().
/// After exception return, a subsequent WFE should pass through immediately
/// because the event register was set by both exception entry and return.
#[test]
fn exception_entry_and_return_set_event_register() {
    let mut sys = Rp2040System::new();

    // Vector table
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes()); // IRQ0 vector

    // Handler: BX LR (just return immediately)
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x4770u16.to_le_bytes()); // BX LR

    // Main code: NOP; WFE; MOVS R6, #55; B .
    // The NOP is the instruction interrupted by IRQ. After exception return,
    // PC = NOP+2 = WFE. WFE should pass through (event set by exception return).
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF00, // NOP (will be interrupted)
        0xBF20, // WFE (should pass through because event_register is set)
        0x2637, // MOVS R6, #55
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Step 1: Execute NOP
    sys.step_one();
    assert_eq!(sys.core0.cpu.pc, main_base + 2, "PC should be at WFE");

    // Pend IRQ 0 — will be picked up by check_pending_irqs
    sys.core0.scs.nvic.write_reg(0xE000E200, 1);

    // Step 2: check_pending_irqs enters handler (core is NOT WFE-sleeping, just has pending IRQ)
    // Exception entry should set event_register (ARMv6-M B1-226 ExceptionTaken)
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Handler,
        "should enter Handler mode"
    );

    // Step 3: Handler executes BX LR → exception return
    // Exception return should also set event_register (ARMv6-M B1-230)
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Thread,
        "should return to Thread mode"
    );
    // Event register should be set (by exception return)
    assert!(
        sys.event_register(0),
        "event_register should be set after exception return (ARMv6-M B1-230)"
    );

    // Step 4: WFE executes — should pass through immediately (event consumed)
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "WFE should pass through because event_register was set"
    );

    // Step 5: MOVS R6, #55 executes
    step_n(&mut sys, 2);
    assert_eq!(
        sys.core0.cpu.r[6], 55,
        "MOVS R6, #55 should execute after WFE pass-through"
    );
}

/// ARMv6-M B1-226: ExceptionTaken() calls SetEventRegister().
/// A WFE inside an IRQ handler should pass through immediately because
/// exception entry already set the event register.
#[test]
fn wfe_in_handler_passes_through_due_to_exception_entry_event() {
    let mut sys = Rp2040System::new();

    // Vector table
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes()); // IRQ0 vector

    // Handler: WFE; MOVS R5, #66; BX LR
    // The WFE should pass through (event_register set by ExceptionTaken)
    let handler_code: &[u16] = &[
        0xBF20, // WFE
        0x2542, // MOVS R5, #66
        0x4770, // BX LR
    ];
    for (i, &hw) in handler_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(0x20020000 + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Main code: NOP; B .
    load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);
    sys.core0.cpu.pc = 0x20000000;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Step 1: Execute NOP
    sys.step_one();

    // Pend IRQ 0
    sys.core0.scs.nvic.write_reg(0xE000E200, 1);

    // Step 2: exception entry → handler starts
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Handler,
        "should be in Handler mode"
    );

    // Step 3: Handler executes WFE — should pass through (event_register set by ExceptionTaken)
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "WFE in handler should pass through (event set by ExceptionTaken)"
    );

    // Step 4-5: MOVS R5, #66; BX LR
    step_n(&mut sys, 5);
    assert_eq!(
        sys.core0.cpu.r[5], 66,
        "handler should complete: MOVS R5, #66"
    );
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Thread,
        "should return to Thread mode"
    );
}

/// WFE sleep → IRQ wake (PRIMASK=0) → exception entry → handler → exception return
/// → PC advances past WFE to the next instruction (WFE+2).
/// ARMv6-M: WFE completes before sleep; return address = next instruction after WFE.
#[test]
fn wfe_irq_wake_exception_return_advances_past_wfe() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Vector table
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32; // Thumb bit
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes()); // IRQ0 vector

    // Handler: MOVS R5, #77; BX LR (EXC_RETURN)
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x254Du16.to_le_bytes()); // MOVS R5, #77
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Main code: WFE; MOVS R6, #33; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF20, // WFE
        0x2621, // MOVS R6, #33
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Step 1: WFE → sleep (no event pending)
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "should sleep on WFE");

    // Step 2: Pend IRQ → wake + exception entry
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // pend IRQ 0
    sys.step_one();
    assert!(!sys.is_wfe_sleeping(0), "should wake");
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Handler,
        "should enter Handler mode"
    );

    // Step 3: Run handler and return
    step_n(&mut sys, 10);
    assert_eq!(sys.core0.cpu.r[5], 77, "handler should set R5=77");

    // After exception return: PC should be at WFE+2 (MOVS R6, #33), NOT back at WFE
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Thread,
        "should return to Thread mode"
    );
    // MOVS R6, #33 should have executed (or be about to execute)
    // Run a few more steps to ensure it executes
    step_n(&mut sys, 3);
    assert_eq!(
        sys.core0.cpu.r[6], 33,
        "after exception return from WFE wake, PC should advance past WFE to MOVS R6, #33"
    );
    // Core should NOT be WFE-sleeping (it advanced past WFE)
    assert!(
        !sys.is_wfe_sleeping(0),
        "should NOT re-enter WFE sleep after exception return"
    );
}

/// PRIMASK=1 wake from WFE, then PRIMASK=0 allows deferred exception entry.
/// After WFE wake with PRIMASK=1, the pending IRQ stays pending.
/// When PRIMASK is cleared (CPSIE I), the next check_pending_irqs enters the handler.
#[test]
fn wfe_primask_wake_then_cpsie_enters_handler() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Vector table
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32;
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

    // Main: WFE; CPSIE I; MOVS R6, #42; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF20, // WFE
        0xB662, // CPSIE I (clear PRIMASK)
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Phase 1: WFE → sleep
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0));

    // Phase 2: Set PRIMASK=1, pend IRQ, step → wake but no exception entry
    sys.core0.cpu.primask = true;
    sys.core0.scs.nvic.write_reg(0xE000E200, 1);
    sys.step_one();
    assert!(!sys.is_wfe_sleeping(0), "should wake with PRIMASK=1");
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::ExecMode::Thread,
        "should stay in Thread mode"
    );

    // Phase 3: Execute CPSIE I (clears PRIMASK)
    sys.step_one(); // CPSIE I
    assert!(
        !sys.core0.cpu.primask,
        "PRIMASK should be cleared by CPSIE I"
    );

    // Phase 4: Next step_one() → check_pending_irqs sees pending IRQ with PRIMASK=0
    // → exception entry into handler
    step_n(&mut sys, 10);
    assert_eq!(
        sys.core0.cpu.r[5], 77,
        "handler should execute after PRIMASK cleared"
    );
}

/// Integration test: Timer alarm fires while core is WFE-sleeping.
/// Tests the full path: timer.step → settle_timer_irqs → set_pending → check_pending_irqs → wake.
#[test]
fn timer_irq_wakes_wfe_sleeping_core() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Vector table
    let vtor = 0x20010000u32;
    let handler_addr = 0x20020001u32;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Handler: MOVS R5, #66; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2542u16.to_le_bytes()); // MOVS R5, #66
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Main: WFE; MOVS R6, #42; B .
    let main_base = 0x20000000u32;
    let main_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in main_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(main_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = main_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Configure Timer: alarm0 fires at 2us (= 250 ticks at 125MHz)
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0
    sys.periph.timer.write(sys.current_tick, 0x10, 2); // ALARM0 = 2us

    // Step 1: WFE → sleep
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "should WFE sleep");

    // Run until timer fires (1us = 125 ticks at 125MHz SYS_CLK)
    // Core is sleeping so step_cpu is skipped, but timer still advances
    sys.run_until(Tick(500));

    // Timer alarm should have fired and woken the core via IRQ
    assert!(!sys.is_wfe_sleeping(0), "timer IRQ should have woken core");
    assert_eq!(
        sys.core0.cpu.r[5], 66,
        "timer IRQ handler should have set R5=66"
    );
}

/// Boot protocol echo pushes set Core 0's event register, so WFE-based SDK
/// code (e.g., multicore_launch_core1) can wake up to read the echo.
///
/// Flow: Core 0 pushes boot value (during step_cpu) → boot protocol echoes
/// → Core 0's event register is set → next WFE consumes the event.
/// NOTE: FIFO event is processed inside step_cpu when SIO FIFO_WR occurs
/// through the system bus during instruction execution.
#[test]
fn fifo_wr_echo_sets_core0_event() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1]; WFE; MOVS R6, #42; B .
    // STR writes to FIFO_WR (0xD0000054), which triggers boot protocol echo
    // and sets Core 0's event register.
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0; // value to push to FIFO (boot protocol first word)
    sys.core0.cpu.r[1] = 0xD0000054; // FIFO_WR address

    // Step 1: Core 0 executes STR → FIFO_WR, boot protocol echo processes:
    // boot protocol echoes 0 → push_rx(0, 0) → signal_event(core0)
    sys.step_one();
    assert!(
        sys.core0.event_register(),
        "Boot echo should set Core 0's event register"
    );

    // Step 2: Core 0 executes WFE → event_register is set → consume, continue
    sys.step_one();
    assert!(
        !sys.is_wfe_sleeping(0),
        "WFE should consume event and continue (not sleep)"
    );

    // Step 3: Core 0 executes MOVS R6, #42
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.r[6], 42,
        "Core 0 should execute MOVS R6, #42 after WFE consumed event"
    );
}

/// Both cores WFE-sleeping simultaneously; timer IRQ wakes both via NVIC.
/// This tests the realistic scenario where all cores are idle and a shared
/// peripheral interrupt wakes them up.
#[test]
fn wfe_both_cores_sleeping_timer_wakes_both() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Core 0 vector table + handler
    let vtor0 = 0x20010000u32;
    let handler0_addr = 0x20020001u32;
    sys.bus
        .sram_mut()
        .load(vtor0 + 0x40, &handler0_addr.to_le_bytes());
    // Handler0: MOVS R5, #99; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2563u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes());

    // Core 0 main: WFE; MOVS R6, #42; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor0);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Core 1 vector table + handler
    let vtor1 = 0x20014000u32;
    let handler1_addr = 0x20024001u32;
    sys.bus
        .sram_mut()
        .load(vtor1 + 0x40, &handler1_addr.to_le_bytes());
    // Handler1: MOVS R5, #77; BX LR
    sys.bus
        .sram_mut()
        .load(0x20024000, &0x254Du16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x20024002, &0x4770u16.to_le_bytes());

    // Core 1 main: WFE; MOVS R7, #55; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x2737, // MOVS R7, #55
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, vtor1);
    sys.core1.clear_event();
    sys.core1.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Step 1: Both cores execute WFE → both sleeping
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "Core 0 should be sleeping");
    assert!(sys.is_wfe_sleeping(1), "Core 1 should be sleeping");

    // Configure Timer: alarm0 fires at 2us (= 250 ticks at 125MHz)
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0
    sys.periph.timer.write(sys.current_tick, 0x10, 2); // ALARM0 = 2us

    // Run until timer fires — both cores should wake via shared timer IRQ
    sys.run_until(Tick(500));

    assert!(!sys.is_wfe_sleeping(0), "Core 0 should be awake");
    assert!(!sys.is_wfe_sleeping(1), "Core 1 should be awake");
    assert_eq!(
        sys.core0.cpu.r[5], 99,
        "Core 0 IRQ handler should have set R5=99"
    );
    assert_eq!(
        sys.core1.cpu.r[5], 77,
        "Core 1 IRQ handler should have set R5=77"
    );
}

/// Timer IRQ wakes WFE-sleeping Core 1 (mirrors timer_irq_wakes_wfe_sleeping_core
/// but for Core 1 code path).
#[test]
fn timer_irq_wakes_wfe_sleeping_core1() {
    let mut sys = Rp2040System::new();

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes()); // B .
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Core 1 vector table + IRQ handler
    let vtor1 = 0x20010000u32;
    let handler_addr = 0x20020001u32; // Thumb bit set
    // IRQ0 = exception 16 → vector at VTOR + 0x40
    sys.bus
        .sram_mut()
        .load(vtor1 + 0x40, &handler_addr.to_le_bytes());

    // Handler: MOVS R5, #77; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x254Du16.to_le_bytes()); // MOVS R5, #77
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes()); // BX LR

    // Core 1 main: WFE; MOVS R6, #42; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Launch Core 1
    sys.launch_core1(core1_base, 0x20041000, vtor1);
    sys.core1.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Step 1: Core 1 executes WFE → sleep
    sys.step_one();
    assert!(sys.is_wfe_sleeping(1), "Core 1 should WFE sleep");

    // Configure Timer: alarm0 fires at 2us (= 250 ticks at 125MHz)
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0
    sys.periph.timer.write(sys.current_tick, 0x10, 2); // ALARM0 = 2us

    // Run until timer fires
    sys.run_until(Tick(500));

    assert!(
        !sys.is_wfe_sleeping(1),
        "timer IRQ should have woken Core 1"
    );
    assert_eq!(
        sys.core1.cpu.r[5], 77,
        "timer IRQ handler should have set R5=77"
    );
}

/// Spinlock acquired by one core can be released by the other (RP2040 spinlocks
/// have no ownership tracking).
#[test]
fn spinlock_release_by_other_core() {
    let mut sys = Rp2040System::new();

    // Core 0: acquire SPINLOCK0
    let val = sys.periph.sio.read(0, 0x100); // SPINLOCK0
    assert_ne!(val, 0, "Core 0 should acquire SPINLOCK0 (was free)");

    // Core 1 tries to acquire same lock — should fail
    let val = sys.periph.sio.read(1, 0x100);
    assert_eq!(val, 0, "Core 1 should fail to acquire (held by Core 0)");

    // Core 1 releases the lock by writing to it
    sys.periph.sio.write(1, 0x100, 1);

    // Now Core 0 can re-acquire
    let val = sys.periph.sio.read(0, 0x100);
    assert_ne!(
        val, 0,
        "Core 0 should re-acquire spinlock after Core 1 released it"
    );
}

/// launch_core1 must reset event_register and wfe_sleeping to ensure clean
/// startup. Without this, stale state from before launch could cause the
/// new code to skip WFE or behave unexpectedly.
#[test]
fn launch_core1_resets_event_and_wfe_state() {
    let mut sys = Rp2040System::new();

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // Contaminate Core 1 state before launch
    sys.core1.set_event();
    sys.core1.set_wfe_sleeping(true);

    // Core 1 code: WFE; MOVS R7, #55; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x2737, // MOVS R7, #55
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }

    // Launch Core 1 — should reset stale state
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);

    // Verify clean state
    assert!(
        !sys.core1.is_wfe_sleeping(),
        "launch_core1 should clear wfe_sleeping"
    );
    assert!(
        !sys.core1.event_register(),
        "launch_core1 should clear event_register"
    );

    // Step: Core 1 executes WFE → should sleep (event_register was cleared)
    sys.step_one();
    assert!(
        sys.is_wfe_sleeping(1),
        "Core 1 should WFE-sleep (event_register was cleared by launch)"
    );
}

/// Both cores write to different SRAM addresses in the same tick.
/// Both writes must be correctly reflected.
#[test]
fn dual_core_concurrent_sram_write() {
    let mut sys = Rp2040System::new();

    let addr_a = 0x20008000u32;
    let addr_b = 0x20008004u32;

    // Core 0: STR R0, [R1, #0]; B .
    // R0 = 0xAAAA_AAAA, R1 = addr_a
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAAAA_AAAA;
    sys.core0.cpu.r[1] = addr_a;

    // Core 1: STR R0, [R1, #0]; B .
    // R0 = 0xBBBB_BBBB, R1 = addr_b
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[0] = 0xBBBB_BBBB;
    sys.core1.cpu.r[1] = addr_b;

    // One step: both cores execute STR
    sys.step_one();

    assert_eq!(
        sys.bus.sram().read32(addr_a),
        Some(0xAAAA_AAAA),
        "Core 0's write to addr_a should be preserved"
    );
    assert_eq!(
        sys.bus.sram().read32(addr_b),
        Some(0xBBBB_BBBB),
        "Core 1's write to addr_b should be preserved"
    );
}

/// When both cores write to the same SRAM address in the same tick,
/// Core 1's write wins because step_cpu(0) runs before step_cpu(1)
/// per SubsystemId ordering (DESIGN.md §5.2).
#[test]
fn dual_core_same_address_write_ordering() {
    let mut sys = Rp2040System::new();

    let shared_addr = 0x20008000u32;

    // Core 0: STR R0, [R1, #0]; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAAAA_AAAA;
    sys.core0.cpu.r[1] = shared_addr;

    // Core 1: STR R0, [R1, #0]; B .
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[0] = 0xBBBB_BBBB;
    sys.core1.cpu.r[1] = shared_addr;

    // Tick 1: Core 0 writes bank 0, Core 1 attempts same bank → stalled
    sys.step_one();

    assert_eq!(
        sys.bus.sram().read32(shared_addr),
        Some(0xAAAA_AAAA),
        "Core 0's write should be visible (Core 1 stalled by bank contention)"
    );

    // Tick 2: Core 0 at B . (no write), Core 1 retries STR → succeeds
    sys.step_one();

    assert_eq!(
        sys.bus.sram().read32(shared_addr),
        Some(0xBBBB_BBBB),
        "Core 1's write should win after contention resolves"
    );
}

/// Re-launching Core 1 resets all CPU state (registers, PRIMASK, mode)
/// to Cortex-M0+ reset defaults. Previous execution state must not leak.
#[test]
fn launch_core1_relaunch_resets_cpu_state() {
    let mut sys = Rp2040System::new();

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // First launch: Core 1 runs MOVS R7, #77; B .
    let core1_base_v1 = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base_v1, &0x274Du16.to_le_bytes()); // MOVS R7, #77
    sys.bus
        .sram_mut()
        .load(core1_base_v1 + 2, &0xE7FEu16.to_le_bytes()); // B .
    sys.launch_core1(core1_base_v1, 0x20041000, 0x10000000);
    sys.core1.cpu.primask = true; // simulate CPSID

    // Step: Core 1 executes MOVS R7, #77
    sys.step_one();
    assert_eq!(sys.core1.cpu.r[7], 77);
    assert!(sys.core1.cpu.primask);

    // Re-launch: Core 1 runs MOVS R5, #55; B .
    let core1_base_v2 = 0x20002000u32;
    sys.bus
        .sram_mut()
        .load(core1_base_v2, &0x2537u16.to_le_bytes()); // MOVS R5, #55
    sys.bus
        .sram_mut()
        .load(core1_base_v2 + 2, &0xE7FEu16.to_le_bytes()); // B .
    sys.launch_core1(core1_base_v2, 0x20040000, 0x10000000);

    // Verify CPU state was reset
    assert_eq!(
        sys.core1.cpu.r[7], 0,
        "R7 should be reset to 0 after relaunch"
    );
    assert!(
        !sys.core1.cpu.primask,
        "PRIMASK should be reset after relaunch"
    );
    assert_eq!(
        sys.core1.cpu.pc, core1_base_v2,
        "PC should point to new entry"
    );
    assert_eq!(sys.core1.cpu.sp_main, 0x20040000, "SP should be new value");

    // Step: Core 1 executes new code
    sys.step_one();
    assert_eq!(
        sys.core1.cpu.r[5], 55,
        "Core 1 should execute new code after relaunch"
    );
}

/// Re-launching Core 1 resets NVIC state (enabled, pending, active, priority).
/// Stale IRQ state from a previous run must not leak into the new run.
#[test]
fn launch_core1_relaunch_resets_nvic() {
    let mut sys = Rp2040System::new();

    // Core 0: infinite loop
    let core0_base = 0x20000000u32;
    sys.bus
        .sram_mut()
        .load(core0_base, &0xE7FEu16.to_le_bytes());
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;

    // First launch: Core 1 with NVIC configured
    let core1_base = 0x20001000u32;
    sys.bus
        .sram_mut()
        .load(core1_base, &0xE7FEu16.to_le_bytes()); // B .
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    // Contaminate NVIC state
    sys.core1.scs.nvic.write_reg(0xE000E100, 0x0F); // enable IRQ0-3
    sys.core1.scs.nvic.set_pending(2); // pend IRQ2

    // Verify contamination before relaunch
    assert_eq!(sys.core1.scs.nvic.enabled(), 0x0F);
    assert_ne!(sys.core1.scs.nvic.pending(), 0);

    // Re-launch: NVIC should be fully reset
    sys.launch_core1(core1_base, 0x20041000, 0x20000000);

    assert_eq!(
        sys.core1.scs.nvic.enabled(),
        0,
        "NVIC enabled should be reset after relaunch"
    );
    assert_eq!(
        sys.core1.scs.nvic.pending(),
        0,
        "NVIC pending should be reset after relaunch"
    );
    assert_eq!(
        sys.core1.scs.nvic.active(),
        0,
        "NVIC active should be reset after relaunch"
    );
}

/// exception_entry bus error (stacking failure) should halt the emulator
/// instead of silently continuing with corrupted state.
#[test]
fn exception_entry_bus_error_halts() {
    let mut sys = Rp2040System::new();

    // Code at 0x20000000: NOP; B . (just something to run)
    load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);

    // Set SP to an address outside SRAM — stacking will fail
    sys.core0.cpu.sp_main = 0x00000100; // ROM/unmapped — writes fail

    // Set up vector table and enable IRQ 0
    let vtor = 0x20010000u32;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    // Vector for IRQ 0 = exception 16, at VTOR + 16*4 = VTOR + 0x40
    let handler_addr = 0x20000000u32 | 1; // Thumb bit
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &handler_addr.to_le_bytes());

    // Enable and pend IRQ 0
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // ISER: enable IRQ 0
    sys.core0.scs.nvic.write_reg(0xE000E200, 1); // ISPR: pend IRQ 0

    // Step: check_pending_irqs should attempt exception_entry, which fails
    // because SP points outside SRAM. The emulator should halt.
    sys.step_one();

    assert!(
        sys.is_halted(),
        "system should halt on exception_entry bus error (stacking failure)"
    );
    let reason = sys.halt_reason().unwrap();
    assert!(
        reason.contains("exception_entry bus error"),
        "halt reason should mention exception_entry: {}",
        reason
    );
}

/// exception_return bus error (unstacking failure) should halt the emulator.
#[test]
fn exception_return_bus_error_halts() {
    let mut sys = Rp2040System::new();

    // We need to be in Handler mode with a BX LR that triggers exception return.
    // Easiest: manually set up the CPU in Handler mode with EXC_RETURN in LR,
    // and put BX LR as the next instruction. Set SP to invalid address so
    // unstacking fails.
    let code_base = 0x20000000u32;
    // BX LR = 0x4770
    load_instructions(&mut sys, code_base, &[0x4770, 0xE7FE]);
    sys.core0.cpu.mode = essiun_rp2040::cpu::state::ExecMode::Handler;
    sys.core0.cpu.lr = 0xFFFFFFF9; // EXC_RETURN: return to Thread mode using MSP

    // Set MSP to unmapped address — unstacking will fail
    // 0x30000000 is outside ROM/XIP/SRAM ranges and not a peripheral
    sys.core0.cpu.sp_main = 0x30000000;

    // Mark an IRQ as active (so we're "in" a handler)
    sys.core0.scs.nvic.set_active(0);

    sys.step_one();

    assert!(
        sys.is_halted(),
        "system should halt on exception_return bus error (unstacking failure)"
    );
    let reason = sys.halt_reason().unwrap();
    assert!(
        reason.contains("exception return bus error"),
        "halt reason should mention exception return: {}",
        reason
    );
}

/// Shared IRQ broadcast only wakes cores that have the IRQ enabled in NVIC.
/// Core 0 has IRQ 0 enabled → wakes and enters handler.
/// Core 1 does NOT have IRQ 0 enabled → stays asleep.
/// This proves that NVIC enable is the per-core routing mechanism.
#[test]
fn irq_only_wakes_core_with_nvic_enabled() {
    let mut sys = Rp2040System::new();
    sys.core0.clear_event(); // ROM ready zero sets the power-on event register.

    // Core 0 vector table + handler
    let vtor0 = 0x20010000u32;
    let handler0_addr = 0x20020001u32;
    sys.bus
        .sram_mut()
        .load(vtor0 + 0x40, &handler0_addr.to_le_bytes());
    // Handler0: MOVS R5, #99; BX LR
    sys.bus
        .sram_mut()
        .load(0x20020000, &0x2563u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x20020002, &0x4770u16.to_le_bytes());

    // Core 0 main: WFE; MOVS R6, #42; B .
    let core0_base = 0x20000000u32;
    let core0_code: &[u16] = &[
        0xBF20, // WFE
        0x262A, // MOVS R6, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor0);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1); // enable IRQ 0

    // Core 1 main: WFE; MOVS R7, #55; B .
    // NOTE: Core 1 does NOT enable IRQ 0 in its NVIC
    let core1_base = 0x20001000u32;
    let core1_code: &[u16] = &[
        0xBF20, // WFE
        0x2737, // MOVS R7, #55
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    let vtor1 = 0x20014000u32;
    sys.launch_core1(core1_base, 0x20041000, vtor1);
    sys.core1.clear_event();
    // Core 1 NVIC: IRQ 0 NOT enabled (default)

    // Step 1: Both cores execute WFE → both sleeping
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0), "Core 0 should be sleeping");
    assert!(sys.is_wfe_sleeping(1), "Core 1 should be sleeping");

    // Configure Timer: alarm0 fires at 2us
    sys.periph.timer.write(sys.current_tick, 0x38, 0x01); // INTE: enable alarm0
    sys.periph.timer.write(sys.current_tick, 0x10, 2); // ALARM0 = 2us

    // Run until timer fires
    sys.run_until(Tick(500));

    // Core 0 should have woken and executed handler (IRQ 0 enabled in NVIC)
    assert!(
        !sys.is_wfe_sleeping(0),
        "Core 0 should be awake (IRQ 0 enabled)"
    );
    assert_eq!(
        sys.core0.cpu.r[5], 99,
        "Core 0 IRQ handler should have set R5=99"
    );

    // Core 1 should STILL be sleeping (IRQ 0 NOT enabled in NVIC)
    assert!(
        sys.is_wfe_sleeping(1),
        "Core 1 should still be sleeping (IRQ 0 not enabled in its NVIC)"
    );
    assert_eq!(
        sys.core1.cpu.r[7], 0,
        "Core 1 should not have executed any code"
    );
}

/// Nested IRQ: low-priority handler is preempted by high-priority IRQ.
/// After inner handler returns, outer handler resumes and eventually returns
/// to Thread mode. Verifies correct active bit tracking throughout.
#[test]
fn nested_irq_preemption_and_return() {
    let mut sys = Rp2040System::new();

    // Vector table at SRAM base
    let vtor = 0x20010000u32;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);

    // IRQ0 handler (low priority): MOVS R5, #10; WFI; MOVS R5, #20; BX LR
    // WFI suspends the handler until the higher-priority IRQ1 wakes it.
    // After return from IRQ1, execution continues with MOVS R5, #20.
    let handler0_addr = 0x20020000u32;
    let handler0_code: &[u16] = &[
        0x250A, // MOVS R5, #10
        0xBF30, // WFI
        0x2514, // MOVS R5, #20
        0x4770, // BX LR
    ];
    for (i, &hw) in handler0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler0_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    // IRQ0 vector (exception 16) at VTOR + 0x40
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &(handler0_addr | 1).to_le_bytes());

    // IRQ1 handler (high priority): MOVS R6, #99; BX LR
    let handler1_addr = 0x20021000u32;
    let handler1_code: &[u16] = &[
        0x2663, // MOVS R6, #99
        0x4770, // BX LR
    ];
    for (i, &hw) in handler1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler1_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    // IRQ1 vector (exception 17) at VTOR + 0x44
    sys.bus
        .sram_mut()
        .load(vtor + 0x44, &(handler1_addr | 1).to_le_bytes());

    // Main code: NOP loop
    let main_base = 0x20000000u32;
    load_instructions(&mut sys, main_base, &[0xBF00, 0xE7FE]); // NOP; B .

    // Set priorities: IRQ0 = priority 2, IRQ1 = priority 0 (highest)
    // IPR0: byte0=IRQ0, byte1=IRQ1
    sys.core0.scs.nvic.write_reg(0xE000E400, 0x0080); // IRQ0=0x80(prio2), IRQ1=0x00(prio0)

    // Enable both IRQs
    sys.core0.scs.nvic.write_reg(0xE000E100, 0x03); // enable IRQ0 and IRQ1

    // Step 1: NOP executes
    sys.step_one();

    // Pend IRQ0 (low priority)
    sys.core0.scs.nvic.set_pending(0);

    // Step 2: IRQ0 enters handler (MOVS R5, #10)
    sys.step_one(); // check_pending_irqs → exception_entry for IRQ0
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler,
        "Should be in Handler mode"
    );
    sys.step_one(); // execute MOVS R5, #10
    assert_eq!(sys.core0.cpu.r[5], 10);

    // Now pend IRQ1 (high priority) — should preempt IRQ0 handler
    sys.core0.scs.nvic.set_pending(1);
    sys.step_one(); // WFI retires, then IRQ1 wakes and preempts
    // After this step: IRQ1's exception_entry runs, we're now in IRQ1 handler
    sys.step_one(); // execute MOVS R6, #99
    assert_eq!(sys.core0.cpu.r[6], 99, "IRQ1 handler should set R6=99");
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler
    );

    // Return from IRQ1 (BX LR)
    sys.step_one(); // BX LR → exception_return from IRQ1
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler,
        "Should still be in Handler mode (IRQ0 still active)"
    );
    assert!(
        sys.core0.scs.nvic.is_active(0),
        "IRQ0 should still be active after IRQ1 returns"
    );
    assert!(
        !sys.core0.scs.nvic.is_active(1),
        "IRQ1 should no longer be active"
    );

    // Continue IRQ0 handler: MOVS R5, #20
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.r[5], 20,
        "IRQ0 handler should resume with MOVS R5, #20"
    );

    // Return from IRQ0 (BX LR)
    sys.step_one();
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Thread,
        "Should return to Thread mode after all handlers"
    );
    assert!(
        !sys.core0.scs.nvic.is_active(0),
        "IRQ0 should no longer be active"
    );
}

#[test]
fn nested_exception_return_to_thread_faults_without_unstacking() {
    let mut sys = Rp2040System::new();
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    let handler = 0x2000_1000;
    let frame_sp = 0x2004_0000;
    load_instructions(&mut sys, handler, &[0x4770]);
    sys.core0.cpu.mode = essiun_rp2040::cpu::state::ExecMode::Handler;
    sys.core0.cpu.ipsr = 17;
    sys.core0.cpu.lr = essiun_rp2040::cpu::exception::EXC_RETURN_THREAD_MSP;
    sys.core0.cpu.sp_main = frame_sp;
    sys.core0.cpu.r[0] = 0x55;
    sys.core0.scs.nvic.set_active(0);
    sys.core0.scs.nvic.set_active(1);
    sys.bus
        .sram_mut()
        .load(frame_sp + 28, &(1u32 << 24).to_le_bytes());

    sys.step_one();

    assert!(sys.is_halted());
    assert!(sys.halt_reason().unwrap().contains("InvalidReturn"));
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler
    );
    assert_eq!(sys.core0.cpu.ipsr, 17);
    assert_eq!(sys.core0.cpu.sp_main, frame_sp);
    assert_eq!(sys.core0.cpu.r[0], 0x55);
    assert!(sys.core0.scs.nvic.is_active(0));
    assert!(sys.core0.scs.nvic.is_active(1));
}

/// Same-priority IRQ must NOT preempt an active handler.
/// Verifies the strict-less-than priority comparison in `Nvic::highest_pending_irq`
/// via the full step_one() dispatch path.
#[test]
fn same_priority_irq_does_not_preempt_handler() {
    let mut sys = Rp2040System::new();

    // Vector table at SRAM base
    let vtor = 0x20010000u32;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);

    // IRQ0 handler: MOVS R5, #10; NOP; MOVS R5, #20; BX LR.
    // The NOP gives a step where check_pending_irqs evaluates IRQ1 pending.
    let handler0_addr = 0x20020000u32;
    let handler0_code: &[u16] = &[
        0x250A, // MOVS R5, #10
        0xBF00, // NOP
        0x2514, // MOVS R5, #20
        0x4770, // BX LR
    ];
    for (i, &hw) in handler0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler0_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &(handler0_addr | 1).to_le_bytes());

    // IRQ1 handler: MOVS R6, #99; BX LR
    let handler1_addr = 0x20021000u32;
    let handler1_code: &[u16] = &[0x2663, 0x4770];
    for (i, &hw) in handler1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler1_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.bus
        .sram_mut()
        .load(vtor + 0x44, &(handler1_addr | 1).to_le_bytes());

    let main_base = 0x20000000u32;
    load_instructions(&mut sys, main_base, &[0xBF00, 0xE7FE]);

    // Both IRQs at the SAME priority (2).
    sys.core0.scs.nvic.write_reg(0xE000E400, 0x8080);
    sys.core0.scs.nvic.write_reg(0xE000E100, 0x03);

    sys.step_one(); // NOP
    sys.core0.scs.nvic.set_pending(0);
    sys.step_one(); // exception_entry IRQ0
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler
    );
    sys.step_one(); // MOVS R5, #10
    assert_eq!(sys.core0.cpu.r[5], 10);

    // Pend IRQ1 at the same priority — must NOT preempt.
    sys.core0.scs.nvic.set_pending(1);
    sys.step_one(); // NOP; check_pending sees IRQ1 pending but cannot preempt
    sys.step_one(); // MOVS R5, #20 — proves we stayed in IRQ0's handler
    assert_eq!(
        sys.core0.cpu.r[5], 20,
        "Outer handler must continue, no preemption at equal priority"
    );
    assert_eq!(
        sys.core0.cpu.r[6], 0,
        "Inner (IRQ1) handler must not have executed yet"
    );
    assert!(sys.core0.scs.nvic.is_active(0));
    assert!(!sys.core0.scs.nvic.is_active(1));
    assert!(
        sys.core0.scs.nvic.pending() & 0x02 != 0,
        "IRQ1 must still be pending"
    );

    // BX LR — returns from IRQ0. Now IRQ1 (still pending) is at Thread-mode
    // execution priority and can be taken.
    sys.step_one(); // exception_return from IRQ0
    assert!(!sys.core0.scs.nvic.is_active(0));
    sys.step_one(); // exception_entry IRQ1
    assert_eq!(
        sys.core0.cpu.mode,
        essiun_rp2040::cpu::state::ExecMode::Handler
    );
    sys.step_one(); // MOVS R6, #99
    assert_eq!(
        sys.core0.cpu.r[6], 99,
        "IRQ1 handler runs after IRQ0 returns"
    );
}

/// WFE in Handler mode wakes when a higher-priority IRQ is pending.
/// The higher-priority IRQ will also preempt (exception entry), but
/// the wake itself is the key behavior being tested.
#[test]
fn wfe_wake_in_handler_by_higher_priority_irq() {
    let mut sys = Rp2040System::new();

    let vtor = 0x20010000u32;
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);

    // IRQ0 handler (low priority): WFE; MOVS R5, #42; BX LR
    let handler0_addr = 0x20020000u32;
    let handler0_code: &[u16] = &[
        0xBF20, // WFE
        0x252A, // MOVS R5, #42
        0x4770, // BX LR
    ];
    for (i, &hw) in handler0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler0_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &(handler0_addr | 1).to_le_bytes());

    // IRQ1 handler (high priority): MOVS R6, #77; BX LR
    let handler1_addr = 0x20021000u32;
    let handler1_code: &[u16] = &[
        0x264D, // MOVS R6, #77
        0x4770, // BX LR
    ];
    for (i, &hw) in handler1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(handler1_addr + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.bus
        .sram_mut()
        .load(vtor + 0x44, &(handler1_addr | 1).to_le_bytes());

    // Main: NOP loop
    let main_base = 0x20000000u32;
    load_instructions(&mut sys, main_base, &[0xBF00, 0xE7FE]);

    // IRQ0 = priority 2, IRQ1 = priority 0
    sys.core0.scs.nvic.write_reg(0xE000E400, 0x0080);
    sys.core0.scs.nvic.write_reg(0xE000E100, 0x03);

    // Step 1: NOP
    sys.step_one();

    // Pend IRQ0
    sys.core0.scs.nvic.set_pending(0);

    // Step 2: exception_entry for IRQ0
    sys.step_one();

    // Step 3: WFE in IRQ0 handler → should sleep (no event pending)
    // exception_entry sets event register, so WFE consumes it and continues
    // We need another WFE to actually sleep
    // Actually, exception_entry calls signal_event → event_register = true
    // So WFE will consume it and NOT sleep. We need to clear it first.
    sys.core0.clear_event();
    sys.step_one(); // WFE → event_register is false → sleep
    assert!(
        sys.is_wfe_sleeping(0),
        "Core 0 should be WFE-sleeping in IRQ0 handler"
    );

    // Pend IRQ1 (higher priority) — should wake WFE
    sys.core0.scs.nvic.set_pending(1);
    sys.step_one(); // check_pending_irqs → IRQ1 wakes WFE + enters IRQ1 handler

    assert!(
        !sys.is_wfe_sleeping(0),
        "WFE should be woken by higher-priority IRQ"
    );
    // Should now be in IRQ1 handler (preempted IRQ0)
    sys.step_one(); // MOVS R6, #77
    assert_eq!(sys.core0.cpu.r[6], 77, "IRQ1 handler should set R6=77");
}

// =====================================================================
// Phase F-2: SRAM Bank Contention Stalling
// =====================================================================
//
// Bank contention is write-only: only SRAM writes record bank ownership.
// Reads (including instruction fetch) do not participate in contention.
// In our execution order (CPU0 → CPU1 → DMA), CPU0 always wins ownership.
// CPU1 and DMA are the potential stall victims.
//
// SRAM bank mapping (word-striped):
//   bank = (word_offset) % 4
//   0x20000000 (word 0) → bank 0
//   0x20000004 (word 1) → bank 1
//   0x20000008 (word 2) → bank 2
//   0x2000000C (word 3) → bank 3
//   0x20000010 (word 4) → bank 0 (wraps)

/// CPU1 is stalled when writing to the same SRAM bank as CPU0.
/// CPU1's PC and registers should be unchanged after the stalled tick.
#[test]
fn cpu1_stalled_on_sram_bank_contention() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; B .
    // R0 = 0xAA, R1 = 0x20002000 (bank 0: word_offset = 0x800, 0x800 % 4 = 0)
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Core 1: STR R2, [R3] ; MOVS R4, #42 ; B .
    // R2 = 0xBB, R3 = 0x20002010 (bank 0: word_offset = 0x804, 0x804 % 4 = 0)
    let core1_base = 0x20001000u32;
    #[rustfmt::skip]
    let core1_code: &[u16] = &[
        0x601A, // STR R2, [R3, #0]
        0x242A, // MOVS R4, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[2] = 0xBB;
    sys.core1.cpu.r[3] = 0x20002010; // bank 0 — same as CPU0

    let core1_pc_before = sys.core1.cpu.pc;

    // Tick 1: CPU0 writes bank 0, CPU1 writes bank 0 → CPU1 stalled
    sys.step_one();
    assert_not_halted(&sys, "cpu1_stalled_on_sram_bank_contention");
    assert_eq!(
        sys.core1.cpu.pc, core1_pc_before,
        "CPU1 PC should not advance (stalled)"
    );

    // Tick 2: CPU0 at B . (no write), CPU1 retries STR → succeeds
    sys.step_one();
    assert_ne!(
        sys.core1.cpu.pc, core1_pc_before,
        "CPU1 should advance on tick 2 (no contention)"
    );
}

/// CPU1 is NOT stalled when writing to a different SRAM bank than CPU0.
#[test]
fn cpu1_no_stall_different_banks() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; B .
    // R1 = 0x20002000 (bank 0)
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Core 1: STR R2, [R3] ; MOVS R4, #42 ; B .
    // R3 = 0x20002004 (bank 1 — different from CPU0's bank 0)
    let core1_base = 0x20001000u32;
    #[rustfmt::skip]
    let core1_code: &[u16] = &[
        0x601A, // STR R2, [R3, #0]
        0x242A, // MOVS R4, #42
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[2] = 0xBB;
    sys.core1.cpu.r[3] = 0x20002004; // bank 1

    let core1_pc_before = sys.core1.cpu.pc;

    // Tick 1: CPU0 writes bank 0, CPU1 writes bank 1 → both succeed
    sys.step_one();
    assert_not_halted(&sys, "cpu1_no_stall_different_banks");
    assert_ne!(
        sys.core1.cpu.pc, core1_pc_before,
        "CPU1 should advance (no contention, different banks)"
    );
}

/// CPU0 is never stalled, even when both cores write to the same bank.
#[test]
fn cpu0_never_stalled() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; MOVS R5, #99 ; B .
    // R1 = 0x20002000 (bank 0)
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0x2563, // MOVS R5, #99
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Core 1: STR R2, [R3] ; B .
    // R3 = 0x20002010 (bank 0)
    let core1_base = 0x20001000u32;
    #[rustfmt::skip]
    let core1_code: &[u16] = &[
        0x601A, // STR R2, [R3, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[2] = 0xBB;
    sys.core1.cpu.r[3] = 0x20002010; // bank 0

    // Tick 1: CPU0 writes bank 0, CPU1 writes bank 0 → CPU0 completes, CPU1 stalled
    sys.step_one();
    assert_not_halted(&sys, "cpu0_never_stalled");
    // CPU0 advanced past STR to MOVS
    assert_ne!(sys.core0.cpu.pc, core0_base, "CPU0 should advance");

    // Tick 2: CPU0 executes MOVS R5, #99
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[5], 99, "CPU0 R5 should be 99");
}

/// CPU1 PUSH to contended bank is rolled back: SP and PC are restored.
#[test]
fn push_rollback_on_contention() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; B .
    // R1 = 0x20002000 (bank 0: word_offset=0x800, 0x800%4=0)
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Core 1: PUSH {R4, LR} ; B .
    // SP=0x20002004: PUSH writes LR to [SP-4]=0x20002000 (bank 0 — contended)
    //               and R4 to [SP-8]=0x20001FFC (bank 3 — no contention)
    let core1_base = 0x20001000u32;
    #[rustfmt::skip]
    let core1_code: &[u16] = &[
        0xB510, // PUSH {R4, LR}
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20002004, 0x10000000);
    sys.core1.cpu.r[4] = 0xDEAD;
    sys.core1.cpu.lr = 0xBEEF;

    let sp_before = sys.core1.cpu.sp();
    let pc_before = sys.core1.cpu.pc;

    // Tick 1: CPU0 writes bank 0, CPU1 PUSH writes to bank 0 → CPU1 stalled
    sys.step_one();
    assert_not_halted(&sys, "push_rollback_on_contention");
    assert_eq!(
        sys.core1.cpu.sp(),
        sp_before,
        "SP should be restored after PUSH rollback"
    );
    assert_eq!(
        sys.core1.cpu.pc, pc_before,
        "PC should be restored after PUSH rollback"
    );
}

/// DMA is stalled when writing to a bank owned by CPU0.
#[test]
fn dma_stalled_on_bank_contention() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; B .
    // R1 = 0x20002000 (bank 0)
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Source data at 0x20003000 (bank 0: word_offset = 0xC00, 0xC00 % 4 = 0)
    sys.bus.sram_mut().load(0x20003000, &42u32.to_le_bytes());
    // Destination at 0x20002010 (bank 0: word_offset = 0x804, 0x804 % 4 = 0)

    // Setup DMA channel 0: read from 0x20003000, write to 0x20002010, 1 word, unpaced
    sys.dma.write_reg(0x00, 0x20003000, WriteKind::Normal); // READ_ADDR
    sys.dma.write_reg(0x04, 0x20002010, WriteKind::Normal); // WRITE_ADDR
    sys.dma.write_reg(0x08, 1, WriteKind::Normal); // TRANS_COUNT
    // CTRL_TRIG: EN=1, DATA_SIZE=2(word), TREQ=0x3F(unpaced)
    let ctrl = 1 | (2 << 2) | (0x3F << 15);
    sys.dma.write_reg(0x0C, ctrl, WriteKind::Normal);

    assert!(sys.dma.has_active_channels(), "DMA should be active");

    // Tick 1: CPU0 writes bank 0, DMA wants to write bank 0 → DMA stalled
    sys.step_one();
    assert_not_halted(&sys, "dma_stalled_on_bank_contention");
    assert!(
        sys.dma.has_active_channels(),
        "DMA should still be active (stalled, not completed)"
    );

    // Tick 2: CPU0 at B . (no write), DMA retries → succeeds
    sys.step_one();
    assert!(
        !sys.dma.has_active_channels(),
        "DMA should have completed on tick 2"
    );
    // Verify the data was actually transferred
    assert_eq!(
        sys.bus.sram().read32(0x20002010),
        Some(42),
        "DMA should have written 42 to destination"
    );
}

/// DMA retries successfully after a stall.
#[test]
fn dma_retries_after_stall() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; NOP ; B .-4
    // Writes to bank 0 every other tick
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xBF00, // NOP
        0xE7FC, // B .-4 (back to STR)
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // DMA: 3 word transfers, read from 0x20003000 (bank 0), write to 0x20002010 (bank 0)
    sys.bus.sram_mut().load(0x20003000, &1u32.to_le_bytes());
    sys.bus.sram_mut().load(0x20003004, &2u32.to_le_bytes());
    sys.bus.sram_mut().load(0x20003008, &3u32.to_le_bytes());

    sys.dma.write_reg(0x00, 0x20003000, WriteKind::Normal); // READ_ADDR
    sys.dma.write_reg(0x04, 0x20002010, WriteKind::Normal); // WRITE_ADDR
    sys.dma.write_reg(0x08, 3, WriteKind::Normal); // TRANS_COUNT
    let ctrl = 1 | (2 << 2) | (1 << 4) | (1 << 5) | (0x3F << 15); // EN, word, INCR_READ, INCR_WRITE, unpaced
    sys.dma.write_reg(0x0C, ctrl, WriteKind::Normal);

    // Tick 1: CPU0 STR (writes bank 0) → DMA stalled
    sys.step_one();
    assert!(sys.dma.has_active_channels());

    // Tick 2: CPU0 NOP (no write) → DMA transfer 1 succeeds
    sys.step_one();

    // Tick 3: CPU0 STR (writes bank 0) → DMA stalled
    sys.step_one();

    // Tick 4: CPU0 NOP → DMA transfer 2 succeeds
    sys.step_one();

    // Tick 5: CPU0 STR → DMA stalled
    sys.step_one();

    // Tick 6: CPU0 NOP → DMA transfer 3 succeeds
    sys.step_one();

    assert!(
        !sys.dma.has_active_channels(),
        "DMA should complete all 3 transfers"
    );
    assert_eq!(sys.bus.sram().read32(0x20002010), Some(1));
    assert_eq!(sys.bus.sram().read32(0x20002014), Some(2));
    assert_eq!(sys.bus.sram().read32(0x20002018), Some(3));
}

/// Stall counters are incremented correctly for both CPU and DMA stalls.
#[cfg(feature = "profile")]
#[test]
fn stall_counters_incremented() {
    let mut sys = Rp2040System::new();

    // Core 0: STR R0, [R1] ; B .
    let core0_base = 0x20000000u32;
    #[rustfmt::skip]
    let core0_code: &[u16] = &[
        0x6008, // STR R0, [R1, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core0_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core0_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = core0_base;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.core0.cpu.r[0] = 0xAA;
    sys.core0.cpu.r[1] = 0x20002000; // bank 0

    // Core 1: STR R2, [R3] ; B .
    let core1_base = 0x20001000u32;
    #[rustfmt::skip]
    let core1_code: &[u16] = &[
        0x601A, // STR R2, [R3, #0]
        0xE7FE, // B .
    ];
    for (i, &hw) in core1_code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(core1_base + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.launch_core1(core1_base, 0x20041000, 0x10000000);
    sys.core1.cpu.r[2] = 0xBB;
    sys.core1.cpu.r[3] = 0x20002010; // bank 0

    // DMA: write to bank 0
    sys.bus.sram_mut().load(0x20003000, &99u32.to_le_bytes());
    sys.dma.write_reg(0x00, 0x20003000, WriteKind::Normal);
    sys.dma.write_reg(0x04, 0x20002020, WriteKind::Normal); // bank 0
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    let ctrl = 1 | (2 << 2) | (0x3F << 15);
    sys.dma.write_reg(0x0C, ctrl, WriteKind::Normal);

    // Tick 1: CPU0 writes bank 0 → CPU1 stalled, DMA stalled
    sys.step_one();

    assert_eq!(sys.profile.cpu_stalls, 1, "CPU1 should have 1 stall");
    assert_eq!(sys.profile.dma_stalls, 1, "DMA should have 1 stall");
}

// === Phase F-3: exception entry bank contention ===
//
// When both cores take an IRQ on the same tick and their stack pointers
// point into overlapping SRAM banks, the 8-word exception frame writes
// from one core would otherwise be silently corrupted by the other. The
// settle-phase pre-check defers CPU1's exception entry to the next tick
// while CPU0 stacks; this matches the regular CPU1-loses-arbitration
// behavior already verified by `cpu1_stalled_on_sram_bank_contention`.

/// Helper: place an instruction sequence at `pc` in the bus's SRAM without
/// touching core register state. Returns nothing — callers set PC/SP/regs.
fn load_instr_only(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
    for (i, &hw) in instructions.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }
}

/// Both cores take an IRQ the same tick with SPs in striped SRAM (banks 0-3).
/// CPU0's stacking should complete; CPU1's exception entry should defer.
/// Next tick, CPU1's exception entry should succeed.
#[test]
fn dual_exception_entry_bank_contention_defers_cpu1() {
    let mut sys = Rp2040System::new();

    // Both cores: B . (spin) — exception entry triggers from pending IRQ.
    let core0_pc = 0x20000000u32;
    load_instr_only(&mut sys, core0_pc, &[0xE7FE]);
    sys.core0.cpu.pc = core0_pc;
    // SP in striped SRAM (bank addresses cover all 4 striped banks).
    sys.core0.cpu.sp_main = 0x20002000;

    let core1_pc = 0x20001000u32;
    load_instr_only(&mut sys, core1_pc, &[0xE7FE]);
    // SP also in striped SRAM, will land in the same banks as core 0's frame.
    sys.launch_core1(core1_pc, 0x20003000, 0x10000000);

    // Place IRQ0 handlers (Thumb bit set) in both vector tables. VTOR is the
    // first 4 bytes of SRAM by convention here; we put a small per-core VTOR.
    // Core 0 VTOR at 0x20010000, Core 1 VTOR at 0x20011000.
    let core0_vtor = 0x20010000u32;
    let core1_vtor = 0x20011000u32;
    // Handler addresses (just B . loops at distinct PCs)
    let core0_handler = 0x20020000u32;
    let core1_handler = 0x20021000u32;
    load_instr_only(&mut sys, core0_handler, &[0xE7FE]);
    load_instr_only(&mut sys, core1_handler, &[0xE7FE]);
    // Vector slot 16 (IRQ0) is at offset 0x40.
    sys.bus
        .sram_mut()
        .load(core0_vtor + 0x40, &(core0_handler | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(core1_vtor + 0x40, &(core1_handler | 1).to_le_bytes());
    sys.core0.scs.nvic.write_reg(0xE000ED08, core0_vtor);
    sys.core1.scs.nvic.write_reg(0xE000ED08, core1_vtor);

    // Enable + set IRQ 0 pending on both NVICs.
    sys.core0.scs.nvic.write_reg(0xE000E100, 1);
    sys.core1.scs.nvic.write_reg(0xE000E100, 1);
    sys.core0.scs.nvic.set_pending(0);
    sys.core1.scs.nvic.set_pending(0);

    let core0_sp_before = sys.core0.cpu.sp();
    let core1_sp_before = sys.core1.cpu.sp();
    let core1_pc_before = sys.core1.cpu.pc;

    // Tick 1: core 0 enters handler, core 1's entry is deferred (SP frames
    // collide on every striped bank).
    sys.step_one();
    assert_not_halted(&sys, "dual_exception_entry_bank_contention_defers_cpu1");

    assert_eq!(
        sys.core0.cpu.pc, core0_handler,
        "CPU0 should have entered IRQ0 handler"
    );
    assert_eq!(
        sys.core0.cpu.sp(),
        core0_sp_before - 32,
        "CPU0 SP should be decremented by stack frame"
    );

    assert_eq!(
        sys.core1.cpu.pc, core1_pc_before,
        "CPU1 PC must not advance into handler this tick (deferred)"
    );
    assert_eq!(
        sys.core1.cpu.sp(),
        core1_sp_before,
        "CPU1 SP must be unchanged (no partial stacking)"
    );
    // Pending bit is still set — the IRQ remains pending for retry.
    assert_ne!(
        sys.core1.scs.nvic.read_reg(0xE000E200).unwrap() & 1,
        0,
        "CPU1 IRQ0 should still be pending"
    );
    assert!(
        !sys.core1.scs.nvic.is_active(0),
        "CPU1 IRQ0 must not be active yet"
    );
    // Deferred exception entry should bump cpu_stalls counter by 1
    // (semantics extended: bank-contention stalls AND deferred entries).
    #[cfg(feature = "profile")]
    assert_eq!(
        sys.profile.cpu_stalls, 1,
        "deferred exception entry should bump cpu_stalls by exactly 1"
    );

    // Tick 2: CPU0 is now in its handler (no further IRQ entry attempt),
    // CPU1 pre-check passes (no other master claims banks) → enters handler.
    sys.step_one();
    assert_not_halted(&sys, "dual_exception_entry_bank_contention_defers_cpu1");
    assert_eq!(
        sys.core1.cpu.pc, core1_handler,
        "CPU1 should have entered IRQ0 handler on retry"
    );
    assert_eq!(
        sys.core1.cpu.sp(),
        core1_sp_before - 32,
        "CPU1 SP should be decremented after successful stacking"
    );
}

/// Both cores take an IRQ the same tick with SPs in different non-striped
/// banks (SRAM4 vs SRAM5). The pre-check passes for both, so both enter
/// their handlers on the same tick.
#[test]
fn dual_exception_entry_disjoint_banks_both_enter() {
    let mut sys = Rp2040System::new();

    let core0_pc = 0x20000000u32;
    load_instr_only(&mut sys, core0_pc, &[0xE7FE]);
    sys.core0.cpu.pc = core0_pc;
    // SP in SRAM4 (single dedicated bank).
    sys.core0.cpu.sp_main = 0x20041000; // top of SRAM4

    let core1_pc = 0x20001000u32;
    load_instr_only(&mut sys, core1_pc, &[0xE7FE]);
    // SP in SRAM5 (different dedicated bank from SRAM4).
    sys.launch_core1(core1_pc, 0x20042000, 0x10000000); // top of SRAM5

    let core0_vtor = 0x20010000u32;
    let core1_vtor = 0x20011000u32;
    let core0_handler = 0x20020000u32;
    let core1_handler = 0x20021000u32;
    load_instr_only(&mut sys, core0_handler, &[0xE7FE]);
    load_instr_only(&mut sys, core1_handler, &[0xE7FE]);
    sys.bus
        .sram_mut()
        .load(core0_vtor + 0x40, &(core0_handler | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(core1_vtor + 0x40, &(core1_handler | 1).to_le_bytes());
    sys.core0.scs.nvic.write_reg(0xE000ED08, core0_vtor);
    sys.core1.scs.nvic.write_reg(0xE000ED08, core1_vtor);

    sys.core0.scs.nvic.write_reg(0xE000E100, 1);
    sys.core1.scs.nvic.write_reg(0xE000E100, 1);
    sys.core0.scs.nvic.set_pending(0);
    sys.core1.scs.nvic.set_pending(0);

    sys.step_one();
    assert_not_halted(&sys, "dual_exception_entry_disjoint_banks_both_enter");

    assert_eq!(
        sys.core0.cpu.pc, core0_handler,
        "CPU0 should have entered IRQ0 handler"
    );
    assert_eq!(
        sys.core1.cpu.pc, core1_handler,
        "CPU1 should have entered IRQ0 handler (no contention)"
    );
    // No defer happened — cpu_stalls must remain 0 for symmetry with the
    // contention test above.
    #[cfg(feature = "profile")]
    assert_eq!(
        sys.profile.cpu_stalls, 0,
        "disjoint-bank dual entry must not bump cpu_stalls"
    );
}

/// Regression for F-3 P2 (codex): when CPU1's exception entry is deferred
/// due to stack-frame bank contention, CPU1 must NOT execute another thread
/// instruction on the retry tick. Real Cortex-M0+ stalls the core that has
/// entered the exception-entry sequence until stacking completes.
///
/// Setup: CPU1 runs a 2-instruction loop where BOTH instructions have a
/// visible side effect (ADDS R0, #1). If CPU1's CPU step runs on the retry
/// tick before the IRQ is finally taken, R0 will increment twice (once on
/// the defer tick, once on the retry tick). With the stall, R0 increments
/// only on the defer tick.
#[test]
fn dual_exception_entry_defer_stalls_cpu1_until_retry() {
    let mut sys = Rp2040System::new();

    // CPU0: B . (spin) — exception entry triggers from pending IRQ.
    let core0_pc = 0x20000000u32;
    load_instr_only(&mut sys, core0_pc, &[0xE7FE]);
    sys.core0.cpu.pc = core0_pc;
    sys.core0.cpu.sp_main = 0x20002000; // striped SRAM

    // CPU1: side-effecting loop on R0.
    //   0x20001000: ADDS R0, #1    (0x3001)
    //   0x20001002: ADDS R0, #1    (0x3001)
    //   0x20001004: B .-4          (0xE7FC) → jumps back to 0x20001000
    let core1_pc = 0x20001000u32;
    load_instr_only(&mut sys, core1_pc, &[0x3001, 0x3001, 0xE7FC]);
    sys.launch_core1(core1_pc, 0x20003000, 0x10000000); // striped SRAM SP
    sys.core1.cpu.r[0] = 0;

    let core0_vtor = 0x20010000u32;
    let core1_vtor = 0x20011000u32;
    let core0_handler = 0x20020000u32;
    let core1_handler = 0x20021000u32;
    load_instr_only(&mut sys, core0_handler, &[0xE7FE]);
    load_instr_only(&mut sys, core1_handler, &[0xE7FE]);
    sys.bus
        .sram_mut()
        .load(core0_vtor + 0x40, &(core0_handler | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(core1_vtor + 0x40, &(core1_handler | 1).to_le_bytes());
    sys.core0.scs.nvic.write_reg(0xE000ED08, core0_vtor);
    sys.core1.scs.nvic.write_reg(0xE000ED08, core1_vtor);

    sys.core0.scs.nvic.write_reg(0xE000E100, 1);
    sys.core1.scs.nvic.write_reg(0xE000E100, 1);
    sys.core0.scs.nvic.set_pending(0);
    sys.core1.scs.nvic.set_pending(0);

    // Tick 1: CPU1 runs ADDS R0,#1 (R0=1), then exception entry defers.
    sys.step_one();
    assert_not_halted(&sys, "dual_exception_entry_defer_stalls_cpu1_until_retry");

    assert_eq!(
        sys.core0.cpu.pc, core0_handler,
        "CPU0 should have entered IRQ0 handler"
    );
    assert_eq!(
        sys.core1.cpu.r[0], 1,
        "CPU1 should have run exactly one ADDS R0,#1 on the defer tick"
    );
    assert_eq!(
        sys.core1.cpu.pc, 0x20001002,
        "CPU1 PC should sit at the next ADDS R0,#1 (deferred entry must keep PC there)"
    );
    #[cfg(feature = "profile")]
    assert_eq!(
        sys.profile.cpu_stalls, 1,
        "exception-entry defer should bump cpu_stalls by exactly 1"
    );

    // Tick 2: CPU1 CPU step must be stalled (entered exception-entry sequence
    // last tick), then exception entry succeeds. R0 must NOT increment again.
    sys.step_one();
    assert_not_halted(&sys, "dual_exception_entry_defer_stalls_cpu1_until_retry");
    assert_eq!(
        sys.core1.cpu.pc, core1_handler,
        "CPU1 should have entered IRQ0 handler on retry"
    );
    assert_eq!(
        sys.core1.cpu.r[0], 1,
        "CPU1 must NOT have run a second ADDS during the deferred tick"
    );
}

/// CPU0 alone taking an IRQ with SP in striped SRAM still works (no other
/// master, pre-check trivially passes). Regression guard for the case where
/// the pre-check accidentally rejects single-core stacking.
#[test]
fn single_core_exception_entry_succeeds() {
    let mut sys = Rp2040System::new();

    let core0_pc = 0x20000000u32;
    load_instr_only(&mut sys, core0_pc, &[0xE7FE]);
    sys.core0.cpu.pc = core0_pc;
    sys.core0.cpu.sp_main = 0x20002000; // striped SRAM

    let vtor = 0x20010000u32;
    let handler = 0x20020000u32;
    load_instr_only(&mut sys, handler, &[0xE7FE]);
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &(handler | 1).to_le_bytes());
    sys.core0.scs.nvic.write_reg(0xE000ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000E100, 1);
    sys.core0.scs.nvic.set_pending(0);

    let sp_before = sys.core0.cpu.sp();

    sys.step_one();
    assert_not_halted(&sys, "single_core_exception_entry_succeeds");
    assert_eq!(sys.core0.cpu.pc, handler);
    assert_eq!(sys.core0.cpu.sp(), sp_before - 32);
}

// --- WF-E: baud-rate paced UART RX ---

/// Configure UART0 for 8N1 @ ~115200 baud on the 48 MHz clk_peri, enabled
/// for receive. Same divisors the RP2040 SDK's `uart_init` computes.
fn init_uart0_115200(sys: &mut Rp2040System) {
    sys.periph.uart0.write(0x024, 26); // UARTIBRD
    sys.periph.uart0.write(0x028, 3); // UARTFBRD
    sys.periph.uart0.write(0x02C, 0b11 << 5); // UARTLCR_H: 8 data bits
    sys.periph.uart0.write(0x030, 1 | (1 << 8) | (1 << 9)); // UARTEN|TXE|RXE
}

/// A paced byte is invisible to firmware until one full frame time has
/// elapsed in virtual time, and `step_one` is what makes it appear.
#[test]
fn paced_uart_rx_becomes_visible_after_one_frame_time() {
    let mut sys = Rp2040System::new();
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]); // B .
    init_uart0_115200(&mut sys);

    let accept = sys.push_uart_rx_paced(0, b'Z');
    let due = match accept {
        essiun_core::board::UartRxAccept::Accepted { due_tick } => due_tick.unwrap(),
        other => panic!("byte should have been accepted, got {other:?}"),
    };
    // ~86.8 µs at 115200 baud, expressed in 125 MHz ticks.
    assert_eq!(due, 10852);

    // `step_one` commits at `current_tick` and then advances, so capture the
    // tick each step ran at and find the one the byte appeared on.
    let mut arrived_at = None;
    while arrived_at.is_none() {
        let tick = sys.current_tick.0;
        assert!(tick <= due, "byte never arrived by its due tick");
        sys.step_one();
        if sys.periph.uart0.rx_available() {
            arrived_at = Some(tick);
        }
    }
    assert_not_halted(&sys, "paced_uart_rx_becomes_visible_after_one_frame_time");
    assert_eq!(
        arrived_at,
        Some(due),
        "byte must arrive exactly on the promised tick"
    );
    assert_eq!(sys.periph.uart0.read_dr() & 0xFF, b'Z' as u32);
}

/// A bulk paste is spread across the wire instead of filling the RX FIFO at
/// once — which is the whole point of WF-E: firmware sees the same arrival
/// cadence a real 115200-baud terminal would produce.
#[test]
fn paced_uart_rx_bulk_push_arrives_one_frame_apart() {
    let mut sys = Rp2040System::new();
    load_instructions(&mut sys, 0x20000000, &[0xE7FE]); // B .
    init_uart0_115200(&mut sys);

    for b in b"hi!" {
        assert!(sys.push_uart_rx_paced(0, *b).is_accepted());
    }
    // At the enqueue tick nothing has arrived yet.
    assert!(!sys.periph.uart0.rx_available());

    let mut arrivals = Vec::new();
    while arrivals.len() < 3 {
        let tick = sys.current_tick.0;
        assert!(tick < 100_000, "bytes never arrived");
        sys.step_one();
        while sys.periph.uart0.rx_available() {
            let byte = (sys.periph.uart0.read_dr() & 0xFF) as u8;
            arrivals.push((tick, byte));
        }
    }
    assert_eq!(
        arrivals.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
        b"hi!".to_vec()
    );
    // One frame time between consecutive arrivals (±1 tick of sub-tick phase).
    for pair in arrivals.windows(2) {
        let gap = pair[1].0 - pair[0].0;
        assert!(
            (10852..=10853).contains(&gap),
            "unexpected inter-byte gap {gap}"
        );
    }
}

/// Injecting before the firmware has run `uart_init` is dropped with a
/// reportable reason instead of silently vanishing.
#[test]
fn paced_uart_rx_reports_why_a_cold_boot_paste_is_dropped() {
    use essiun_core::board::UartRxAccept;

    let mut sys = Rp2040System::new();
    // Nothing configured at all: the receiver is off.
    assert_eq!(
        sys.push_uart_rx_paced(0, b'A'),
        UartRxAccept::ReceiverDisabled
    );
    // Enabled, but the baud generator is still at its reset value.
    sys.periph.uart0.write(0x030, 1 | (1 << 9));
    assert_eq!(
        sys.push_uart_rx_paced(0, b'A'),
        UartRxAccept::BaudUnconfigured
    );
    // A port this SoC does not have.
    assert_eq!(sys.push_uart_rx_paced(7, b'A'), UartRxAccept::UnknownPort);
    assert!(!sys.periph.uart0.rx_available());
}

/// The immediate `inject_rx` path is untouched by WF-E: fixtures that push a
/// byte and read it on the next step keep working.
#[test]
fn immediate_uart_rx_injection_is_still_same_tick() {
    let mut sys = Rp2040System::new();
    init_uart0_115200(&mut sys);
    sys.periph.uart0.inject_rx(b'Q');
    assert!(sys.periph.uart0.rx_available());
    assert_eq!(sys.periph.uart0.read_dr() & 0xFF, b'Q' as u32);
}

/// A fixture can pin the arrival cadence independently of what the firmware
/// programs into UARTIBRD/UARTFBRD.
#[test]
fn paced_uart_rx_honours_the_baud_override() {
    let mut sys = Rp2040System::new();
    init_uart0_115200(&mut sys);
    sys.set_uart_rx_baud_override(0, Some(9600));
    let accept = sys.push_uart_rx_paced(0, b'A');
    let due = match accept {
        essiun_core::board::UartRxAccept::Accepted { due_tick } => due_tick.unwrap(),
        other => panic!("byte should have been accepted, got {other:?}"),
    };
    // 10 bits at 9600 baud on a 125 MHz tick clock.
    assert_eq!(due, 10 * 125_000_000 / 9600);
}
