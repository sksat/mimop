use essiun_stm32f411::system::Stm32f411System;
pub fn program(words: &[u16]) -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = vec![0xff; 8 + words.len() * 2];
    image[0..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    for (i, word) in words.iter().enumerate() {
        image[8 + i * 2..10 + i * 2].copy_from_slice(&word.to_le_bytes());
    }
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys
}
