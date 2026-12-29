//! Print the cached Zephyr ELF path. Exit 77 for missing prerequisites.
use mimop_testkit::zephyr::{ZephyrBuild, ZephyrEnv};

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let board = args.next().ok_or("missing Zephyr board")?;
    let app = args.next().ok_or("missing application")?;
    let env = ZephyrEnv::detect(env!("CARGO_MANIFEST_DIR")).unwrap_or_else(|reason| {
        eprintln!("{reason}");
        std::process::exit(77);
    });
    let elf = env.build(&ZephyrBuild {
        board: &board,
        app: &app,
        cmake_args: &args.collect::<Vec<_>>(),
        extra_inputs: &[],
    });
    println!("{}", elf.display());
    Ok(())
}
