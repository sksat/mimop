const CODE_OFFSET: u32 = 0x40;

pub fn arm_elf_image(
    load_addr: u32,
    initial_sp: u32,
    instructions: &[u16],
    literals: &[u32],
) -> Vec<u8> {
    let mut image = vec![0u8; CODE_OFFSET as usize];
    image[0..4].copy_from_slice(&initial_sp.to_le_bytes());
    image[4..8].copy_from_slice(&(load_addr + CODE_OFFSET + 1).to_le_bytes());
    for instruction in instructions {
        image.extend_from_slice(&instruction.to_le_bytes());
    }
    for literal in literals {
        image.extend_from_slice(&literal.to_le_bytes());
    }

    const EHDR: u32 = 52;
    const PHDR: u32 = 32;
    let data_off = EHDR + PHDR;
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    let h16 = |value: u16| value.to_le_bytes();
    let h32 = |value: u32| value.to_le_bytes();
    elf.extend_from_slice(&h16(2));
    elf.extend_from_slice(&h16(40));
    elf.extend_from_slice(&h32(1));
    elf.extend_from_slice(&h32(load_addr + CODE_OFFSET + 1));
    elf.extend_from_slice(&h32(EHDR));
    elf.extend_from_slice(&h32(0));
    elf.extend_from_slice(&h32(0x0500_0200));
    elf.extend_from_slice(&h16(EHDR as u16));
    elf.extend_from_slice(&h16(PHDR as u16));
    elf.extend_from_slice(&h16(1));
    elf.extend_from_slice(&h16(40));
    elf.extend_from_slice(&h16(0));
    elf.extend_from_slice(&h16(0));
    elf.extend_from_slice(&h32(1));
    elf.extend_from_slice(&h32(data_off));
    elf.extend_from_slice(&h32(load_addr));
    elf.extend_from_slice(&h32(load_addr));
    elf.extend_from_slice(&h32(image.len() as u32));
    elf.extend_from_slice(&h32(image.len() as u32));
    elf.extend_from_slice(&h32(7));
    elf.extend_from_slice(&h32(4));
    elf.extend_from_slice(&image);
    elf
}
