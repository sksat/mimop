//! Stable fingerprint of bytes actually loaded from an ELF32 firmware image.

fn word(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or("ELF field overflow")?;
    let field = bytes.get(offset..end).ok_or("truncated ELF field")?;
    Ok(u32::from_le_bytes(field.try_into().unwrap()))
}
fn half(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset.checked_add(2).ok_or("ELF field overflow")?;
    let field = bytes.get(offset..end).ok_or("truncated ELF field")?;
    Ok(u16::from_le_bytes(field.try_into().unwrap()))
}

/// FNV-1a 64 over PT_LOAD physical address, file size, file bytes, then entry point.
pub fn loaded_elf(bytes: &[u8]) -> Result<String, String> {
    if bytes.get(..6) != Some(&[0x7f, b'E', b'L', b'F', 1, 1]) {
        return Err("expected little-endian ELF32 firmware".into());
    }
    let phoff = word(bytes, 28)? as usize;
    let phentsize = half(bytes, 42)? as usize;
    let phnum = half(bytes, 44)? as usize;
    if phentsize < 32 {
        return Err("short ELF program header".into());
    }
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |data: &[u8]| {
        for &byte in data {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    };
    for i in 0..phnum {
        let offset = phoff
            .checked_add(i.checked_mul(phentsize).ok_or("ELF header overflow")?)
            .ok_or("ELF header overflow")?;
        bytes
            .get(offset..offset.checked_add(phentsize).ok_or("ELF header overflow")?)
            .ok_or("truncated ELF program header")?;
        if word(bytes, offset)? != 1 {
            continue;
        }
        let size = word(bytes, offset + 16)? as usize;
        if size == 0 {
            continue;
        }
        let file_offset = word(bytes, offset + 4)? as usize;
        let segment = bytes
            .get(
                file_offset
                    ..file_offset
                        .checked_add(size)
                        .ok_or("ELF segment overflow")?,
            )
            .ok_or("truncated ELF segment")?;
        feed(&(word(bytes, offset + 12)? as u64).to_le_bytes());
        feed(&(size as u64).to_le_bytes());
        feed(segment);
    }
    feed(&(word(bytes, 24)? as u64).to_le_bytes());
    Ok(format!("{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loaded_bytes_only() {
        let mut elf = vec![0; 120];
        elf[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1]);
        elf[24..28].copy_from_slice(&0x1234_u32.to_le_bytes());
        elf[28..32].copy_from_slice(&52_u32.to_le_bytes());
        elf[42..44].copy_from_slice(&32_u16.to_le_bytes());
        elf[44..46].copy_from_slice(&1_u16.to_le_bytes());
        elf[52..56].copy_from_slice(&1_u32.to_le_bytes());
        elf[56..60].copy_from_slice(&100_u32.to_le_bytes());
        elf[64..68].copy_from_slice(&0x8000_u32.to_le_bytes());
        elf[68..72].copy_from_slice(&3_u32.to_le_bytes());
        elf[100..103].copy_from_slice(b"abc");
        let expected = loaded_elf(&elf).unwrap();
        assert_eq!(expected, "209526688c2a21c0");
        elf[110] = 99; // Section or symbol data is outside PT_LOAD.
        assert_eq!(loaded_elf(&elf).unwrap(), expected);
        elf[101] = b'X';
        assert_ne!(loaded_elf(&elf).unwrap(), expected);
    }
}
