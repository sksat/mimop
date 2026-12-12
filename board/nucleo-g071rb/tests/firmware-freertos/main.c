#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "timers.h"
void board_init(void);
void board_led_toggle(void);
void uart_puts(const char *);
static QueueHandle_t queue;
static volatile uint32_t received, fired, done, fail;
void assert_failed(const char *file, int number) { (void)file; fail = (uint32_t)number; for (;;) {} }
void HardFault_Handler(void) { fail = 0xdead; for (;;) {} }
void vApplicationIdleHook(void) { __asm volatile("wfi"); }
static void timer_cb(TimerHandle_t timer) { (void)timer; fired = 1; uart_puts("T\n"); }
static void producer(void *arg) {
    (void)arg;
    for (uint32_t i = 1; i <= 3; ++i) {
        configASSERT(xQueueSend(queue, &i, portMAX_DELAY) == pdPASS);
        uart_puts("A\n");
        board_led_toggle();
        vTaskDelay(2);
    }
    for (;;) vTaskDelay(portMAX_DELAY);
}
static void consumer(void *arg) {
    (void)arg;
    for (uint32_t i = 1; i <= 3; ++i) {
        uint32_t value = 0;
        configASSERT(xQueueReceive(queue, &value, portMAX_DELAY) == pdPASS);
        received += value;
        uart_puts("B\n");
    }
    done = 0x444f4e45u;
    for (;;) vTaskDelay(portMAX_DELAY);
}
int main(void) {
    board_init();
    queue = xQueueCreate(3, sizeof(uint32_t));
    configASSERT(queue != 0);
    TimerHandle_t timer = xTimerCreate("T", 4, pdFALSE, 0, timer_cb);
    configASSERT(timer != 0);
    configASSERT(xTimerStart(timer, 0) == pdPASS);
    xTaskCreate(producer, "A", 160, 0, 2, 0);
    xTaskCreate(consumer, "B", 160, 0, 2, 0);
    vTaskStartScheduler();
    for (;;) {}
}
