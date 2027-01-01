#include <stdio.h>
#include "pico/stdlib.h"
#include "hardware/pio.h"
#include "encodings.pio.h"
#include "amethyst.pio.h"

static bool run_words(const pio_program_t *program) {
    for (uint i = 0; i < program->length; ++i) {
        pio_sm_exec(pio1, 0, program->instructions[i]);
        if (pio_sm_is_exec_stalled(pio1, 0)) return false;
    }
    return true;
}

static bool amethyst(void) {
    pio_sm_config c = foo_program_get_default_config(0);
    sm_config_set_jmp_pin(&c, 10);
    pio_sm_init(pio1, 0, 0, &c);
    pio1->irq_force = 4;
    pio2->irq_force = 4;
    pio0->irq_force = 16;
    if (!run_words(&foo_program)) return false;
    if (pio0->irq != 8 || pio1->irq != 8 || pio2->irq != 8) return false;
    c = wibble3_program_get_default_config(0);
    pio_sm_init(pio1, 0, 0, &c);
    pio_sm_exec(pio1, 0, pio_encode_mov(pio_isr, pio_status));
    pio_sm_exec(pio1, 0, pio_encode_push(false, true));
    if (pio_sm_get(pio1, 0) != ~0u) return false;
    pio1->irq_force = 1;
    if (!run_words(&prev_next_program) || pio1->irq != 8) return false;
    return run_words(&python_program) && run_words(&wee_program);
}

int main(void) {
    setup_default_uart();
    PIO p = pio0;
    uint offset = pio_add_program(p, &encodings_program);
    pio_sm_config c = encodings_program_get_default_config(offset);
    sm_config_set_out_pins(&c, 0, 4);
    pio_sm_init(p, 0, offset, &c);
    uint word = pio_encode_set(pio_y, 5);
    pio_sm_put(p, 0, word);
    pio_sm_exec(p, 0, pio_encode_pull(false, true));
    pio_sm_exec(p, 0, pio_encode_mov(pio_x, pio_osr));
    pio_sm_exec(p, 0, pio_encode_mov(pio_osr, pio_null));
    pio_sm_set_enabled(p, 0, true);
    busy_wait_us_32(2);
    pio_sm_set_enabled(p, 0, false);
    pio_sm_exec(p, 0, pio_encode_mov(pio_isr, pio_osr));
    pio_sm_exec(p, 0, pio_encode_push(false, true));
    if (pio_sm_get(p, 0) == word && (p->dbg_padoe & 15) == 5)
        puts("encodings");
    gpio_init(10);
    if (amethyst()) puts("amethyst");
    for (;;) tight_loop_contents();
}
