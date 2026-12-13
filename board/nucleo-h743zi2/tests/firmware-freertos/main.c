#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"

void board_init(void);
void uart_putc(char);
static QueueHandle_t queue;
static volatile float increment = 1.5f;

void assert_failed(const char *file, int line) {
    (void)file;
    (void)line;
    __asm volatile("bkpt #0");
    for (;;) {}
}
void HardFault_Handler(void) { assert_failed(__FILE__, __LINE__); }
void vApplicationIdleHook(void) { __asm volatile("wfi"); }

static void producer(void *arg) {
    (void)arg;
    // Keep the accumulator live in a callee-saved FP register across PendSV.
    register float sum __asm("s16") = 0.0f;
    for (int i = 0; i < 3; ++i) {
        sum += increment;
        __asm volatile("" : "+w"(sum));
        float sample = sum;
        configASSERT(xQueueSend(queue, &sample, portMAX_DELAY) == pdPASS);
        vTaskDelay(2);
        __asm volatile("" : "+w"(sum));
    }
    for (;;) vTaskDelay(portMAX_DELAY);
}

static void consumer(void *arg) {
    (void)arg;
    for (;;) {
        float sample;
        configASSERT(xQueueReceive(queue, &sample, portMAX_DELAY) == pdPASS);
        register float doubled __asm("s16") = sample * 2.0f;
        __asm volatile("" : "+w"(doubled));
        uart_putc('0' + (int)doubled);
        uart_putc('\n');
    }
}

int main(void) {
    board_init();
    queue = xQueueCreate(1, sizeof(float));
    configASSERT(queue);
    configASSERT(xTaskCreate(producer, "A", 256, 0, 1, 0) == pdPASS);
    configASSERT(xTaskCreate(consumer, "B", 256, 0, 2, 0) == pdPASS);
    vTaskStartScheduler();
    configASSERT(0);
}
