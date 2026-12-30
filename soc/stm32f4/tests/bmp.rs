use mimop_stm32f411::system::Stm32f411System as System;
const COUNT: u32 = 6;
const FILE: &str = "f411.bin";
const UNINIT: u32 = 79;
const ENTRY: [u32; 4] = [29, 137, 213, 328];
const INIT: Option<u32> = None;
include!("../../stm32-mainline/tests/support/bmp.rs");
