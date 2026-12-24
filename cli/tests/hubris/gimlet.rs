use super::{task_elf, task_entry, task_names};
use essiun_core::{board::MmioPolicy, exec_observe::ExecObserver, time::Tick};
use essiun_peripheral_ip::spi_nor::SpiNor;
use essiun_stm32h743::{
    Config, Package, Part,
    bus::QspiWiring,
    gpio::{
        Pad,
        PortId::{B, C, D, F, G},
        reg,
    },
    spi::{SpiDeviceModel, SpiId::Spi2},
    system::Stm32h743System,
};
use libtest_mimic::Failed;
use object::{Object, ObjectSymbol};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub app: String,
    pub output: String,
    ticks: u64,
}

// app/gimlet/base.toml and the rev F BSPs.
const REV_F: [(Pad, bool); 3] = [((G, 0), true), ((G, 1), false), ((G, 2), true)];
const V1P2_GOOD: Pad = (C, 6);
const V3P3_GOOD: Pad = (C, 7);
const FLASH_CLK: Pad = (F, 10);
const FLASH_CS: Pad = (G, 6);
const FLASH_IO: [Pad; 4] = [(F, 8), (F, 9), (F, 7), (F, 6)];
const HOST_MUX: Pad = (B, 1);
const FLASH_RESET_N: Pad = (B, 2);
const FLASH_SELECT: Pad = (G, 5);
const CDONE: Pad = (B, 4);
const CRESET: Pad = (D, 5);
const ICE40_CS: Pad = (B, 5);
const SCK: Pad = (B, 13);
const MOSI: Pad = (B, 15);
const MISO: Pad = (B, 14);

// This kernel has symbols but no DWARF. Task::post tests the Healthy tag as a u16.
const TASK_SIZE: usize = 0xa8;
const STATE: usize = 0x6c;
const HEALTHY: u16 = 0xffff;
const GENERATION: usize = 0x98;

struct Entries(Vec<(u32, String)>);
impl ExecObserver for Entries {
    fn retired(&mut self, _: u8, pc: u32, _: u64, _: u32) {
        if let Some(i) = self.0.iter().position(|(entry, _)| *entry == pc) {
            self.0.swap_remove(i);
        }
    }
}

fn symbol_range(elf: &[u8], name: &str) -> (u32, usize) {
    let file = object::File::parse(elf).unwrap();
    let sym = file
        .symbols()
        .find(|s| s.name().is_ok_and(|n| n.ends_with(name)))
        .unwrap_or_else(|| panic!("missing {name}"));
    (sym.address() as u32, sym.size() as usize)
}

