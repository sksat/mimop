#include <stdio.h>
#include "pico/stdlib.h"
#include "hardware/irq.h"
#include "hardware/pio.h"
#include "pio_v1.pio.h"

static void check(bool ok, const char *name) {
    if (!ok) {
        printf("failed %s\n", name);
        for (;;) tight_loop_contents();
    }
    puts(name);
}

#define PROBE(pio, label) pio_sm_exec(pio, 0, probe_program.instructions[probe_offset_##label])

static void phase(bool restart) {
    uint lo = pio_add_program(pio0, &low_block_program);
    uint hi = pio_add_program(pio2, &high_block_program);
    pio_sm_config c = pio_get_default_sm_config();
    sm_config_set_clkdiv_int_frac8(&c, 512, 0);
    pio_sm_init(pio0, 0, lo, &c);
    pio_sm_init(pio2, 0, hi, &c);
    if (restart) {
        // Skew one divider before the first instruction is due.
        pio_sm_set_enabled(pio0, 0, true);
        pio_sm_set_enabled(pio2, 0, true);
        pio_sm_clkdiv_restart(pio2, 0);
        pio_clkdiv_restart_sm_multi_mask(pio0, 1, 1, 0);
    } else {
        pio_enable_sm_multi_mask_in_sync(pio0, 1, 1, 0);
    }
    busy_wait_us_32(20);
    pio_set_sm_multi_mask_enabled(pio0, 1, 1, 0, false);
    check(pio_interrupt_get(pio2, 0) && pio_interrupt_get(pio0, 1),
          restart ? "restart" : "sync");
    pio_interrupt_clear(pio2, 0);
    pio_interrupt_clear(pio0, 1);
    pio_remove_program(pio0, &low_block_program, lo);
    pio_remove_program(pio2, &high_block_program, hi);
}

static void links(void) {
    phase(false);
    phase(true);
    pio_sm_exec(pio0, 0, low_block_program.instructions[0]);
    check(pio_interrupt_get(pio2, 0), "irq prev");
    pio_sm_exec(pio2, 0, high_block_program.instructions[1]);
    check(pio_interrupt_get(pio0, 1), "irq next");
    PROBE(pio0, prev_flag);
    check(!pio_interrupt_get(pio2, 0), "wait prev");
    PROBE(pio2, next_flag);
    check(!pio_interrupt_get(pio0, 1), "wait next");
}

static void pins_and_storage(void) {
    for (uint pin = 8; pin <= 11; ++pin) pio_gpio_init(pio1, pin);
    pio_sm_config c = pio_get_default_sm_config();
    sm_config_set_jmp_pin(&c, 7);
    sm_config_set_in_pins(&c, 10);
    sm_config_set_in_pin_count(&c, 1);
    sm_config_set_out_pins(&c, 8, 2);
    sm_config_set_mov_status(&c, STATUS_IRQ_SET, 6);
    pio_sm_init(pio1, 0, 0, &c);
    PROBE(pio1, offset_pin);
    bool stalled_low = pio_sm_is_exec_stalled(pio1, 0);
    sm_config_set_jmp_pin(&c, 8);
    pio_sm_init(pio1, 0, 0, &c);
    PROBE(pio1, offset_pin);
    check(stalled_low && !pio_sm_is_exec_stalled(pio1, 0), "jmppin");
    PROBE(pio1, sample);
    pio_sm_exec(pio1, 0, pio_encode_push(false, true));
    check(pio_sm_get_blocking(pio1, 0) == 1, "in_count");
    pio_sm_exec(pio1, 0, pio_encode_mov_not(pio_pins, pio_null));
    PROBE(pio1, drive);
    check(gpio_get(8) && gpio_get(9), "pindirs");

    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_TXPUT);
    pio_sm_set_config(pio1, 0, &c);
    pio_sm_exec(pio1, 0, pio_encode_set(pio_x, 21));
    pio_sm_exec(pio1, 0, pio_encode_mov(pio_isr, pio_x));
    PROBE(pio1, store);
    check(pio1->rxf_putget[0][2] == 21, "put");

    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_TXGET);
    pio_sm_set_config(pio1, 0, &c);
    pio1->rxf_putget[0][2] = 2;
    PROBE(pio1, load);
    pio_sm_exec(pio1, 0, pio_encode_mov(pio_pins, pio_osr));
    check(!gpio_get(8) && gpio_get(9), "get");

    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_PUTGET);
    pio_sm_set_config(pio1, 0, &c);
    PROBE(pio1, store);
    PROBE(pio1, load);
    pio_sm_exec(pio1, 0, pio_encode_mov(pio_pins, pio_osr));
    check(gpio_get(8) && !gpio_get(9), "scratch");

    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_NONE);
    pio_sm_set_config(pio1, 0, &c);
    PROBE(pio1, flag);
    pio_sm_exec(pio1, 0, pio_encode_push(false, true));
    uint32_t clear = pio_sm_get_blocking(pio1, 0);
    pio_sm_exec(pio1, 0, pio_encode_irq_set(false, 6));
    PROBE(pio1, flag);
    pio_sm_exec(pio1, 0, pio_encode_push(false, true));
    check(clear == 0 && pio_sm_get_blocking(pio1, 0) == UINT32_MAX, "status");
    pio_interrupt_clear(pio1, 6);
}

static volatile uint seen[2];

static void record(uint line) {
    for (uint flag = 4; flag <= 7; ++flag) {
        if (pio_interrupt_get(pio1, flag)) {
            pio_interrupt_clear(pio1, flag);
            seen[line] |= 1u << flag;
        }
    }
}

static void line0(void) { record(0); }
static void line1(void) { record(1); }

static void interrupts(uint line) {
    uint irq = pio_get_irq_num(pio1, line);
    irq_set_exclusive_handler(irq, line ? line1 : line0);
    irq_set_enabled(irq, true);
    for (uint flag = 4; flag <= 7; ++flag) {
        enum pio_interrupt_source source = pis_interrupt0 + flag;
        pio_set_irqn_source_enabled(pio1, line, source, true);
        pio_sm_exec(pio1, 0, pio_encode_irq_set(false, flag));
        while (!(seen[line] & (1u << flag))) tight_loop_contents();
        pio_set_irqn_source_enabled(pio1, line, source, false);
    }
    irq_set_enabled(irq, false);
    check(seen[line] == 0xf0, line ? "irq1 4-7" : "irq0 4-7");
}

int main(void) {
    setup_default_uart();
    uint version = (pio0->dbg_cfginfo & PIO_DBG_CFGINFO_VERSION_BITS) >> PIO_DBG_CFGINFO_VERSION_LSB;
    check(version == PICO_PIO_VERSION && version == 1, "version");
    links();
    pins_and_storage();
    interrupts(0);
    interrupts(1);
    for (;;) tight_loop_contents();
}
