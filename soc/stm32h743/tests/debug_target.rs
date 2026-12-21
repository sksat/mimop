mod common;
use common::program;
use essiun_core::debug::DebugTarget;
const PC: u32 = 0x08000100;
const FLASH_END: u32 = 0x081fffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[test]
fn registers() {
    let mut s = program(&[0xbf00]);
    assert_eq!(s.register_count(), 96);
    for (id, v, want) in [
        (64, 42, 42),
        (95, 11, 11),
        (33, u32::MAX, 0xf7c0009f),
        (20, 0x81, 0x80),
        (21, 1, 1),
        (22, 255, 7),
        (15, PC + 1, PC),
    ] {
        assert!(s.write_register(0, id, v));
        assert_eq!(s.read_register(0, id), Some(want));
    }
}
#[test]
fn probe_reads() {
    let mut s = program(&[0xe7fe]);
    for a in [
        0xe000ed00, 0xe000ed90, 0xe000ed78, 0xe000ed80, 0xe0001000, 0xe000ef40, 0xe000ef50,
    ] {
        let expected = s.cpu_read32(a).unwrap();
        if a == 0xe000ed00 {
            assert_eq!(expected, 0x411fc271);
        }
        let mut b = [0; 4];
        assert_eq!(s.read_memory_mut(a, &mut b), 4);
        assert_eq!(u32::from_le_bytes(b), expected);
    }
    let mut b = [0; 2];
    assert_eq!(s.read_memory_mut(0xe000ed01, &mut b), 2);
    assert_eq!(b, [0xc2, 0x1f]);
    let mut fp = [0; 4];
    assert_eq!(s.read_memory_mut(0xe0002000, &mut fp), 4);
    assert_eq!(u32::from_le_bytes(fp), 0x10000080);
}
#[test]
fn sized_nvic_writes() {
    let mut s = program(&[0xe7fe]);
    assert_eq!(s.write_memory(0xe000e401, &[0x80]), 1);
    assert_eq!(s.write_memory(0xe000e402, &[0x90, 0xa0]), 2);
    assert_eq!(s.cpu_read32(0xe000e400), Ok(0xa0908000));
}

#[test]
fn probe_consumes_usart_data() {
    use essiun_stm32h743::usart::{
        UsartId::Usart3,
        bit::{CR1_RE, CR1_UE},
        reg,
    };
    let mut s = program(&[0xe7fe]);
    common::serial(&mut s, CR1_UE | CR1_RE);
    assert!(s.inject_rx(Usart3, 42));
    let mut b = [0; 4];
    assert_eq!(s.read_memory_mut(common::U + reg::RDR, &mut b), 4);
    assert_eq!(u32::from_le_bytes(b), 42);
    assert_eq!(s.cpu_read32(common::U + reg::ISR).unwrap() & (1 << 5), 0);
}
