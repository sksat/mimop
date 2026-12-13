use essiun_core::bus::BusAccessor;

pub fn check(cpu: &mut impl BusAccessor<()>, base: u32, size: u32) {
    let end = base + size;
    let words: [u32; 16] = core::array::from_fn(|i| 0x1122_3344 + i as u32);
    for n in [1, 2, 16] {
        for start in [base, end - 4 * n as u32] {
            assert!(cpu.write_words_fast(&(), start, &words[..n]));
            for (i, &word) in words[..n].iter().enumerate() {
                let addr = start + 4 * i as u32;
                assert_eq!(cpu.read32(&(), addr), Ok(word));
                cpu.write32(&(), addr, !word).unwrap();
            }
            let mut out = [0; 16];
            assert!(cpu.read_words_fast(&(), start, &mut out[..n]));
            assert_eq!(out[..n], words.map(|word| !word)[..n]);
        }

        // A declined transfer must leave even the in-range prefix untouched.
        let start = end - 4 * (n as u32 - 1);
        let mut out = [0xdead_beef; 16];
        assert!(!cpu.read_words_fast(&(), start, &mut out[..n]));
        assert_eq!(out, [0xdead_beef; 16]);
        assert!(!cpu.write_words_fast(&(), start, &words[..n]));
        for (i, &word) in words[..n].iter().enumerate() {
            assert_eq!(cpu.read32(&(), end - 4 * (n - i) as u32), Ok(!word));
        }
    }
}
