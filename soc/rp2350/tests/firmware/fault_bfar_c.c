/* Fault step F2 E2E: a gcc-compiled HardFault handler reading BFAR.
 *
 * `run()` stores to 0x70000010 — an address with no bus slave on the
 * RP2350 — with BusFault disabled (the reset state), so the precise
 * BusFault escalates to HardFault. The assembly shim `HardFault_Handler`
 * (fault_bfar_c_startup.s) passes the stacked frame to `hardfault_c`,
 * which records CFSR, BFAR (only meaningful while CFSR.BFARVALID is set)
 * and HFSR, W1C-clears them and skips the faulting 16- or 32-bit store.
 * Outputs live at fixed SRAM addresses.
 */
#include <stdint.h>

#define SCB_CFSR (*(volatile uint32_t *)0xE000ED28u)
#define SCB_HFSR (*(volatile uint32_t *)0xE000ED2Cu)
#define SCB_BFAR (*(volatile uint32_t *)0xE000ED38u)
#define CFSR_BFARVALID (1u << 15)

#define OUT ((volatile uint32_t *)0x2003F800u)
enum {
    OUT_COUNT,
    OUT_CFSR,
    OUT_BFAR,
    OUT_HFSR,
    OUT_CFSR_AFTER,
    OUT_RESUMED,
};

void hardfault_c(uint32_t *frame)
{
    uint32_t cfsr = SCB_CFSR;
    OUT[OUT_COUNT] += 1;
    OUT[OUT_CFSR] = cfsr;
    OUT[OUT_BFAR] = (cfsr & CFSR_BFARVALID) ? SCB_BFAR : 0xFFFFFFFFu;
    OUT[OUT_HFSR] = SCB_HFSR;
    SCB_CFSR = cfsr;          /* W1C */
    SCB_HFSR = SCB_HFSR;
    OUT[OUT_CFSR_AFTER] = SCB_CFSR;
    /* Skip the faulting instruction (32-bit if hw1[15:11] >= 0b11101). */
    uint16_t hw1 = *(volatile uint16_t *)frame[6];
    frame[6] += ((hw1 >> 11) >= 0x1Du) ? 4u : 2u;
}

void run(void)
{
    *(volatile uint32_t *)0x70000010u = 0x1234u;
    OUT[OUT_RESUMED] = 0x600Du;
}
