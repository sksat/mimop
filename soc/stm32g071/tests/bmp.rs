use mimop_stm32g071::system::Stm32g071System as System;
const COUNT: u32 = 4;
const FILE: &str = "g071.bin";
const UNINIT: u32 = 127;
const ENTRY: [u32; 4] = [1, 225, 351, 480];
const INIT: Option<u32> = None;
include!("../../stm32-mainline/tests/support/bmp.rs");
