struct Cleanup(std::path::PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn tiny_native_runs() {
    let out = std::env::temp_dir().join(format!("essiun-icount-test-{}", std::process::id()));
    let _cleanup = Cleanup(out.clone());
    if let Err(e) = essiun_icount::workloads::build_all(&out) {
        if e.contains("missing toolchain") {
            eprintln!("skipping: {e}");
            return;
        }
        panic!("{e}");
    }
    for id in essiun_icount::workloads::ids() {
        let amount = if id.contains("millis_compute") {
            64_000
        } else {
            2_000
        };
        let result = essiun_icount::workloads::run(&id, &out, amount, 1000).unwrap();
        assert!(result.ticks > 0, "{id}");
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
    }
}
