// SPDX-License-Identifier: MIT OR Apache-2.0
//! essiun test code for Tock process isolation.

#![no_main]
#![no_std]

use core::fmt::Write;
use libtock::console::Console;
use libtock::runtime::{set_main, stack_size};

set_main! {main}
stack_size! {0x100}

fn main() {
    writeln!(Console::writer(), "mpu_probe: reading kernel RAM").unwrap();
    // This aligned word belongs to the kernel on every test board.
    // A working MPU must fault before the process can use its value.
    unsafe { core::ptr::read_volatile(0x2000_0000u32 as *const u32) };
    writeln!(Console::writer(), "mpu_probe: not isolated").unwrap();
}
