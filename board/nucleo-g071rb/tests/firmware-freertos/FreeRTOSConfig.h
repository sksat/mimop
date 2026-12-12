#ifndef FREERTOS_CONFIG_H
#define FREERTOS_CONFIG_H
#include <stdint.h>
#define configCPU_CLOCK_HZ 16000000UL
#define configENABLE_MPU 0
#define configUSE_TICK_HOOK 0
#define configTICK_RATE_HZ 1000
#define configPRIO_BITS 2
#define configCHECK_HANDLER_INSTALLATION 1
#define configUSE_PREEMPTION 1
#define configUSE_TIME_SLICING 1
#define configMAX_PRIORITIES 4
#define configMINIMAL_STACK_SIZE 128
#define configMAX_TASK_NAME_LEN 12
#define configTOTAL_HEAP_SIZE (16 * 1024)
#define configUSE_16_BIT_TICKS 0
#define configUSE_IDLE_HOOK 1
#define configUSE_TIMERS 1
#define configTIMER_TASK_PRIORITY 2
#define configTIMER_QUEUE_LENGTH 4
#define configTIMER_TASK_STACK_DEPTH 256
#define INCLUDE_vTaskDelay 1
#define SVC_Handler vPortSVCHandler
#define PendSV_Handler xPortPendSVHandler
#define SysTick_Handler xPortSysTickHandler
void assert_failed(const char *, int);
#define configASSERT(x) do { if (!(x)) assert_failed(__FILE__, __LINE__); } while (0)
#endif
