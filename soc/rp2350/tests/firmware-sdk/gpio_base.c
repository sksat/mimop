#include <stdio.h>
#include "pico/stdlib.h"
#include "hardware/pio.h"
#include "gpio_base.pio.h"

_Static_assert(!PICO_RP2350A && NUM_BANK0_GPIOS == 48, "requires RP2350B");

int main(void) {
    setup_default_uart();
    PIO pio;
    uint sm, offset;
    hard_assert(pio_set_gpio_base(pio0, 16) == PICO_OK);
    hard_assert(pio_claim_free_sm_and_add_program_for_gpio_range(
        &high_bank_program, &pio, &sm, &offset, 32, 16, true));
    hard_assert(pio_get_gpio_base(pio) == 16);
    puts("base 16");

    pio_gpio_init(pio, 32);
    pio_gpio_init(pio, 47);
    pio_sm_config c = high_bank_program_get_default_config(offset);
    sm_config_set_set_pins(&c, 32, 1);
    sm_config_set_in_pins(&c, 47);
    sm_config_set_in_pin_count(&c, 1);
    hard_assert(pio_sm_init(pio, sm, offset, &c) == PICO_OK);
    pio_sm_set_enabled(pio, sm, true);
    uint32_t sample = pio_sm_get_blocking(pio, sm);
    hard_assert(gpio_get(32));
    puts("out 32");
    hard_assert(sample == 1);
    puts("in 47");
    for (;;) tight_loop_contents();
}
