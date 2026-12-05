#[test]
fn tiny_native_runs() {
    let out = essiun_testkit::scratch::ScratchDir::new("icount-test");
    if let Err(e) = essiun_icount::workloads::build_all(out.path()) {
        if e.contains("missing toolchain") || e.contains("missing FreeRTOS-Kernel submodule") {
            essiun_testkit::toolchain::require_toolchain_or_skip(&e);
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
        let warmup = if matches!(
            id.as_str(),
            "rp2350/dualcore_compute/run_until"
                | "rp2350/dualcore_pio/run_until"
                | "rp2350/freertos/run_until"
                | "rp2040/dma_uart_tx_loop/run_until"
                | "rp2350/dma_uart_tx_loop/run_until"
                | "rp2350/dma_memcpy_loop/run_until"
        ) {
            essiun_icount::workloads::WARMUP
        } else {
            1000
        };
        let result = essiun_icount::workloads::run(&id, out.path(), amount, warmup).unwrap();
        if id.contains("dma_uart_tx_loop")
            || id == "rp2350/dma_memcpy_loop/run_until"
            || matches!(
                id.as_str(),
                "rp2040/pio_uart_tx/run_until" | "rp2040/pio_ws2812/run_until"
            )
        {
            eprintln!(
                "{id}: {:.2}% {}",
                result.path.ratio_pct(),
                result.path.counter
            );
        }
        assert!(result.ticks > 0, "{id}");
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
    }
}
