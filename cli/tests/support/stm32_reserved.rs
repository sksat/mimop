pub fn firmware() -> impl Iterator<Item = (Vec<u8>, &'static str)> {
    [
        (0x4000_28a0, "RTC reserved register"),
        (0x4002_3010, "CRC reserved register"),
    ]
    .into_iter()
    .map(|(address, reason)| {
        // Enable CRC on AHB1, then read just past the F411 register bank.
        let image = super::arm::arm_elf_image(
            0x0800_0000,
            0x2002_0000,
            &[0x4902, 0x4803, 0x6008, 0x4903, 0x6808, 0xe7fe],
            &[0x4002_3830, 1 << 12, address],
        );
        (image, reason)
    })
}
