//! Small dependency-free profiling loop. Usage: step_loop WORKLOAD --steps N.
use mimop_core::bus::MockBus;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list") {
        println!("alu32 rp2350 mixed16 loadstore trap amo nocache bitmanip zcmp irq");
        return;
    }
    let workload = args.get(1).map(String::as_str).unwrap_or("alu32");
    let steps = args
        .windows(2)
        .find(|w| w[0] == "--steps")
        .and_then(|w| w[1].parse::<usize>().ok())
        .unwrap_or(1_000_000);
    let mut bus = MockBus::new(0, 4096);
    let words: &[u32] = match workload {
        "alu32" | "rp2350" | "nocache" => &[0x00150513, 0x00250513, 0x00354513, 0xff5ff06f],
        "mixed16" => &[0x05050505, 0xbff51505],
        "loadstore" => &[0x00052583, 0x00158593, 0x00b52023, 0xff5ff06f],
        "trap" => &[0x00000073, 0xffdff06f],
        "irq" => &[0x00000013, 0xffdff06f],
        "amo" => &[0x00b525af, 0xffdff06f],
        "bitmanip" => &[0x60051513, 0x60b55533, 0x40b57533, 0xff5ff06f],
        "zcmp" => &[0xbe42b842],
        _ => panic!("unknown workload: {workload}"),
    };
    for (i, w) in words.iter().enumerate() {
        bus.load((i * 4) as u32, &w.to_le_bytes());
    }
    if workload == "trap" {
        // csrrs t0,mepc,x0; addi t0,t0,4; csrrw x0,mepc,t0; mret
        for (i, w) in [0x341022f3u32, 0x00428293, 0x34129073, 0x30200073]
            .iter()
            .enumerate()
        {
            bus.load(0x100 + (i * 4) as u32, &w.to_le_bytes());
        }
    }
    if workload == "irq" {
        for (i, w) in [0xbe40d573u32, 0x30200073].iter().enumerate() {
            bus.load(0x100 + (i * 4) as u32, &w.to_le_bytes());
        }
    }
    let cfg = if workload == "rp2350" {
        Hazard3Config::rp2350(0)
    } else {
        Hazard3Config::default()
    };
    let mut hart = Hart::new(cfg);
    if workload == "trap" {
        hart.csr_write_debug(0x305, 0x100);
    }
    if workload == "irq" {
        hart.csr_write_debug(0x305, 0x100);
        hart.csr_write_debug(0x304, 0x800);
        hart.csr_write_debug(0xbe0, 1 << 16);
        hart.csr_write_debug(0x300, 8);
        hart.set_irq(0, true);
    }
    if workload == "amo" {
        hart.set_reg(10, 0x200);
        hart.set_reg(11, 1);
        bus.load(0x200, &0u32.to_le_bytes());
    }
    if workload == "loadstore" {
        hart.set_reg(10, 0x200);
        bus.load(0x200, &0u32.to_le_bytes());
    }
    if workload == "zcmp" {
        hart.set_reg(2, 0x200);
    }
    let mut cache = DecodeCache::new();
    for _ in 0..steps {
        if workload == "nocache" {
            cache = DecodeCache::new()
        }
        hart.step(&mut bus, &(), &mut cache);
    }
    println!("{} {} a0={:#010x}", workload, steps, hart.reg(10));
}
