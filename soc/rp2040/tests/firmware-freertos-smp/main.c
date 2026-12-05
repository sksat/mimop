/* SPDX-License-Identifier: MPL-2.0 */
#include <stdint.h>
#include "FreeRTOS.h"
#include "task.h"
#include "queue.h"
#include "semphr.h"
#include "event_groups.h"
#include "timers.h"
#include "hardware/sync.h"
/* SRAM words at 0x20041000: FAIL, DONE, IDLE0, IDLE1, pinned0,
 * pinned1, irq_wake_tick, mutex_total, critical_total, floating_mask,
 * passive0, passive1, tick_sample_count, tick_samples[4], done_timerawl,
 * done_rtos_tick. Timing-dependent counts stay out of UART. */
#define WORDS ((volatile uint32_t *)0x20041000u)
#define FAIL WORDS[0]
#define DONE WORDS[1]
#define IDLE0 WORDS[2]
#define IDLE1 WORDS[3]
#define PIN0 WORDS[4]
#define PIN1 WORDS[5]
#define WAKE_TICK WORDS[6]
#define MUTEX_TOTAL WORDS[7]
#define CRIT_TOTAL WORDS[8]
#define FLOAT_MASK WORDS[9]
#define PASSIVE0 WORDS[10]
#define PASSIVE1 WORDS[11]
#define DONE_TIMERAWL WORDS[17]
#define DONE_RTOS_TICK WORDS[18]
#define DONE_VALUE 0x444f4e45u
#define PING_N 3u
#define K 8u
void uart_init(void);
void uart_puts(const char *);
void uart_number(uint32_t);
static QueueHandle_t logs, ack, to_ping, to_pong;
static SemaphoreHandle_t mutex;
static EventGroupHandle_t joined;
static TaskHandle_t wake_task;
static TimerHandle_t timer;
static volatile uint32_t wake_armed;
enum { PING_DONE = 1, WAKE_DONE = 2, TIMER_DONE = 16, MIGRATE_DONE = 1u << 9 };
typedef struct { const char *tag; uint32_t n, core; } record_t;
static void emit(const char *tag, uint32_t n, bool tag_core) {
    record_t r = {tag, n, tag_core ? portGET_CORE_ID() : 2u};
    uint32_t a;
    configASSERT(xQueueSend(logs, &r, portMAX_DELAY) == pdPASS);
    configASSERT(xQueueReceive(ack, &a, portMAX_DELAY) == pdPASS);
}
static void logger(void *arg) {
    (void)arg;
    record_t r;
    for (;;) {
        xQueueReceive(logs, &r, portMAX_DELAY);
        uart_puts(r.tag);
        uart_puts(" "); uart_number(r.n);
        if (r.core < 2u) { uart_puts(" c="); uart_number(r.core); }
        uart_puts("\n");
        uint32_t a = 1;
        xQueueSend(ack, &a, portMAX_DELAY);
    }
}
void assert_failed(const char *file, int line) {
    uint32_t hash = 0;
    for (const char *p = file; *p; ++p) hash = hash * 33u + (uint8_t)*p;
    FAIL = 0x80000000u | ((hash & 0x7fffu) << 16) | (line & 0xffff);
    for (;;) {}
}
void HardFault_Handler(void) { FAIL = 0x48415244u; for (;;) {} }
void vApplicationStackOverflowHook(TaskHandle_t t, char *name) { (void)t; (void)name; FAIL = 0x5354414bu; for (;;) {} }
void vApplicationIdleHook(void) { if (portGET_CORE_ID()) IDLE1++; else IDLE0++; __wfi(); }
void vApplicationPassiveIdleHook(void) { if (portGET_CORE_ID()) PASSIVE1++; else PASSIVE0++; __wfi(); }
void vApplicationTickHook(void) {
    uint32_t now = xTaskGetTickCountFromISR();
    if ((now == 3u || now == 10u || now == 20u || now == 30u) && WORDS[12] < 4u) {
        WORDS[13u + WORDS[12]] = now;
        WORDS[12]++;
    }
    if (now == 20 && wake_armed) {
        BaseType_t higher = pdFALSE;
        vTaskNotifyGiveFromISR(wake_task, &higher);
        portYIELD_FROM_ISR(higher);
        wake_armed = 0;
    }
}
static void ping(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < PING_N; ++i) {
        uint32_t token;
        xQueueReceive(to_ping, &token, portMAX_DELAY);
        configASSERT(token == i && portGET_CORE_ID() == 0);
        PIN0++;
        emit("PING", i, true);
        xQueueSend(to_pong, &token, portMAX_DELAY);
    }
    vTaskDelete(NULL);
}
static void pong(void *arg) {
    (void)arg;
    for (uint32_t i = 0; i < PING_N; ++i) {
        uint32_t token;
        xQueueReceive(to_pong, &token, portMAX_DELAY);
        configASSERT(token == i && portGET_CORE_ID() == 1);
        PIN1++;
        emit("PONG", i, true);
        if (i + 1 == PING_N) xEventGroupSetBits(joined, PING_DONE);
        else { token++; xQueueSend(to_ping, &token, portMAX_DELAY); }
    }
    vTaskDelete(NULL);
}
static void wake(void *arg) {
    (void)arg;
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    configASSERT(portGET_CORE_ID() == 1);
    WAKE_TICK = xTaskGetTickCount();
    emit("WAKE", WAKE_TICK, true);
    xEventGroupSetBits(joined, WAKE_DONE);
    vTaskDelete(NULL);
}
static void contention(void *arg) {
    uint32_t id = (uintptr_t)arg;
    configASSERT(portGET_CORE_ID() == id);
    for (uint32_t i = 0; i < K; ++i) {
        xSemaphoreTake(mutex, portMAX_DELAY);
        MUTEX_TOTAL++;
        xSemaphoreGive(mutex);
        taskENTER_CRITICAL();
        CRIT_TOTAL++;
        taskEXIT_CRITICAL();
        taskYIELD();
    }
    xEventGroupSetBits(joined, 1u << (5u + id));
    vTaskDelete(NULL);
}
static void floating(void *arg) {
    uint32_t id = (uintptr_t)arg;
    taskENTER_CRITICAL(); FLOAT_MASK |= 1u << (id * 2u + portGET_CORE_ID()); taskEXIT_CRITICAL();
    xEventGroupSetBits(joined, 1u << (7u + id));
    vTaskDelete(NULL);
}
static void migrate(void *arg) {
    (void)arg;
    configASSERT(portGET_CORE_ID() == 0);
    vTaskCoreAffinitySet(NULL, 1u << 1);
    configASSERT(portGET_CORE_ID() == 1);
    configASSERT(vTaskCoreAffinityGet(NULL) == 2u);
    emit("MIGRATE", 1, true);
    xEventGroupSetBits(joined, MIGRATE_DONE);
    vTaskDelete(NULL);
}
static void timer_cb(TimerHandle_t t) {
    (void)t;
    static uint32_t count;
    emit("TIMER", ++count, false);
    if (count == 3) { xTimerStop(timer, 0); xEventGroupSetBits(joined, TIMER_DONE); }
}
static void finish(void *arg) {
    (void)arg;
    uint32_t token = 0;
    xQueueSend(to_ping, &token, portMAX_DELAY);
    xEventGroupWaitBits(joined, PING_DONE, pdTRUE, pdTRUE, portMAX_DELAY);
    wake_armed = 1;
    xEventGroupWaitBits(joined, WAKE_DONE, pdTRUE, pdTRUE, portMAX_DELAY);
    TaskHandle_t t;
    configASSERT(xTaskCreateAffinitySet(contention, "cont0", 256, (void *)0, 2, 1u, &t) == pdPASS);
    configASSERT(xTaskCreateAffinitySet(contention, "cont1", 256, (void *)1, 2, 2u, &t) == pdPASS);
    xEventGroupWaitBits(joined, (1u << 5) | (1u << 6), pdTRUE, pdTRUE, portMAX_DELAY);
    configASSERT(MUTEX_TOTAL == 2 * K && CRIT_TOTAL == 2 * K);
    emit("MUTEX", MUTEX_TOTAL, false); emit("CRITICAL", CRIT_TOTAL, false);
    configASSERT(xTaskCreate(floating, "float0", 192, (void *)0, 2, NULL) == pdPASS);
    configASSERT(xTaskCreate(floating, "float1", 192, (void *)1, 2, NULL) == pdPASS);
    xEventGroupWaitBits(joined, (1u << 7) | (1u << 8), pdTRUE, pdTRUE, portMAX_DELAY);
    emit("FLOAT", 2, false);
    configASSERT(xTaskCreateAffinitySet(migrate, "migrate", 256, NULL, 2, 1u, &t) == pdPASS);
    xEventGroupWaitBits(joined, MIGRATE_DONE, pdTRUE, pdTRUE, portMAX_DELAY);
    xTimerStart(timer, portMAX_DELAY);
    xEventGroupWaitBits(joined, TIMER_DONE, pdTRUE, pdTRUE, portMAX_DELAY);
    emit("SUMMARY", PIN0 + PIN1, false); emit("DONE", 1, false);
    DONE_TIMERAWL = *(volatile uint32_t *)0x40054028u;
    DONE_RTOS_TICK = xTaskGetTickCount();
    DONE = DONE_VALUE;
    vTaskDelete(NULL);
}
int main(void) {
    uart_init();
    for (uint32_t i = 0; i < 19; ++i) WORDS[i] = 0;
    logs = xQueueCreate(1, sizeof(record_t)); ack = xQueueCreate(1, sizeof(uint32_t));
    to_ping = xQueueCreate(1, sizeof(uint32_t)); to_pong = xQueueCreate(1, sizeof(uint32_t));
    mutex = xSemaphoreCreateMutex(); joined = xEventGroupCreate();
    timer = xTimerCreate("timer", pdMS_TO_TICKS(4), pdTRUE, NULL, timer_cb);
    configASSERT(logs && ack && to_ping && to_pong && mutex && joined && timer);
    TaskHandle_t t;
    configASSERT(xTaskCreateAffinitySet(logger, "logger", 256, NULL, 4, 1u, &t) == pdPASS);
    configASSERT(xTaskCreateAffinitySet(ping, "ping", 256, NULL, 2, 1u, &t) == pdPASS);
    configASSERT(xTaskCreateAffinitySet(pong, "pong", 256, NULL, 2, 2u, &t) == pdPASS);
    configASSERT(xTaskCreateAffinitySet(wake, "wake", 256, NULL, 4, 2u, &wake_task) == pdPASS);
    configASSERT(xTaskCreateAffinitySet(finish, "finish", 320, NULL, 1, 1u, &t) == pdPASS);
    vTaskStartScheduler();
    FAIL = 0x53434844u;
    for (;;) {}
}
