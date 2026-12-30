use std::{fmt::Write, path::Path};
fn assets(dir: &Path, out: &mut String) {
    for entry in dir.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assets(&path, out)
        } else {
            let key = path
                .strip_prefix("web-ui")
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            writeln!(
                out,
                "({key:?},include_bytes!({:?})),",
                path.canonicalize().unwrap()
            )
            .unwrap();
        }
    }
}
fn main() {
    println!("cargo:rerun-if-changed=web-ui");
    let mut out = String::from("&[");
    let dir = Path::new("web-ui");
    if dir.exists() {
        assets(dir, &mut out)
    }
    out.push(']');
    std::fs::write(
        Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("assets.rs"),
        out,
    )
    .unwrap();
}
