use super::*;
use proptest::prelude::*;

fn traffic(
    programs: [[u8; 6]; 3],
    bases: [bool; 3],
    div: [u16; 3],
    dual: bool,
    irq: bool,
    rx: bool,
) -> Rp2350System {
    let mut s = parked();
    enable_pads(&mut s, &[0, 16, 47]);
    handlers(&mut s, dual);
    // STR TXF0, LDR RXF0, B back.
    s.bus
        .sram_mut()
        .load(0x2000_0000, &[8, 0x60, 10, 0x69, 0xfc, 0xe7]);
    for core in [&mut s.core0, &mut s.core1] {
        let CpuCore::Arm(cpu) = core else {
            unreachable!()
        };
        cpu.reg.r[0] = 0xa5;
        cpu.reg.r[1] = PIO0_BASE + PIO_TXF0;
    }
    s.set_external_gpio_input(0x8000_0001_0001);
    for (i, base) in [PIO0_BASE, PIO1_BASE, PIO2_BASE].into_iter().enumerate() {
        let shift = if bases[i] { 16 } else { 0 };
        set_funcsel(&mut s, shift + 16 + i as u32, FUNCSEL_PIO0 + i as u8);
        sysbus_write32(&mut s, base + 0x168, shift);
        if irq {
            sysbus_write32(&mut s, base + 0x170, 0x300);
        }
        let b = s.periph.pio_blocks_mut().into_iter().nth(i).unwrap();
        b.clkdiv[0].int = div[i];
        b.sm_config[0].set_base = 16 + i as u8;
        b.sm_config[0].set_count = 1;
        b.instr_mem[0] = if i == 2 { 0xc018 } else { 0xc008 };
        let ops = [
            0xc019, 0xc009, 0xc048, 0xc058, 0x20c8, 0x20d8, 0xc038, 0xe081, 0xe001, 0xe000, 0x80a0,
            0x8020, 0xa0c0, 0xa022, 0x4001, 0x6001,
        ];
        for (word, op) in b.instr_mem[1..7].iter_mut().zip(programs[i]) {
            *word = ops[usize::from(op & 15)];
        }
        b.set_ctrl(1, Tick(0));
    }
    let (src, dst, dreq) = if rx {
        (PIO1_BASE + PIO_RXF0, 0x2000_3000, 12)
    } else {
        (0x2000_3000, PIO1_BASE + PIO_TXF0, 8)
    };
    program_ch0_m2m(
        &mut s,
        src,
        dst,
        8,
        CTRL_EN | CTRL_DATA_SIZE_WORD | (dreq << 17),
    );
    s
}

fn compare_linked(batch: &mut Rp2350System, reference: &mut Rp2350System) {
    compare_execution(batch, reference);
    assert_eq!(batch.irq_lines, reference.irq_lines);
    assert_eq!(batch.resolved_gpio, reference.resolved_gpio);
    assert_eq!(batch.resolved_gpio_hi, reference.resolved_gpio_hi);
    for (a, b) in batch
        .periph
        .pio_blocks_mut()
        .into_iter()
        .zip(reference.periph.pio_blocks_mut())
    {
        assert_eq!(
            postcard::to_allocvec(a).unwrap(),
            postcard::to_allocvec(b).unwrap()
        );
    }
    assert_eq!(
        postcard::to_allocvec(&batch.dma).unwrap(),
        postcard::to_allocvec(&reference.dma).unwrap()
    );
    for (a, b) in [
        (&batch.nvic0, &reference.nvic0),
        (&batch.nvic1, &reference.nvic1),
    ] {
        assert_eq!(
            postcard::to_allocvec(a).unwrap(),
            postcard::to_allocvec(b).unwrap()
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn linked_batch_matches_every_prefix(
        programs in any::<[[u8; 6]; 3]>(),
        bases in any::<[bool; 3]>(),
        div in prop::array::uniform3(1u16..=5),
        dual in any::<bool>(),
        irq in any::<bool>(),
        rx in any::<bool>(),
        ns in any::<u8>(),
        grants in any::<u32>(),
    ) {
        let make = || {
            let mut s = traffic(programs, bases, div, dual, irq, rx);
            for i in 0..3 {
                let nsp = u32::from((ns >> i) & 1) << 1;
                sysbus_write32(&mut s, 0x4006_004c + 4 * i, 0xacce_00fc | nsp);
            }
            sysbus_write32(&mut s, 0x4006_000c, grants);
            sysbus_write32(&mut s, 0x4006_0010, !grants);
            s
        };
        let mut reference = make();
        for tick in 1..=24 {
            assert!(reference.step_one());
            let mut batch = make();
            batch.run_until(Tick(tick));
            compare_linked(&mut batch, &mut reference);
        }
    }
}

#[test]
fn linked_batch_matches_partitioned_runs() {
    use proptest::test_runner::{Config, TestRunner};
    use std::cell::Cell;

    let batched = Cell::new(0);
    let cases = (
        any::<[[u8; 6]; 3]>(),
        any::<[bool; 3]>(),
        prop::array::uniform3(1u16..=5),
        any::<bool>(),
        any::<bool>(),
        prop::array::uniform12(1u64..384),
    );
    TestRunner::new(Config::with_cases(24))
        .run(&cases, |(programs, bases, div, dual, rx, mut cuts)| {
            cuts.sort_unstable();
            for irq in [false, true] {
                let make = || traffic(programs, bases, div, dual, irq, rx);
                let mut batch = make();
                let mut reference = make();
                for end in cuts.into_iter().chain([384]) {
                    while reference.current_tick().0 < end {
                        assert!(reference.step_one());
                    }
                    batch.run_until(Tick(end));
                    compare_linked(&mut batch, &mut reference);
                }
                if !irq {
                    batched.set(batched.get() + batch.batched_ticks());
                }
            }
            Ok(())
        })
        .unwrap();
    assert!(batched.get() > 0);
}
