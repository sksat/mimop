# Chip revision and errata instruction counts

One release run per workload using the same firmware before the behaviour changes and at `539eefe2`. Counts include process startup. They measure retired user instructions, not elapsed time. Positive percentages mean more instructions.

```sh
perf stat -e instructions:u target/release/mimop-icount run --workload "$id" --fw-dir "$fw"
```

## atmega328p

| Workload | Before | After | Change |
|---|---:|---:|---:|
| `atmega328p/blink/run_until` | 93,046,408 | 93,052,878 | +0.007% |
| `atmega328p/timer0_irq/run_until` | 398,370,439 | 398,670,122 | +0.075% |
| `atmega328p/timer1_irq/run_until` | 398,907,133 | 399,207,123 | +0.075% |
| `atmega328p/millis_compute/run_until` | 132,134,334 | 132,141,770 | +0.006% |
| `atmega328p/adc_compute/run_until` | 199,311,445 | 199,322,347 | +0.005% |
| `atmega328p/blink/step_one` | 218,837,978 | 218,860,552 | +0.010% |
| Total | 1,440,607,737 | 1,441,254,792 | +0.045% |

## rp2040

| Workload | Before | After | Change |
|---|---:|---:|---:|
| `rp2040/blink_simple/run_until` | 67,711,589 | 67,779,405 | +0.100% |
| `rp2040/blink_toggle/run_until` | 107,312,728 | 107,380,346 | +0.063% |
| `rp2040/arith_loop/run_until` | 138,541,619 | 138,610,405 | +0.050% |
| `rp2040/pwm_fade/run_until` | 152,383,205 | 152,451,020 | +0.045% |
| `rp2040/decode_thrash/run_until` | 514,430,977 | 514,498,683 | +0.013% |
| `rp2040/timer_irq/run_until` | 67,787,043 | 67,854,676 | +0.100% |
| `rp2040/pio_blink/run_until` | 68,294,722 | 68,483,569 | +0.277% |
| `rp2040/pio_ws2812/run_until` | 45,313,756 | 45,502,305 | +0.416% |
| `rp2040/pio_uart_tx/run_until` | 15,900,287 | 16,088,836 | +1.186% |
| `rp2040/dma_ws2812/run_until` | 178,563,359 | 178,775,464 | +0.119% |
| `rp2040/dma_blocks2/run_until` | 18,325,340 | 18,343,387 | +0.098% |
| `rp2040/dma_blocks4/run_until` | 58,325,108 | 58,431,341 | +0.182% |
| `rp2040/dma_scatter/run_until` | 861,418,074 | 862,749,782 | +0.155% |
| `rp2040/dma_memcpy_loop/run_until` | 540,679,889 | 540,766,920 | +0.016% |
| `rp2040/dma_uart_tx_loop/run_until` | 138,128,638 | 138,207,768 | +0.057% |
| `rp2040/dualcore_compute/run_until` | 266,371,984 | 266,456,275 | +0.032% |
| `rp2040/dualcore_pio/run_until` | 573,944,413 | 574,180,364 | +0.041% |
| `rp2040/dualcore_idle/run_until` | 168,924,338 | 168,992,545 | +0.040% |
| `rp2040/dualcore_contention/run_until` | 369,859,367 | 369,927,022 | +0.018% |
| `rp2040/dualcore_pio_uart/run_until` | 16,061,245 | 16,249,601 | +1.173% |
| `rp2040/dualcore_fifo_wait/run_until` | 86,382,092 | 86,579,959 | +0.229% |
| `rp2040/dma_pio_uart/run_until` | 61,519,337 | 61,708,401 | +0.307% |
| `rp2040/timer_busy_wait/run_until` | 38,544,149 | 38,612,753 | +0.178% |
| `rp2040/timer_busy_wait64/run_until` | 51,788,135 | 51,856,469 | +0.132% |
| `rp2040/blink_toggle/step_one` | 212,869,081 | 212,877,449 | +0.004% |
| `rp2040/arith_loop/step_one` | 224,273,817 | 224,281,099 | +0.003% |
| `rp2040/cold_code/run_until` | 186,148,589 | 186,217,134 | +0.037% |
| `rp2040/mpu_loop/run_until` | 436,945,687 | 437,013,837 | +0.016% |
| `rp2040/mpu_loop/step_one` | 408,457,475 | 408,464,981 | +0.002% |
| Total | 6,075,206,043 | 6,079,341,796 | +0.068% |

## rp2350

| Workload | Before | After | Change |
|---|---:|---:|---:|
| `rp2350/blink_sio/run_until` | 14,843,671 | 14,877,838 | +0.230% |
| `rp2350/blink_sio_mpu/run_until` | 19,729,993 | 19,764,003 | +0.172% |
| `rp2350/block_thrash/run_until` | 329,734,225 | 329,742,442 | +0.002% |
| `rp2350/call_thrash/run_until` | 191,068,093 | 191,075,477 | +0.004% |
| `rp2350/h3_compute/run_until` | 138,200,389 | 140,410,862 | +1.599% |
| `rp2350/h3_poll/run_until` | 25,585,182 | 18,499,441 | -27.695% |
| `rp2350/h3_wfi/run_until` | 1,261,846 | 1,284,415 | +1.789% |
| `rp2350/arith_loop/run_until` | 153,627,233 | 153,635,411 | +0.005% |
| `rp2350/pwm_fade/run_until` | 108,727,863 | 108,735,490 | +0.007% |
| `rp2350/fp_loop/run_until` | 177,451,559 | 177,458,758 | +0.004% |
| `rp2350/freertos/run_until` | 136,698,865 | 139,975,003 | +2.397% |
| `rp2350/multiword_loop/run_until` | 176,400,336 | 176,408,017 | +0.004% |
| `rp2350/pio_blink/run_until` | 45,190,336 | 45,198,301 | +0.018% |
| `rp2350/pio_ws2812/run_until` | 35,982,924 | 36,013,839 | +0.086% |
| `rp2350/pio_uart_tx/run_until` | 5,483,820 | 5,500,134 | +0.297% |
| `rp2350/dma_ws2812/run_until` | 131,789,942 | 131,864,369 | +0.056% |
| `rp2350/dma_memcpy_loop/run_until` | 109,076,871 | 109,187,304 | +0.101% |
| `rp2350/dma_uart_tx_loop/run_until` | 104,122,784 | 104,188,005 | +0.063% |
| `rp2350/dualcore_compute/run_until` | 324,919,598 | 325,272,753 | +0.109% |
| `rp2350/dualcore_pio/run_until` | 387,942,302 | 388,295,968 | +0.091% |
| `rp2350/dualcore_block_thrash/run_until` | 615,217,888 | 615,225,512 | +0.001% |
| `rp2350/dualcore_idle/run_until` | 1,304,710 | 1,311,449 | +0.517% |
| `rp2350/blink_sio/step_one` | 290,644,189 | 290,660,822 | +0.006% |
| `rp2350/arith_loop/step_one` | 308,012,462 | 308,018,654 | +0.002% |
| `rp2350/fp_loop/step_one` | 368,782,504 | 368,789,713 | +0.002% |
| Total | 4,201,799,585 | 4,201,393,980 | -0.010% |
