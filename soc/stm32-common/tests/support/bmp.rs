use mimop_cortex_m::debug::DebugExecution;
use mimop::arm::core_debug::*;
use mimop_stm32_common::bmp::{DapTarget, Target};
use mimop_bmp::serve;
#[test]
fn discovery_locked_array_and_sram_bkpt() {
    let mut sys = System::new(INIT);
    sys.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let mut out = vec![];
    let mut t = serve(
        Target::new(sys),
        &b"!HL0000000450000000#!Hd00ff0004#"[..],
        &mut out,
    )
    .unwrap();
    assert!(out.ends_with(b"&Kf0000000#"));
    let read = |t: &mut Target<System>, a| {
        let mut b = [0; 4];
        assert!(t.read(0, a, &mut b), "{a:x}");
        u32::from_le_bytes(b)
    };
    let write =
        |t: &mut Target<System>, a, v: u32| assert!(t.write(0, a, &v.to_le_bytes()), "{a:x}");
    assert_eq!(read(&mut t, FP_CTRL_ADDR) >> 4 & 15, COUNT);
    write(&mut t, DHCSR_ADDR, 0xa05f0003);
    write(&mut t, 0x08000100, 0);
    assert_eq!(read(&mut t, 0x08000100), !0);
    write(&mut t, 0x20000000, 0xbe00202a);
    write(&mut t, DCRDR_ADDR, 0x20000000);
    write(&mut t, DCRSR_ADDR, 0x1000f);
    write(&mut t, DHCSR_ADDR, 0xa05f0001);
    assert!(!t.poll());
    assert_ne!(read(&mut t, DFSR_ADDR) & 2, 0);
    write(&mut t, DCRSR_ADDR, 0);
    assert_eq!(read(&mut t, DCRDR_ADDR), 42);
}

#[test]
fn dhcsr_reports_sleep_until_the_core_halts() {
    let mut sys = System::new(INIT);
    // WFI, then a branch to itself.
    sys.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 0x30, 0xbf, 254, 231]);
    sys.reset().unwrap();
    let mut t = Target::new(sys);
    let status = |t: &mut Target<System>| {
        let mut b = [0; 4];
        assert!(t.read(0, DHCSR_ADDR, &mut b));
        u32::from_le_bytes(b) & (dhcsr::S_SLEEP | dhcsr::S_HALT)
    };
    let control = |t: &mut Target<System>, v: u32| {
        assert!(t.write(0, DHCSR_ADDR, &(DHCSR_DBGKEY | v).to_le_bytes()))
    };
    control(&mut t, 1);
    t.poll();
    assert_eq!(status(&mut t), dhcsr::S_SLEEP);
    control(&mut t, 3);
    assert_eq!(status(&mut t), dhcsr::S_HALT);
}

#[test]
#[ignore = "set STM32_ALGORITHMS to the directory of probe-rs 0.31 main array loader binaries"]
fn cmsis_loader() {
    let mut sys = System::new(INIT);
    sys.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    const DEST: u32 = 0x08004000;
    sys.bus_mut().load_flash(0x4000, &[0; 8]);
    sys.reset().unwrap();
    let mut t = Target::new(sys);
    let code = std::fs::read(
        std::path::PathBuf::from(std::env::var_os("STM32_ALGORITHMS").unwrap()).join(FILE),
    )
    .unwrap();
    let read = |t: &mut Target<System>, a| {
        let mut b = [0; 4];
        assert!(t.read(0, a, &mut b), "{a:x}");
        u32::from_le_bytes(b)
    };
    let write =
        |t: &mut Target<System>, a, v: u32| assert!(t.write(0, a, &v.to_le_bytes()), "{a:x}");
    let base = 0x20000020;
    write(&mut t, DHCSR_ADDR, 0xa05f0003);
    write(&mut t, base - 32, 0xbe00);
    for (i, b) in code.as_chunks::<4>().0.iter().enumerate() {
        assert!(t.write(0, base + i as u32 * 4, b));
    }
    let [init, erase, program, data] = ENTRY;
    let call = |t: &mut Target<System>, pc, r1, r2| {
        for (id, v) in [
            (0, DEST),
            (1, r1),
            (2, r2),
            (9, base + data),
            (13, 0x20002000),
            (14, base - 31),
            (15, base + pc),
        ] {
            write(t, DCRDR_ADDR, v);
            write(t, DCRSR_ADDR, 0x10000 | id);
        }
        write(t, DFSR_ADDR, 31);
        write(t, DHCSR_ADDR, 0xa05f0001);
        for _ in 0..30000 {
            if !t.poll() {
                break;
            }
        }
        write(t, DCRSR_ADDR, 15);
        assert_ne!(
            read(t, DFSR_ADDR) & 2,
            0,
            "call {pc:x}, stopped at {:x} {:?}",
            read(t, DCRDR_ADDR),
            t.system().halt_reason()
        );
        write(t, DCRSR_ADDR, 0);
        assert_eq!(read(t, DCRDR_ADDR), 0, "call {pc:x}");
    };
    call(&mut t, init, 0, 1);
    call(&mut t, erase, 0, 0);
    assert_eq!(read(&mut t, DEST), !0);
    call(&mut t, UNINIT, 0, 0);
    call(&mut t, init, 0, 2);
    let buf = 0x20001000;
    for i in 0..256 {
        write(&mut t, buf + 4 * i, 0x12340000 + i);
    }
    call(&mut t, program, 1024, buf);
    call(&mut t, UNINIT, 0, 0);
    for i in 0..256 {
        assert_eq!(read(&mut t, DEST + 4 * i), 0x12340000 + i);
    }
}

#[test]
fn framed_memory_stores_require_pg_and_complete_in_virtual_time() {
    use mimop_stm32_common::bmp::Machine;
    let mut sys = System::new(INIT);
    sys.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    sys.reset().unwrap();
    let (key, cr, pg, data) = match System::DEVICE {
        0x410 => (0x40022004u32, 0x40022010u32, 1u32, "abcd"),
        0x460 | 0x415 => (0x40022008, 0x40022014, 1, "abcd1234567890ab"),
        _ => (0x40023c04, 0x40023c10, 0x201, "abcd1234"),
    };
    let write = |addr, bytes: &str| {
        let n = bytes.len() / 2;
        let align = if n == 2 { 1 } else { 2 };
        format!("!AM000000000052{align:02x}{addr:08x}{n:08x}{bytes}#")
    };
    let read = format!("!Am00000000005208000100{:08x}#", data.len() / 2);
    let store = write(0x08000100, data);
    // Commands to a running target take time, so halt it to see the store in progress.
    let commands = [
        write(0xe000edf0, "03005fa0"),
        write(key, "23016745"),
        write(key, "ab89efcd"),
        write(cr, &format!("{:08x}", pg.swap_bytes())),
        store,
        read.clone(),
    ].concat();
    let mut out = vec![];
    let mut t = serve(Target::new(sys), commands.as_bytes(), &mut out).unwrap();
    assert_eq!(out, format!("&K0#&K0#&K0#&K0#&K0#&K{}#", "f".repeat(data.len())).as_bytes());
    assert!(!t.poll());
    t = serve(t, write(0xe000edf0, "01005fa0").as_bytes(), &mut out).unwrap();
    for _ in 0..3 {
        assert!(t.poll());
    }
    out.clear();
    serve(t, read.as_bytes(), &mut out).unwrap();
    assert_eq!(out, format!("&K{data}#").as_bytes());
}
