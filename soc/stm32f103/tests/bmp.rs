use mimop_stm32f103::system::Stm32f103System as System;
const COUNT: u32 = 6;
const FILE: &str = "f103.bin";
const UNINIT: u32 = 51;
const ENTRY: [u32; 4] = [1, 127, 189, 296];
const INIT: Option<u32> = None;
include!("../../stm32-mainline/tests/support/bmp.rs");
