/* GPIOC operations come from pico-sdk 2.3.1 hardware/gpio_coproc.h.
 * Register read-backs match the SIO twin's r4-r12 and lr contract.
 */
#include "hardware/platform_defs.h"
#include "hardware/gpio_coproc.h"

volatile uint32_t gpioc_readbacks[10];

void gpioc_run(void) {
    gpioc_lo_oe_put(0xff);
    gpioc_hi_oe_set(0x0f);
    gpioc_bit_oe_set(25);
    gpioc_lo_out_put(0x55);
    gpioc_lo_out_xor(0x0f);
    gpioc_lo_out_set(0x100);
    gpioc_lo_out_clr(0x2);
    gpioc_hi_out_put(0x3);
    gpioc_hilo_out_xor(0x80ull | (4ull << 32));
    gpioc_bit_out_set(25);
    gpioc_bit_out_xor(2);
    gpioc_bit_out_clr(4);
    gpioc_bit_out_put(34, false);
    gpioc_bit_out_set2(5, false);
    gpioc_bit_out_clr2(6, true);
    gpioc_bit_out_xor2(35, true);
    gpioc_index_out_set(1, 0x10);
    gpioc_index_out_clr(0, 0x08);
    gpioc_index_oe_xor(0, 0x80);
    gpioc_hilo_oe_clr(0x40ull | (1ull << 32));
    gpioc_bit_oe_put(3, false);
    gpioc_bit_oe_xor(7);
    gpioc_bit_oe_clr(33);
    gpioc_bit_oe_set2(32, true);
    gpioc_hi_oe_xor(0x2);

    uint64_t out = gpioc_hilo_out_get();
    uint64_t in = gpioc_hilo_in_get();
    gpioc_readbacks[0] = gpioc_lo_out_get();
    gpioc_readbacks[1] = gpioc_hi_out_get();
    gpioc_readbacks[2] = gpioc_lo_oe_get();
    gpioc_readbacks[3] = gpioc_hi_oe_get();
    gpioc_readbacks[4] = (uint32_t)out;
    gpioc_readbacks[5] = (uint32_t)(out >> 32);
    gpioc_readbacks[6] = (uint32_t)in;
    gpioc_readbacks[7] = (uint32_t)(in >> 32);
    gpioc_readbacks[8] = gpioc_lo_in_get();
    gpioc_readbacks[9] = gpioc_hi_in_get();
}
