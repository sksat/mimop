#include "stm32h7xx_hal.h"

static RTC_HandleTypeDef handle;

uint32_t HAL_GetTick(void) { return 0; }

static void alarm(void) {
    HAL_RTC_AlarmIRQHandler(&handle);
    if (PWR->CPUCR & PWR_CPUCR_STOPF)
        HAL_RTCEx_BKUPWrite(&handle, RTC_BKP_DR0, 0x743);
}

void boot(void) {
    PWR->CR1 |= PWR_CR1_DBP;
    RCC->APB4ENR |= RCC_APB4ENR_RTCAPBEN;
    handle = (RTC_HandleTypeDef){.Instance = RTC,
        .Init = {.AsynchPrediv = 127, .SynchPrediv = 249}};
    if (HAL_RTCEx_BKUPRead(&handle, RTC_BKP_DR0) == 0x743) {
        while (!(RTC->ISR & RTC_ISR_RSF)) {}
        HAL_RTCEx_BKUPWrite(&handle, RTC_BKP_DR1, RTC->TR);
        for (;;) __WFI();
    }
    RCC->CSR |= RCC_CSR_LSION;
    RCC->BDCR = RCC_BDCR_RTCEN | RCC_BDCR_RTCSEL_1;
    RTC_TimeTypeDef t = {.Hours = 12};
    RTC_DateTypeDef d = {.Year = 24, .Month = 2, .Date = 28, .WeekDay = 3};
    RTC_AlarmTypeDef a = {.Alarm = RTC_ALARM_A,
        .AlarmTime = {.Hours = 12, .Seconds = 1},
        .AlarmMask = RTC_ALARMMASK_DATEWEEKDAY};
    if (HAL_RTC_Init(&handle) || HAL_RTC_SetTime(&handle, &t, RTC_FORMAT_BIN)
        || HAL_RTC_SetDate(&handle, &d, RTC_FORMAT_BIN)
        || HAL_RTC_SetAlarm_IT(&handle, &a, RTC_FORMAT_BIN))
        for (;;) __NOP();
    NVIC_EnableIRQ(RTC_Alarm_IRQn);
    SCB->SCR |= SCB_SCR_SLEEPDEEP_Msk;
    __WFI();
    NVIC_SystemReset();
}

__attribute__((section(".vectors"))) const uintptr_t vectors[] = {
    0x20010000, (uintptr_t)boot, [16 + RTC_Alarm_IRQn] = (uintptr_t)alarm
};
