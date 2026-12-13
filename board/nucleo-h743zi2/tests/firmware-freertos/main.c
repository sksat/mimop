#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"

void board_init(void);
void uart_putc(char);
static QueueHandle_t queue;
static volatile float increment = 1.5f;
// Reload each reference from memory so a lost FP context cannot corrupt both operands.
static const volatile double producer_value = 0x1.0000000000001p0;
static const volatile double consumer_value = 0x1.0000000000002p1;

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
        // Both tasks use D9 with distinct high and low words to expose partial saves.
        register double guard __asm("d9") = producer_value;
        __asm volatile("" : "+w"(guard));
        configASSERT(xQueueSend(queue, &sample, portMAX_DELAY) == pdPASS);
        vTaskDelay(2);
        __asm volatile("" : "+w"(guard));
        uart_putc(guard == producer_value ? 'D' : 'X');
        uart_putc('\n');
        __asm volatile("" : "+w"(sum));
    }
    for (;;) vTaskDelay(portMAX_DELAY);
}

static void consumer(void *arg) {
    (void)arg;
    for (;;) {
        float sample;
        register double guard __asm("d9") = consumer_value;
        __asm volatile("" : "+w"(guard));
        configASSERT(xQueueReceive(queue, &sample, portMAX_DELAY) == pdPASS);
        __asm volatile("" : "+w"(guard));
        register float doubled __asm("s16") = sample * 2.0f;
        __asm volatile("" : "+w"(doubled));
        uart_putc('0' + (int)doubled);
        uart_putc(guard == consumer_value ? 'D' : 'X');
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
