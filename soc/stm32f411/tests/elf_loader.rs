use essiun_stm32f411::{elf::ElfError, system::Stm32f411System};

fn elf32(machine: u16, paddr: u32, payload: &[u8], memsz: u32) -> Vec<u8> {
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&machine.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&84u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    elf.extend_from_slice(&memsz.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(payload);
    elf
}

fn vectors() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&0x2002_0000u32.to_le_bytes());
    v.extend_from_slice(&0x0800_0009u32.to_le_bytes());
    v.extend_from_slice(&0x200au16.to_le_bytes());
    v
}

#[test]
fn flash_lma_boots_through_alias() {
    let mut sys = Stm32f411System::new(None);
    let result = sys
        .load_elf(&elf32(40, 0x0800_0000, &vectors(), 10))
        .unwrap();
    assert_eq!(result.entry, 0x0800_0008);
    assert_eq!(result.initial_sp, 0x2002_0000);
    assert_eq!(result.segments_loaded, 1);
    assert_eq!(result.bytes_loaded, 10);
    assert_eq!(sys.peek(0, 4), Some(0x2002_0000));
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 10);
}

#[test]
fn loader_rejects_machine_endianness_cross_region_and_flash_tail() {
    let mut sys = Stm32f411System::new(None);
    let machine_error = sys
        .load_elf(&elf32(243, 0x0800_0000, &vectors(), 10))
        .unwrap_err();
    assert!(matches!(machine_error, ElfError::Machine(243)));
    assert_eq!(
        machine_error.to_string(),
        "unsupported ELF machine 243; expected ARM"
    );
    let mut big = elf32(40, 0x0800_0000, &vectors(), 10);
    big[5] = 2;
    assert!(matches!(sys.load_elf(&big), Err(ElfError::Parse(_))));
    assert!(matches!(
        sys.load_elf(&elf32(40, 0x0800_0000, &vectors(), 12)),
        Err(ElfError::Segment(_))
    ));
    assert!(matches!(
        sys.load_elf(&elf32(40, 0x2001_fffc, &vectors(), 10)),
        Err(ElfError::Segment(_))
    ));
    assert!(matches!(
        sys.load_elf(&elf32(40, 0x6000_0000, &vectors(), 10)),
        Err(ElfError::Segment(_))
    ));
}

#[test]
fn sram_segment_zero_fills_and_survives_initial_cpu_boot() {
    let mut sys = Stm32f411System::new(None);
    let mut vectors = Vec::new();
    vectors.extend_from_slice(&0x2002_0000u32.to_le_bytes());
    vectors.extend_from_slice(&0x2000_0001u32.to_le_bytes());
    sys.bus_mut().load_flash(0, &vectors);
    let result = sys
        .load_elf(&elf32(40, 0x2000_0000, &0x2005u16.to_le_bytes(), 8))
        .unwrap();
    assert_eq!(result.bytes_loaded, 2);
    assert_eq!(sys.peek(0x2000_0000, 4), Some(0x2005));
    assert_eq!(sys.peek(0x2000_0004, 4), Some(0));
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 5);
}
