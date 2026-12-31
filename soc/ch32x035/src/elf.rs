use super::*;
use object::{LittleEndian as LE, elf, read::elf::FileHeader};
pub const SRAM: u32 = 0x20000000;
pub fn flash_offset(a: u32) -> Option<usize> {
    let offset = a & !0x08000000;
    (offset < 62 * 1024).then_some(offset as usize)
}

impl System {
    /// Load a little-endian RV32 ELF at its physical addresses.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        Self::load_package(bytes, false).map(|(system, _)| system)
    }

    /// Select package wiring and report physical segment totals.
    pub fn load_package(
        bytes: &[u8],
        g8u6: bool,
    ) -> Result<(Self, mimop::board::LoadResult), String> {
        let h = elf::FileHeader32::<LE>::parse(bytes).map_err(|e| e.to_string())?;
        if h.e_machine.get(LE) != elf::EM_RISCV || !h.is_little_endian() || !h.is_class_32() {
            return Err("expected little endian ELF32 RISC-V".into());
        }
        let mut s = Self::default();
        let pc = h.e_entry.get(LE);
        s.bus.g8u6 = g8u6;
        let mut result = mimop::board::LoadResult {
            segments_loaded: 0,
            bytes_loaded: 0,
            entry_point: pc,
        };
        let mut executable = false;
        let mut loaded = vec![false; s.bus.flash.len()];
        for p in h.program_headers(LE, bytes).map_err(|e| e.to_string())? {
            if p.p_type.get(LE) != elf::PT_LOAD {
                continue;
            }
            let a = p.p_paddr.get(LE);
            let v = p.p_vaddr.get(LE);
            let len = p.p_filesz.get(LE) as usize;
            let size = p.p_memsz.get(LE) as usize;
            let off = p.p_offset.get(LE) as usize;
            let data = bytes
                .get(off..)
                .and_then(|b| b.get(..len))
                .ok_or("truncated LOAD")?;
            if size < len
                || !(flash_offset(v).is_some_and(|i| size <= s.bus.flash.len() - i)
                    || v.wrapping_sub(SRAM) as usize <= s.bus.ram.len().saturating_sub(size)
                        && size <= s.bus.ram.len())
            {
                return Err("bad LOAD VMA".into());
            }
            if let Some(start) = flash_offset(a) {
                let dst = s
                    .bus
                    .flash
                    .get_mut(start..start + len)
                    .ok_or("flash overflow")?;
                for (i, (out, &val)) in dst.iter_mut().zip(data).enumerate() {
                    if loaded[start + i] && *out != val {
                        return Err("conflicting flash aliases".into());
                    }
                    loaded[start + i] = true;
                    *out = val;
                }
            } else {
                let i = a.wrapping_sub(SRAM) as usize;
                s.bus
                    .ram
                    .get_mut(i..)
                    .and_then(|r| r.get_mut(..len))
                    .ok_or("bad LOAD address")?
                    .copy_from_slice(data);
            }
            result.segments_loaded += 1;
            result.bytes_loaded += len;
            executable |= p.p_flags.get(LE).contains(elf::PF_X)
                && (pc.wrapping_sub(v) as usize) < len
                && a == v;
        }
        if !executable || pc & 1 != 0 {
            return Err("invalid entry".into());
        }
        s.entry = pc;
        s.hart.pc = pc;
        Ok((s, result))
    }
}
