use super::Ram;
use object::{Object, ObjectSegment, ObjectSymbol};

pub fn load(data: &[u8]) -> Result<(Ram, u32, u32), String> {
    let file = object::File::parse(data).map_err(|e| e.to_string())?;
    if file.format() != object::BinaryFormat::Elf
        || file.architecture() != object::Architecture::Riscv32
        || file.is_64()
    {
        return Err("expected ELF32 EM_RISCV".into());
    }
    let mut ram = Ram::new();
    for seg in file.segments() {
        let addr = seg.address() as u32;
        let size = seg.size() as usize;
        if size > 16 * 1024 * 1024 {
            return Err("segment too large".into());
        }
        let bytes = seg.data().map_err(|e| e.to_string())?;
        ram.load(addr, bytes);
        for i in bytes.len()..size {
            ram.bytes.insert(addr + i as u32, 0);
        }
    }
    let tohost = file
        .symbols()
        .find(|s| s.name().ok() == Some("tohost"))
        .ok_or("missing tohost")?
        .address() as u32;
    Ok((ram, file.entry() as u32, tohost))
}
