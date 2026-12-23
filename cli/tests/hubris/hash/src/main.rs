#![no_std]
#![no_main]

use drv_stm32h7_hash::Hash;
use drv_stm32xx_sys_api::{Peripheral, Sys};
use stm32h7::stm32h753::HASH;
use userlib::task_slot;

include!(concat!(env!("OUT_DIR"), "/notifications.rs"));
task_slot!(SYS, sys);

#[repr(C)]
struct Results {
    digests: [[u8; 32]; 2],
    done: u32,
}

#[unsafe(no_mangle)]
static mut HASH_RESULTS: Results = Results {
    digests: [[0; 32]; 2],
    done: 0,
};

#[unsafe(export_name = "main")]
fn main() -> ! {
    let sys = Sys::from(SYS.get_task_id());
    sys.enter_reset(Peripheral::Hash);
    sys.disable_clock(Peripheral::Hash);
    sys.enable_clock(Peripheral::Hash);
    sys.leave_reset(Peripheral::Hash);

    // Only this task owns the HASH registers.
    let mut hash =
        Hash::new(unsafe { &*HASH::ptr() }, notifications::HASH_IRQ_MASK);
    for i in 0..2 {
        let input: [u8; 192] = core::array::from_fn(|j| (64 * i + j) as u8);
        let mut digest = [0; 32];
        hash.init_sha256().unwrap();
        hash.update_exact(&input[..64]).unwrap();
        hash.update_exact(&input[64..]).unwrap();
        hash.finalize_sha256(&mut digest).unwrap();
        unsafe {
            (&raw mut HASH_RESULTS.digests[i]).write_volatile(digest);
        }
    }
    // The host may read both digests as soon as it sees this marker.
    unsafe {
        (&raw mut HASH_RESULTS.done).write_volatile(1);
    }
    loop {
        userlib::sys_recv_notification(0);
    }
}
