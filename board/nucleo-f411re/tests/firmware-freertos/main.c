#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "semphr.h"
#include "timers.h"
#include "markers.h"
#include <spare_irq.h>
struct markers test_markers __attribute__((section(".markers"), used));
void board_init(void);
void board_led_toggle(void);
void board_spare_irqs_enable(void), board_spare_irqs_pend(void); /* One line keeps later __LINE__ values, and so the pinned firmware fingerprints. */
uint32_t board_rx_read(void);
void uart_putc(char);
void uart_puts(const char *);
void uart_number(uint32_t);
static QueueHandle_t queue, rx_queue;
static SemaphoreHandle_t mutex, print_mutex;
static TaskHandle_t notified;
static TimerHandle_t timer;
static volatile uint32_t ready;
static void print_lock(void) { configASSERT(xSemaphoreTake(print_mutex, portMAX_DELAY) == pdPASS); }
static void print_unlock(void) { configASSERT(xSemaphoreGive(print_mutex) == pdPASS); }
static void line(const char *s, uint32_t n) {
    print_lock();
    uart_puts(s); uart_number(n); uart_puts("\n");
    print_unlock();
}
void assert_failed(const char *file, int number) {
    (void)file;
    test_markers.fail = 0xa0000000u | (uint32_t)number;
    line("ASSERT ", (uint32_t)number);
    for (;;) {}
}
void HardFault_Handler(void) { test_markers.fail = 1; uart_puts("HARDFAULT\n"); for (;;) {} }
void MemManage_Handler(void) { test_markers.fail = 2; uart_puts("MEMFAULT\n"); for (;;) {} }
void BusFault_Handler(void) { test_markers.fail = 3; uart_puts("BUSFAULT\n"); for (;;) {} }
void UsageFault_Handler(void) { test_markers.fail = 4; uart_puts("USAGEFAULT\n"); for (;;) {} }
void vApplicationIdleHook(void) { test_markers.idle++; __asm volatile("wfi"); }
void vApplicationTickHook(void) {
    uint32_t tick = xTaskGetTickCountFromISR();
    test_markers.tick = tick;
    if (tick == 7 && notified) {
        BaseType_t wake = pdFALSE;
        vTaskNotifyGiveFromISR(notified, &wake);
        portYIELD_FROM_ISR(wake);
    }
}
static void task_a(void *arg) {
    (void)arg;
    for (uint32_t i = 1; i <= 4; ++i) {
        configASSERT(xQueueSend(queue, &i, 0) == pdPASS);
        configASSERT(xSemaphoreTake(mutex, portMAX_DELAY) == pdPASS);
        test_markers.counter++;
        xSemaphoreGive(mutex);
        line("A ", i);
        vTaskDelay(3);
    }
    ready |= 1;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void task_b(void *arg) {
    (void)arg;
    for (uint32_t i = 1; i <= 3; ++i) {
        configASSERT(xSemaphoreTake(mutex, portMAX_DELAY) == pdPASS);
        test_markers.counter++;
        xSemaphoreGive(mutex);
        line("B ", i);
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
        test_markers.queue_sum += v;
        line("Q ", v);
    }
    ready |= 4;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void notification(void *arg) {
    (void)arg;
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    test_markers.notify_count++;
    line("N ", 1);
    ready |= 8;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void timer_callback(TimerHandle_t t) {
    (void)t;
    test_markers.timer_count++;
    line("T ", test_markers.timer_count);
}
void USART2_IRQHandler(void) {
    uint8_t byte = (uint8_t)board_rx_read();
    BaseType_t wake = pdFALSE;
    xQueueSendFromISR(rx_queue, &byte, &wake);
    test_markers.rx_count++;
    portYIELD_FROM_ISR(wake);
}
static void echo(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < 3; ++i) {
        uint8_t b;
        configASSERT(xQueueReceive(rx_queue, &b, portMAX_DELAY) == pdPASS);
        print_lock();
        uart_puts("RX "); uart_putc((char)b); uart_putc('\n');
        print_unlock();
    }
    ready |= 16;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void blink(void *arg) {
    (void)arg;
    vTaskDelay(18);
    for (uint32_t i = 0; i < 4; ++i) {
        vTaskDelay(5);
        board_led_toggle();
        test_markers.blink_count++;
    }
    ready |= 32;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void fp_task(void *arg) {
    uint32_t id = (uint32_t)arg;
    uint32_t expected[32], observed[32];
    TickType_t start = xTaskGetTickCount();
    while (xTaskGetTickCount() - start < 6) {
        for (uint32_t i = 0; i < 32; ++i) expected[i] = 0x3f800000u + (id << 15) + (i << 16);
        __asm volatile(
            "vldmia %1, {s0-s31}\n"
            "mov r3, #200\n1: subs r3, #1\n bne 1b\n"
            "vstmia %0, {s0-s31}\n"
            :: "r"(observed), "r"(expected) : "r3", "memory",
            "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7",
            "s8", "s9", "s10", "s11", "s12", "s13", "s14", "s15",
            "s16", "s17", "s18", "s19", "s20", "s21", "s22", "s23",
            "s24", "s25", "s26", "s27", "s28", "s29", "s30", "s31");
        for (uint32_t i = 0; i < 32; ++i) if (observed[i] != expected[i]) test_markers.fp_bad++;
        test_markers.fp_iters[id]++;
    }
    ready |= 64u << id;
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void log_event(uint32_t event) {
    uint32_t i = test_markers.log_count++;
    if (i < 4) test_markers.log[i] = event;
}
void SPI4_IRQHandler(void) {
    uint32_t bp;
    __asm volatile("mrs %0, basepri" : "=r"(bp));
    test_markers.high_basepri = bp;
    test_markers.high_count++;
    log_event(1);
}
void LOW_HANDLER(void) { test_markers.low_count++; log_event(3); }
static void check_basepri(void) {
    board_spare_irqs_enable();
    taskENTER_CRITICAL();
    board_spare_irqs_pend();
    __asm volatile("dsb\n isb" ::: "memory");
    configASSERT(test_markers.high_count == 1 && test_markers.high_basepri == 0x50);
    configASSERT(test_markers.low_count == 0);
    log_event(2);
    taskEXIT_CRITICAL();
    __asm volatile("dsb\n isb" ::: "memory");
    configASSERT(test_markers.low_count == 1);
    log_event(4);
}
static void finish(void *arg) {
    (void)arg;
    while (ready != 255 || xTaskGetTickCount() < 22) vTaskDelay(1);
    configASSERT(xTimerStop(timer, 0) == pdPASS);
    check_basepri();
    test_markers.ready = ready;
    print_lock();
    uart_puts("COUNT "); uart_number(test_markers.counter); uart_putc('\n');
    uart_puts("FPBAD "); uart_number(test_markers.fp_bad); uart_putc('\n');
    uart_puts("IRQ "); uart_number(test_markers.rx_count); uart_putc('\n');
    uart_puts("IDLE "); uart_number(test_markers.idle); uart_putc('\n');
    uart_puts("DONE\n");
    print_unlock();
    test_markers.done = DONE_VALUE;
    for (;;) vTaskDelay(portMAX_DELAY);
}
int main(void) {
    board_init();
    queue = xQueueCreate(4, sizeof(uint32_t));
    rx_queue = xQueueCreate(4, sizeof(uint8_t));
    mutex = xSemaphoreCreateMutex();
    print_mutex = xSemaphoreCreateMutex();
    configASSERT(queue && rx_queue && mutex && print_mutex);
    configASSERT(xTaskCreate(task_a, "A", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(task_b, "B", 256, 0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(consumer, "Q", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(notification, "N", 256, 0, 2, &notified) == pdPASS);
    configASSERT(xTaskCreate(echo, "RX", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(blink, "LED", 256, 0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(fp_task, "F0", 256, (void *)0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(fp_task, "F1", 256, (void *)1, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(finish, "END", 256, 0, 1, 0) == pdPASS);
    timer = xTimerCreate("T", 4, pdFALSE, 0, timer_callback);
    configASSERT(timer && xTimerStart(timer, 0) == pdPASS);
    vTaskStartScheduler();
    assert_failed(__FILE__, __LINE__);
    return 0;
}
