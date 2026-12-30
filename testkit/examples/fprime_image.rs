//! Build the F Prime test deployment for a board and print the directory with
//! `zephyr.elf` and `dictionary.json` (used by scripts/fprime-gds.sh).
use mimop_testkit::{
    fprime::{FprimeEnv, judge::Manifest},
    os_layer::workspace_root,
};

fn main() -> Result<(), String> {
    let cli = workspace_root(env!("CARGO_MANIFEST_DIR")).join("mimop");
    let cases =
        std::fs::read_to_string(cli.join("tests/fprime/cases.toml")).map_err(|e| e.to_string())?;
    let boards = toml::from_str::<Manifest>(&cases)
        .map_err(|e| e.to_string())?
        .boards;
    let name = std::env::args().nth(1).unwrap_or_default();
    let Some(board) = boards.get(&name) else {
        let known: Vec<_> = boards.keys().map(String::as_str).collect();
        return Err(format!("board {name:?}: use one of {}", known.join(", ")));
    };
    let files = FprimeEnv::detect(cli.to_str().ok_or("non-UTF-8 path")?)?
        .build(board, &cli.join("tests/fprime/deployment"));
    println!("{}", files.elf.parent().unwrap().display());
    Ok(())
}
