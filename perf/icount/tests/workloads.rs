#[test]
fn tiny_native_runs() {
    let out = std::env::temp_dir().join(format!("essiun-icount-test-{}", std::process::id()));
    if let Err(e) = essiun_icount::workloads::build_all(&out) {
        if e.contains("missing toolchain") {
            eprintln!("skipping: {e}");
            return;
        }
        panic!("{e}");
    }
    for id in essiun_icount::workloads::ids() {
        assert!(
            essiun_icount::workloads::run(&id, &out, 2000, 1000)
                .unwrap()
                .0
                > 0,
            "{id}"
        );
    }
}
