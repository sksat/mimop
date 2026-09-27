/* Fault step F1 E2E: a gcc-compiled HardFault handler written in C.
 *
 * `run()` executes an undefined instruction with UsageFault disabled (the
 * reset state), so the UNDEFINSTR UsageFault escalates to HardFault. The
 * assembly shim `HardFault_Handler` (fault_c_startup.s) passes the stacked
 * frame to `hardfault_c`, which records CFSR (32-bit and UFSR 16-bit
 * views), HFSR and the stacked PC, clears UFSR with a halfword W1C store and
 * HFSR with a word W1C store, and skips the 16-bit UDF so `run()` resumes.
 * Outputs live at fixed SRAM addresses (the minimal linker script has no
 * .bss placement).
 */
#include <stdint.h>

#define SCB_CFSR (*(volatile uint32_t *)0xE000ED28u)
#define SCB_UFSR (*(volatile uint16_t *)0xE000ED2Au)
#define SCB_HFSR (*(volatile uint32_t *)0xE000ED2Cu)

#define OUT ((volatile uint32_t *)0x2003F800u)
enum {
    OUT_COUNT,
    OUT_CFSR,
    OUT_UFSR,
    OUT_HFSR,
    OUT_PC,
    OUT_CFSR_AFTER,
    OUT_HFSR_AFTER,
    OUT_RESUMED,
    OUT_FAULT_ADDR,
};

void hardfault_c(uint32_t *frame)
{
    OUT[OUT_COUNT] += 1;
    OUT[OUT_CFSR] = SCB_CFSR;
    OUT[OUT_UFSR] = SCB_UFSR;
    OUT[OUT_HFSR] = SCB_HFSR;
    OUT[OUT_PC] = frame[6];
    SCB_UFSR = 0xFFFFu;       /* halfword W1C: UFSR only */
    SCB_HFSR = SCB_HFSR;      /* W1C whatever is set */
    OUT[OUT_CFSR_AFTER] = SCB_CFSR;
    OUT[OUT_HFSR_AFTER] = SCB_HFSR;
    frame[6] += 2;            /* skip the 16-bit UDF */
}

extern void fault_here(void);

void run(void)
{
    OUT[OUT_FAULT_ADDR] = (uint32_t)(uintptr_t)&fault_here & ~1u;
    __asm__ volatile(
        ".global fault_here\n"
        ".type fault_here, %%function\n"
        "fault_here:\n"
        "    udf #7\n" ::: "memory");
    OUT[OUT_RESUMED] = 0x600Du;
}
