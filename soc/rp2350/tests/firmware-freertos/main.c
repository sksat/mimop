/* RP2350 scheduler and exception integration fixture. */
#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "semphr.h"
#include "timers.h"
#include "markers.h"
struct markers test_markers __attribute__((section(".markers"), used));
#define FAIL test_markers.fail
#define DONE test_markers.done
#define IDLE test_markers.idle
#define MILESTONE_COUNT test_markers.milestone_count
#define MILESTONES test_markers.milestones
void uart_init(void);
void uart_puts(const char *);
void uart_number(uint32_t);
void timer0_ack(void);
void timer0_alarm_after(uint32_t us);
void timer0_enable_alarm_irq(void);
static void line(const char *tag, uint32_t n) {
    uart_puts(tag); uart_number(n); uart_puts(" t=");
    uart_number(xTaskGetTickCount()); uart_puts("\n");
}
void assert_failed(const char *file, int line_number) {
    uint32_t hash = 0;
    for (const char *p = file; *p; ++p) hash = hash * 33u + (uint8_t)*p;
    FAIL = 0x80000000u | ((hash & 0x7fffu) << 16) | (line_number & 0xffff);
    uart_puts("ASSERT "); uart_puts(file); uart_puts(":");
    uart_number((uint32_t)line_number); uart_puts("\n");
    for (;;) {}
}
void HardFault_Handler(void) {
    FAIL = 0x48415244u;
    uart_puts("HARDFAULT\n");
    for (;;) {}
}
void MemManage_Handler(void) { FAIL = 0x4d454d46u; uart_puts("MEMFAULT\n"); for (;;) {} }
void BusFault_Handler(void) { FAIL = 0x42555346u; uart_puts("BUSFAULT\n"); for (;;) {} }
#define R(a) (*(volatile uint32_t *)(a))
static volatile uint32_t overflow_stack_top;
static void overflow_case1_done(void) __attribute__((noreturn));
static void overflow_case2_done(void) __attribute__((noreturn));
__attribute__((used)) void usage_fault_body(uint32_t exc_return, uint32_t *frame) {
    uint32_t cfsr = R(0xe000ed28u);
    uint32_t limit; __asm volatile("mrs %0, psplim" : "=r"(limit));
    uint32_t armed = test_markers.stkof_armed;
    if (!(exc_return & 16u) || !(cfsr & (1u << 20)) || !limit ||
        (armed != 1 && armed != 2)) {
        FAIL = 0x55534546u; uart_puts("USAGEFAULT\n"); for (;;) {}
    }
    R(0xe000ed28u) = 1u << 20;
    if (armed == 1) {
        test_markers.stkof1_cfsr = cfsr;
        test_markers.stkof1_psplim = limit;
        frame[6] = (uint32_t)overflow_case1_done & ~1u;
    } else {
        uint32_t *fresh = (uint32_t *)((overflow_stack_top - 64u) & ~7u);
        test_markers.stkof2_cfsr = cfsr;
        test_markers.stkof2_psp = (uint32_t)frame;
        test_markers.stkof2_psplim = limit;
        test_markers.stkof2_irq_at_fault = test_markers.spare3_count;
        /* Disarm so any later STKOF is reported as an unexpected fault. */
        test_markers.stkof_armed = 3;
        for (unsigned i = 0; i < 8; ++i) fresh[i] = 0;
        fresh[6] = (uint32_t)overflow_case2_done & ~1u;
        fresh[7] = 0x01000000u;
        __asm volatile("msr psp, %0" :: "r"(fresh) : "memory");
    }
}
__attribute__((naked)) void UsageFault_Handler(void) {
    __asm volatile("mov r0, lr\n mrs r1, psp\n b usage_fault_body");
}
static QueueHandle_t queue;
static SemaphoreHandle_t mutex;
static TimerHandle_t demo_timer;
static TaskHandle_t notified;
static volatile uint32_t counter;
static volatile uint32_t ready;
static void milestone(void) {
    uint32_t index = MILESTONE_COUNT;
    if (index < 8) {
        MILESTONES[index] = xTaskGetTickCount();
        MILESTONE_COUNT = index + 1;
    }
}
void vApplicationIdleHook(void) {
    IDLE++;
    __asm volatile("wfi");
}
void vApplicationTickHook(void) {
    uint32_t tick_index = test_markers.tick_count;
    if (tick_index < 32) test_markers.tick_edges[tick_index] = xTaskGetTickCountFromISR();
    test_markers.tick_count = tick_index + 1;
    if (xTaskGetTickCountFromISR() & 1u) {
        float result;
        __asm volatile("vmov s0, %1\n vadd.f32 s1, s0, s0\n vmov %0, s1"
                       : "=t"(result) : "r"(1.0f) : "s0", "s1");
        test_markers.tick_fp = result;
    }
    if (notified && xTaskGetTickCountFromISR() == 7) {
        BaseType_t wake = pdFALSE;
        vTaskNotifyGiveFromISR(notified, &wake);
        portYIELD_FROM_ISR(wake);
    }
}
static void task_a(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < 4; ++i) {
        if (i) milestone();
        line("A ", i);
        uint32_t v = i + 1;
        configASSERT(xQueueSend(queue, &v, 0) == pdPASS);
        configASSERT(xSemaphoreTake(mutex, portMAX_DELAY) == pdPASS);
        counter++;
        configASSERT(xSemaphoreGive(mutex) == pdPASS);
        vTaskDelay(3);
    }
    ready |= 1;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void task_b(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < 3; ++i) {
        line("B ", i);
        configASSERT(xSemaphoreTake(mutex, portMAX_DELAY) == pdPASS);
        counter++;
        configASSERT(xSemaphoreGive(mutex) == pdPASS);
        vTaskDelay(5);
    }
    ready |= 2;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void consumer(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < 4; ++i) {
        uint32_t v;
        configASSERT(xQueueReceive(queue, &v, portMAX_DELAY) == pdPASS);
        line("Q ", v);
    }
    ready |= 4;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void notification(void *arg) {
    (void)arg;
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    milestone();
    line("N ", 1);
    ready |= 8;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void timer_callback(TimerHandle_t timer) {
    (void)timer;
    static uint32_t n;
    milestone();
    line("T ", ++n);
}

static SemaphoreHandle_t irq_sem;
#define irq_count test_markers.irq_count
#define irq_masked_violation test_markers.irq_masked_violation
#define fp_bad test_markers.fp_bad
#define fp_iters test_markers.fp_iters
void TIMER0_IRQ_0_Handler(void) {
    timer0_ack();
    uint32_t bp; __asm volatile("mrs %0, basepri" : "=r"(bp)); if (bp != 0) irq_masked_violation++;
    irq_count++;
    BaseType_t wake = pdFALSE;
    xSemaphoreGiveFromISR(irq_sem, &wake);
    if (irq_count < 5) timer0_alarm_after(1500);
    portYIELD_FROM_ISR(wake);
}
static void irq_task(void *arg) {
    (void)arg;
    timer0_enable_alarm_irq();
    timer0_alarm_after(1500);
    for (uint32_t i = 0; i < 5; ++i) {
        configASSERT(xSemaphoreTake(irq_sem, portMAX_DELAY) == pdPASS);
        line("I ", irq_count);
    }
    ready |= 16;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void fp_task(void *arg) {
    uint32_t id = (uint32_t)arg;
    float base = id ? 1000.0f : 2000.0f;
    TickType_t start = xTaskGetTickCount();
    while (xTaskGetTickCount() - start < 6) {
        float v;
        __asm volatile(
            "vmov s16, %1\n vadd.f32 s17, s16, s16\n vmov s0, %1\n vadd.f32 s1, s0, s0\n"
            "mov r0, #200\n1: subs r0, #1\n bne 1b\n"
            "vadd.f32 s2, s1, s17\n vsub.f32 %0, s2, s16\n"
            : "=t"(v) : "r"(base) : "r0", "s0", "s1", "s2", "s16", "s17");
        if (v != base * 3.0f) fp_bad++;
        base += 1.0f;
        fp_iters[id]++;
    }
    ready |= 32u << id;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void log_event(uint32_t event) {
    uint32_t n = test_markers.log_count;
    if (n < 8) test_markers.log[n] = event;
    test_markers.log_count = n + 1;
}
void SPARE_IRQ_0_Handler(void) {
    uint32_t bp;
    __asm volatile("mrs %0, basepri" : "=r"(bp));
    test_markers.high_basepri = bp;
    test_markers.high_count++;
    log_event(1);
}
void SPARE_IRQ_1_Handler(void) {
    test_markers.low_count++;
    log_event(4);
}
void SPARE_IRQ_2_Handler(void) {
    test_markers.ceiling_count++;
    log_event(3);
}
void SPARE_IRQ_3_Handler(void) { test_markers.spare3_count++; }
static void check_basepri(void) {
    R(0xe000e42cu) = (0x30u << 24) | (0x10u << 16);
    /* NVIC IPR12 byte lanes 2/3 set IRQ46/47; IPR13 byte 0 sets IRQ48. */
    R(0xe000e430u) = 0x20u;
    R(0xe000e104u) = (7u << 14);
    taskENTER_CRITICAL();
    /* NVIC ISPR1 bits 14..16 pend IRQ46..48 inside the ceiling. */
    R(0xe000e204u) = (7u << 14);
    __asm volatile("dsb\n isb" ::: "memory");
    configASSERT(test_markers.high_count == 1 && test_markers.high_basepri == 0x20);
    configASSERT(test_markers.low_count == 0 && test_markers.ceiling_count == 0);
    log_event(2);
    taskEXIT_CRITICAL();
    __asm volatile("dsb\n isb" ::: "memory");
    configASSERT(test_markers.low_count == 1 && test_markers.ceiling_count == 1);
    log_event(5);
    uart_puts("BASEPRI "); uart_number(test_markers.high_basepri);
    uart_puts(" LOG ");
    for (uint32_t i = 0; i < test_markers.log_count; ++i) uart_number(test_markers.log[i]);
    uart_puts("\n");
}
static void overflow_case1_done(void) {
    test_markers.stkof_armed = 2;
    /* Addresses depend on the build path (__FILE__ in configASSERT moves
     * ucHeap), so the transcript prints only layout-independent values; the
     * harness checks the absolute PSPLIM against the TCB. */
    uart_puts("STKOF 1 "); uart_number(test_markers.stkof1_cfsr); uart_puts("\n");
    uint32_t limit; __asm volatile("mrs %0, psplim" : "=r"(limit));
    /* A legal SP write leaves fewer than eight words for exception stacking. */
    __asm volatile("add r0, %0, #16\n mov sp, r0" :: "r"(limit) : "r0", "memory");
    /* NVIC IPR13 byte lane 1, ISER1/ISPR1 bit 17: spare IRQ49. */
    R(0xe000e434u) = 0x30u << 8;
    R(0xe000e104u) = 1u << 17;
    R(0xe000e204u) = 1u << 17;
    __asm volatile("dsb\n isb" ::: "memory");
    FAIL = 0x53544b32u; for (;;) {}
}
static void overflow_case2_done(void) {
    uart_puts("STKOF 2 "); uart_number(test_markers.stkof2_cfsr);
    uart_puts(" "); uart_number(test_markers.stkof2_psp - test_markers.stkof2_psplim);
    uart_puts(" IRQ "); uart_number(test_markers.spare3_count); uart_puts("\n");
    test_markers.stkof_done = 1;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void overflow_task(void *arg) {
    (void)arg;
    uint32_t sp; __asm volatile("mov %0, sp" : "=r"(sp));
    overflow_stack_top = sp;
    test_markers.stkof_tcb = (uint32_t)xTaskGetCurrentTaskHandle();
    test_markers.stkof_armed = 1;
    /* MOV SP below PSPLIM must fault before SP changes (ARMv8-M STKOF). */
    __asm volatile("mov r0, sp\n sub.w r0, r0, #4096\n mov sp, r0" ::: "r0", "memory");
    FAIL = 0x53544b31u; for (;;) {}
}
static void finish(void *arg) {
    (void)arg;
    for (;;) {
        if (ready == 127 && xTaskGetTickCount() >= 17) break;
        vTaskDelay(1);
    }
    configASSERT(xTimerStop(demo_timer, 0) == pdPASS);
    check_basepri();
    configASSERT(xTaskCreate(overflow_task, "O", 192, 0, 2, 0) == pdPASS);
    while (!test_markers.stkof_done) vTaskDelay(1);
    configASSERT(test_markers.spare3_count == 1);
    uart_puts("COUNT "); uart_number(counter); uart_puts("\n");
    uart_puts("FPBAD "); uart_number(fp_bad); uart_puts(" IRQ "); uart_number(irq_count); uart_puts(" VIOL "); uart_number(irq_masked_violation); uart_puts(" ITERS "); uart_number(fp_iters[0]); uart_puts(" "); uart_number(fp_iters[1]); uart_puts("\n");
    uart_puts("IDLE "); uart_number(IDLE); uart_puts("\n");
    line("DONE ", 1);
    DONE = DONE_VALUE;
    for (;;) vTaskDelay(portMAX_DELAY);
}
int main(void) {
    for (volatile uint32_t *p = (volatile uint32_t *)&test_markers;
         p < (volatile uint32_t *)(&test_markers + 1); ++p) *p = 0;
    R(0xe000ed24u) |= 1u << 18;
    uart_init();
    queue = xQueueCreate(4, sizeof(uint32_t));
    mutex = xSemaphoreCreateMutex();
    configASSERT(queue && mutex);
    configASSERT(xTaskCreate(task_a, "A", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(task_b, "B", 256, 0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(consumer, "Q", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(notification, "N", 256, 0, 2, &notified) == pdPASS);
    configASSERT(xTaskCreate(finish, "F", 256, 0, 1, 0) == pdPASS);
    irq_sem = xSemaphoreCreateBinary();
    configASSERT(xTaskCreate(irq_task, "I", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(fp_task, "F0", 256, (void *)0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(fp_task, "F1", 256, (void *)1, 1, 0) == pdPASS);
    demo_timer = xTimerCreate("T", 4, pdTRUE, 0, timer_callback);
    configASSERT(demo_timer && xTimerStart(demo_timer, 0) == pdPASS);
    vTaskStartScheduler();
    assert_failed(__FILE__, __LINE__);
    return 0;
}
