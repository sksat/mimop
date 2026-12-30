use mimop_stm32l476::system::Stm32l476System as System;
const COUNT: u32 = 6;
const FILE: &str = "l476.bin";
const UNINIT: u32 = 157;
const ENTRY: [u32; 4] = [115, 215, 291, 544];
const INIT: bool = true;
include!("../../stm32-mainline/tests/support/bmp.rs");
