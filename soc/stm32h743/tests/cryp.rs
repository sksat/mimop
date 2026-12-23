mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::{Part, system::Stm32h743System as System};
const C: u32 = 0x48021000;
#[test]
fn combined_deadline_and_hpre() {
    let mut b = Bus::with_part(Part::H753, None, false);
    w(&mut b, R + 0xdc, 48);
    w(&mut b, C + 1024, 0x40084);
    w(&mut b, C + 1032, 256);
    w(&mut b, C, 0x8020);
    for _ in 0..4 {
        w(&mut b, C + 8, 0)
    }
    b.sync(Tick(10));
    w(&mut b, R + 24, 8);
    assert_eq!(b.next_event(), Some(Tick(18)));
    b.sync(Tick(18));
    assert_eq!(r(&mut b, C + 12), 0x66e94bd4);
    assert_eq!(b.next_event(), Some(Tick(90)));
    w(&mut b, R + 0x84, 16);
    w(&mut b, R + 0x84, 0);
    assert_eq!(r(&mut b, C + 4), 3);
}
#[test]
fn dma_backpressure_irq_and_restore() {
    for config in [0x5401, 0x5401 | 1 << 21 | 1 << 23, 0x1401] {
        let mut s = program_on(System::with_part(Part::H753, None), &[0xe7fe]);
        s.bus_mut().load_flash(95 * 4, &0x08000201u32.to_le_bytes());
        s.bus_mut().load_flash(0x200, &0xe7feu16.to_le_bytes());
        for (a, v) in [
            (R + 0xdc, 16),
            (R + 0xd8, 3),
            (C, 0x8020),
            (C + 16, 3),
            (0x40020800, 76),
            (0x40020804, 77),
        ] {
            s.cpu_write32(a, v).unwrap()
        }
        let offset = u32::from(config == 0x1401);
        for i in 0..2 {
            let d = 0x40020010 + i * 24;
            for (a, v) in [
                (d + 4, 24),
                (d + 8, C + 8 + i * 4),
                (d + 12, 0x24000000 + i * 256 + offset),
                (d + 20, 7),
                (d, config | ((1 - i) << 6)),
            ] {
                s.cpu_write32(a, v).unwrap()
            }
            if i == 0 {
                s.run_until(Tick(40));
                assert_eq!(s.cpu_read32(C + 4), Ok(12));
                s.cpu_write32(0xe000e108, 1 << 15).unwrap();
                s.cpu_write32(C + 20, 2).unwrap();
                s.run_until(Tick(60));
                assert_eq!(s.snapshot().scs.icsr & 511, 95);
            }
        }
        let mut copy = s.fork().unwrap();
        s.run_until(Tick(160));
        for _ in 0..100 {
            assert!(copy.step_one())
        }
        assert!(s.save_state().unwrap() == copy.save_state().unwrap());
        assert_eq!(
            s.bus().memory_slice(0x24000150 + offset, 4).unwrap(),
            0x66e94bd4u32.to_le_bytes()
        );
        assert!(!s.bus().irq_line(79));
    }
}
#[test]
fn sleep_and_stop() {
    use essiun_stm32h743::{gpio::PortId, sleep::PowerState};
    for (deep, lpen) in [(false, true), (false, false), (true, true)] {
        let mut s = program_on(System::with_part(Part::H753, None), &[0xbf30, 0xe7fe]);
        for (a, v) in [
            (R + 0xe0, 1),
            (0x58020000, 0),
            (0x58000000, 1),
            (0x58000080, 1),
            (0xe000e100, 64),
            (0xe000ed10, u32::from(deep) * 4),
            (R + 0xdc, 16),
            (R + 0x104, u32::from(lpen) * 16),
            (C + 20, 2),
            (C, 0x8020),
            (C + 8, 0),
            (C + 8, 0),
            (C + 8, 0),
            (C + 8, 0),
        ] {
            s.cpu_write32(a, v).unwrap()
        }
        s.run_until(Tick(100));
        assert_eq!(
            s.snapshot().power,
            if deep {
                PowerState::Stop
            } else {
                PowerState::Sleep
            }
        );
        assert_eq!(s.bus().irq_line(79), lpen && !deep);
        let mut copy = s.fork().unwrap();
        copy.bus_mut()
            .gpio_mut(PortId::A)
            .set_external(0, Some(true));
        copy.run_until(Tick(104));
        assert_eq!(copy.bus().irq_line(79), lpen && !deep);
        copy.run_until(Tick(200));
        assert!(copy.bus().irq_line(79));
    }
}
#[test]
fn reserved_modes_and_missing_context_halt() {
    for (cr, reason) in [
        (0x8300, "KEYSIZE"),
        (0x88010, "ALGOMODE"),
        (0xa8000, "initialization"),
    ] {
        let mut b = Bus::with_part(Part::H753, None, false);
        w(&mut b, R + 0xdc, 16);
        w(&mut b, C, cr);
        halt(&mut b, reason)
    }
}

#[test]
fn crypto_dma_rejects_unaligned_words() {
    for (request, par) in [(76, C + 8), (77, C + 12), (78, C + 1028)] {
        for (fifo, config) in [(7, 0x5401), (0, 0x1401), (7, 0x5401 | 1 << 18)] {
            let mut s = program_on(System::with_part(Part::H753, None), &[0xe7fe]);
            let d = 0x40020010;
            let dbm = config & (1 << 18) != 0;
            for (a, v) in [
                (R + 0xdc, 48),
                (R + 0xd8, 3),
                (C, 0x8020),
                (C + 16, 3),
                (C + 1024, 0x400a4),
                (C + 1024, 0x420a8),
                (0x40020800, request),
                (d + 4, 1),
                (d + 8, par),
                (d + 12, 0x24000000 + u32::from(!dbm)),
                (d + 16, 0x24000101),
                (d + 20, fifo),
            ] {
                s.cpu_write32(a, v).unwrap();
            }
            if request == 77 {
                for _ in 0..4 {
                    s.cpu_write32(C + 8, 0).unwrap();
                }
                s.run_until(Tick(20));
            }
            s.cpu_write32(d, config | u32::from(request != 77) << 6)
                .unwrap();
            halt(
                s.bus_mut(),
                "unsupported: DMA memory address is not aligned to MSIZE",
            );
            assert_eq!(r(s.bus_mut(), d + 4), 1);
        }
    }
}
