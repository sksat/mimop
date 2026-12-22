mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::usart::UsartId::Usart3;

#[test]
fn arithmetic_poll_tx_and_sleep_irq() {
    for case in 0..3 {
        let s = match case {
            0 => program(&[0x3001, 0xe7fd]),
            1 => {
                // TDR write followed by a TC poll on ISR bit 6.
                let mut s = program(&[0x60c1, 0x6802, 0x0652, 0xd5fc, 0xe7fa]);
                serial(&mut s, 9);
                s.cpu_mut().r[..2].copy_from_slice(&[U + 28, 65]);
                s
            }
            _ => {
                let mut s = program(&[0xbf30, 0x2301, 0xe7fe]);
                serial(&mut s, 37);
                s.cpu_write32(0xe000e104, 128).unwrap();
                s.cpu_mut().r[..2].copy_from_slice(&[U + 36, 0x24000000]);
                s.bus_mut()
                    .load_flash(0x200, &[2, 0x68, 10, 0x60, 0x70, 0x47]);
                assert!(s.bus_mut().usart_mut(Usart3).push_rx(42, Tick(19)));
                s
            }
        };
        let mut reference = s.fork().unwrap();
        for _ in 0..5000 {
            assert!(reference.step_one());
        }
        let expected = reference.save_state().unwrap();
        for chunk in [7, 317, 5000] {
            let mut b = s.fork().unwrap();
            while b.current_tick() < Tick(5000) {
                b.run_until(Tick((b.current_tick().0 + chunk).min(5000)));
                assert!(!b.is_halted(), "{:?}", b.halt_reason());
            }
            assert_eq!(b.snapshot(), reference.snapshot());
            assert!(
                b.save_state().unwrap() == expected,
                "case {case}, chunk {chunk}"
            );
            if chunk == 5000 {
                match case {
                    0 => assert_eq!(b.cpu().r[0], 2500),
                    1 => {
                        assert!(b.poll_ff_ticks() > 3000);
                        // TE starts with an idle frame. TC polling adds a gap after each byte.
                        assert_eq!(
                            b.take_tx(Usart3).iter().map(|f| f.data).collect::<Vec<_>>(),
                            [65; 3]
                        );
                    }
                    _ => {
                        assert!(b.sleep_ff_ticks() > 900);
                        assert_eq!(b.peek(0x24000000, 4), Some(42));
                        assert_eq!(b.cpu().r[3], 1);
                    }
                }
            }
        }
    }
}

#[test]
fn mdio_busy_poll() {
    let mut s = program(&[0x6802, 0x07d2, 0xd4fc, 0xe7fe]);
    let a = 0x40028200;
    s.cpu_write32(R + 0xd8, 1 << 15).unwrap();
    s.cpu_write32(a, 0x2040d).unwrap();
    s.cpu_mut().r[0] = a;
    let mut reference = s.fork().unwrap();
    for _ in 0..10000 {
        assert!(reference.step_one());
    }
    s.run_until(Tick(10000));
    assert!(s.poll_ff_ticks() > 3000);
    assert_eq!(s.snapshot(), reference.snapshot());
    assert!(s.save_state().unwrap() == reference.save_state().unwrap());
}
