/* FreeRTOS under a steady load: a sampling task filters a block every 10 ms,
 * a logging task prints the result and the CPU load every 100 ms, and a
 * software timer toggles the LED. The core sleeps for the rest. */
#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "timers.h"

#define REG(a) (*(volatile uint32_t *)(a))
#define SIO_GPIO_OE_SET 0xd0000038u
#define SIO_GPIO_OUT_XOR 0xd0000028u
#define TIMER0_RAW 0x400b0028u
#define LED (1u << 25)

#define BLOCK 448
#define TAPS 64

void uart_init(void);
void uart_puts(const char *);
void uart_number(uint32_t);

static QueueHandle_t results;
static volatile uint32_t idle_us;

void assert_failed(const char *file, int line) {
    uart_puts("ASSERT "); uart_puts(file); uart_puts(":");
    uart_number((uint32_t)line); uart_puts("\n");
    for (;;) {}
}
static void fault(void) { uart_puts("FAULT\n"); for (;;) {} }
void HardFault_Handler(void) { fault(); }
void MemManage_Handler(void) { fault(); }
void BusFault_Handler(void) { fault(); }
void UsageFault_Handler(void) { fault(); }
void TIMER0_IRQ_0_Handler(void) { fault(); }
void SPARE_IRQ_0_Handler(void) { fault(); }
void SPARE_IRQ_1_Handler(void) { fault(); }
void SPARE_IRQ_2_Handler(void) { fault(); }
void SPARE_IRQ_3_Handler(void) { fault(); }
void vApplicationTickHook(void) {}

/* With PRIMASK set, WFI still wakes, and the end is read before the interrupt runs. */
void vApplicationIdleHook(void) {
    __asm volatile("cpsid i");
    uint32_t start = REG(TIMER0_RAW);
    __asm volatile("dsb\n wfi");
    idle_us += REG(TIMER0_RAW) - start;
    __asm volatile("cpsie i");
}

static float filter(uint32_t phase) {
    static float samples[BLOCK + TAPS];
    static float taps[TAPS];
    if (phase == 0)
        for (uint32_t i = 0; i < TAPS; ++i) taps[i] = 1.0f / TAPS;
    for (uint32_t i = 0; i < TAPS; ++i) samples[i] = samples[BLOCK + i];
    for (uint32_t i = 0; i < BLOCK; ++i)
        samples[TAPS + i] = (float)(int32_t)((phase + i * 37u) & 1023u) - 512.0f;
    float power = 0.0f;
    for (uint32_t i = 0; i < BLOCK; ++i) {
        float sum = 0.0f;
        for (uint32_t t = 0; t < TAPS; ++t) sum += samples[i + t] * taps[t];
        power += sum * sum;
    }
    return power / BLOCK;
}

static void sample_task(void *arg) {
    (void)arg;
    TickType_t wake = xTaskGetTickCount();
    for (uint32_t phase = 0;; phase += 101) {
        float power = filter(phase);
        configASSERT(xQueueSend(results, &power, 0) == pdPASS);
        vTaskDelayUntil(&wake, pdMS_TO_TICKS(10));
    }
}

static void log_task(void *arg) {
    (void)arg;
    uint32_t since = REG(TIMER0_RAW), idle = idle_us;
    for (;;) {
        float peak = 0.0f, power;
        for (uint32_t i = 0; i < 10; ++i) {
            configASSERT(xQueueReceive(results, &power, portMAX_DELAY) == pdPASS);
            if (power > peak) peak = power;
        }
        uint32_t now = REG(TIMER0_RAW), slept = idle_us;
        uint32_t busy = 1000u - (slept - idle) * 10u / ((now - since) / 100u);
        since = now; idle = slept;
        uart_puts("peak="); uart_number((uint32_t)peak);
        uart_puts(" load="); uart_number(busy); uart_puts("/1000\n");
    }
}

static void blink(TimerHandle_t timer) { (void)timer; REG(SIO_GPIO_OUT_XOR) = LED; }

int main(void) {
    uart_init();
    REG(0x40020000u + 0x3000u) = (1u << 23) | (1u << 6) | (1u << 9); /* TIMER0, IO, pads */
    while (~REG(0x40020008u) & ((1u << 23) | (1u << 6) | (1u << 9))) {}
    REG(0x400280ccu) = 5;    /* GPIO25: SIO */
    REG(0x40038068u) = 0x56; /* release the pad isolation */
    REG(SIO_GPIO_OE_SET) = LED;
    results = xQueueCreate(4, sizeof(float));
    TimerHandle_t timer = xTimerCreate("led", pdMS_TO_TICKS(500), pdTRUE, 0, blink);
    configASSERT(results && timer);
    configASSERT(xTimerStart(timer, 0) == pdPASS);
    configASSERT(xTaskCreate(sample_task, "sample", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(log_task, "log", 256, 0, 1, 0) == pdPASS);
    vTaskStartScheduler();
    for (;;) {}
}
