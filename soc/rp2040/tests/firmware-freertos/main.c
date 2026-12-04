#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "semphr.h"
#include "timers.h"
#define FAIL (*(volatile uint32_t *)0x20041000u)
#define DONE (*(volatile uint32_t *)0x20041004u)
#define IDLE (*(volatile uint32_t *)0x20041008u)
#define MILESTONE_COUNT (*(volatile uint32_t *)0x20041010u)
#define MILESTONES ((volatile uint32_t *)0x20041014u)
#define DONE_VALUE 0x444f4e45u
void uart_init(void);
void uart_puts(const char *);
void uart_number(uint32_t);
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
static void finish(void *arg) {
    (void)arg;
    for (;;) {
        if (ready == 15 && xTaskGetTickCount() >= 17) break;
        vTaskDelay(1);
    }
    configASSERT(xTimerStop(demo_timer, 0) == pdPASS);
    uart_puts("COUNT "); uart_number(counter); uart_puts("\n");
    uart_puts("IDLE "); uart_number(IDLE); uart_puts("\n");
    line("DONE ", 1);
    DONE = DONE_VALUE;
    for (;;) vTaskDelay(portMAX_DELAY);
}
int main(void) {
    FAIL = 0; DONE = 0; IDLE = 0; MILESTONE_COUNT = 0;
    uart_init();
    queue = xQueueCreate(4, sizeof(uint32_t));
    mutex = xSemaphoreCreateMutex();
    configASSERT(queue && mutex);
    configASSERT(xTaskCreate(task_a, "A", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(task_b, "B", 256, 0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(consumer, "Q", 256, 0, 2, 0) == pdPASS);
    configASSERT(xTaskCreate(notification, "N", 256, 0, 2, &notified) == pdPASS);
    configASSERT(xTaskCreate(finish, "F", 256, 0, 1, 0) == pdPASS);
    demo_timer = xTimerCreate("T", 4, pdTRUE, 0, timer_callback);
    configASSERT(demo_timer && xTimerStart(demo_timer, 0) == pdPASS);
    vTaskStartScheduler();
    assert_failed(__FILE__, __LINE__);
    return 0;
}