pub fn run(dist: &Path, c: &Case) -> Result<(), Failed> {
    let zip = dist.join(format!("build-{}-image-default.zip", c.output));
    let kernel = std::fs::read(dist.join("kernel.elf"))?;
    let (table, size) = symbol_range(&kernel, "HUBRIS_TASK_TABLE_SPACE");
    let tasks = task_names(&zip);
    assert_eq!(tasks.len() * TASK_SIZE, size);
    let mut entries = Entries(
        tasks
            .iter()
            .map(|name| (task_entry(&zip, name) as u32, name.clone()))
            .collect(),
    );

    let mut s = Stm32h743System::with_config(Config {
        part: Part::H753,
        package: Package::Tfbga240,
        hse_hz: Some(8_000_000),
        hse_bypass: false,
        lse_hz: Some(32768),
    });
    s.set_mmio_policy(MmioPolicy::Strict);
    s.load_elf(&std::fs::read(dist.join("final.elf"))?)?;
    for ((port, pin), level) in
        REV_F
            .into_iter()
            .chain([(V1P2_GOOD, true), (V3P3_GOOD, true), (CDONE, false)])
    {
        s.bus_mut().gpio_mut(port).set_external(pin, Some(level));
    }
    for chip in [false, true] {
        s.attach_qspi_flash(
            QspiWiring {
                clk: FLASH_CLK,
                ncs: FLASH_CS,
                io: FLASH_IO,
                gates: vec![
                    (HOST_MUX, false),
                    (FLASH_RESET_N, true),
                    (FLASH_SELECT, chip),
                ],
            },
            SpiNor::w25q256jv(),
        );
    }
    // The register address advances even on reads. Echo samples MOSI without driving MISO.
    let mut attach = |model, miso| {
        s.attach_spi_device_routed(Spi2, model, Some(ICE40_CS), (SCK, Some(MOSI), miso))
    };
    let counter = attach(SpiDeviceModel::register_file(), Some(MISO));
    let tap = attach(SpiDeviceModel::echo(), None);

    let limit = Tick(c.ticks);
    while s.sys_clk_hz() != 400_000_000 {
        assert!(
            !s.is_halted() && s.current_tick() < limit,
            "PLL: {:?} {:?}",
            s.current_tick(),
            s.halt_reason()
        );
        s.run_until_clock_change(limit);
    }
    // stm32h7-startup allows 20 resets of 200 ms before measurement-handoff gives up.
    let result = super::symbol(&kernel, "HUBRIS_MEASUREMENT_RESULT");
    let words = [s.peek(result, 4).unwrap(), s.peek(result + 4, 4).unwrap()];
    eprintln!("RetryCountExceeded {words:x?} at {:?}", s.current_tick());
    assert_eq!(words, [4, 20]);

    // With CDONE low, ConfigDidNotComplete forces a second programming attempt.
    let mut high = false;
    let mut falls = 0;
    let mut last = None;
    let mut bytes = Vec::new();
    while falls < 2 {
        assert!(
            s.current_tick() < limit,
            "timeout after {} bytes",
            bytes.len()
        );
        assert!(s.step_one_observed(&mut entries), "{:?}", s.halt_reason());
        let next = s.bus().gpio(CRESET.0).config(reg::ODR) & (1 << CRESET.1) != 0;
        if high && !next {
            falls += 1;
        }
        high = next;
        if falls == 1 && high {
            let devices = s.spi_port(Spi2).devices();
            let SpiDeviceModel::RegisterFile { command, .. } = devices[counter].model else {
                unreachable!()
            };
            if command.is_some() && command != last {
                let SpiDeviceModel::Echo { previous } = devices[tap].model else {
                    unreachable!()
                };
                bytes.push(previous as u8);
            }
            last = command;
        }
    }

    assert!(!s.is_halted());
    assert!(entries.0.is_empty(), "missing {:?}", entries.0);
    let root = super::workspace_root(env!("CARGO_MANIFEST_DIR"));
    let expected = std::fs::read(root.join("third_party/hubris/drv/gimlet-seq-server/fpga.bin"))?;
    assert_eq!(bytes.len(), expected.len());
    for (i, (a, b)) in bytes.iter().zip(expected).enumerate() {
        assert_eq!(*a, b, "byte {i}");
    }
    // hf claims this buffer only after accepting the JEDEC ID. ClaimOnceCell::taken follows the buffer.
    let (block, len) = symbol_range(&task_elf(&zip, "hf"), "MEASUREMENT_BLOCK");
    assert_eq!(s.peek(block + len as u32 - 1, 1), Some(1));
    let (addr, len) = symbol_range(&kernel, "KERNEL_EPITAPH");
    let epitaph = s.bus().memory_slice(addr, len).unwrap();
    assert!(epitaph.iter().all(|b| *b == 0), "{epitaph:?}");
    let table = s.bus().memory_slice(table, size).unwrap();
    for (name, t) in tasks.iter().zip(table.chunks_exact(TASK_SIZE)) {
        let state = u16::from_le_bytes([t[STATE], t[STATE + 1]]);
        assert_eq!(state, HEALTHY, "{name}");
        assert_eq!(t[GENERATION], 0, "{name}");
    }
    assert!(s.lenient_mmio_warnings().is_empty());
    super::check_warning_kinds(
        &s.op_limit_warnings().join("\n"),
        "operating condition: ",
        "operating-limit",
        &["MPU region base not aligned to SIZE".into()],
    )?;
    Ok(())
}
