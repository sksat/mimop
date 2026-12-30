use mimop_stm32f446::system::Stm32f446System as System;
const COUNT: u32 = 6;
const FILE: &str = "f446.bin";
const UNINIT: u32 = 79;
const ENTRY: [u32; 4] = [29, 137, 213, 328];
const INIT: Option<u32> = None;
include!("../../stm32-mainline/tests/support/bmp.rs");
