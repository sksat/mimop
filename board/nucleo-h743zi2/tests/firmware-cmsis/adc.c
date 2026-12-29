#include "stm32h7xx_hal.h"

void _init(void) {}

static ADC_HandleTypeDef adc;
static DMA_HandleTypeDef dma;
static volatile unsigned alarms;

static void text(const char *s) {
    while (*s) {
        while (!(USART3->ISR & USART_ISR_TXE_TXFNF)) {}
        USART3->TDR = *s++;
    }
}

static void number(uint32_t n) {
    char buf[12];
    char *p = buf + sizeof buf;
    *--p = 0;
    do {
        *--p = '0' + n % 10;
        n /= 10;
    } while (n);
    *--p = ' ';
    text(p);
}

#define CHECK(call) do { if ((call) != HAL_OK) { text("error " #call "\n"); for (;;) __WFI(); } } while (0)

static void init(ADC_TypeDef *instance, unsigned mode, unsigned trigger, unsigned oversample) {
    adc = (ADC_HandleTypeDef){
        .Instance = instance,
        .Init = {
            .ClockPrescaler = ADC_CLOCK_SYNC_PCLK_DIV2,
            .Resolution = ADC_RESOLUTION_16B,
            .ScanConvMode = mode ? ADC_SCAN_ENABLE : ADC_SCAN_DISABLE,
            .NbrOfConversion = mode ? 2 : 1,
            .EOCSelection = ADC_EOC_SEQ_CONV,
            .ContinuousConvMode = mode == ADC_CONVERSIONDATA_DMA_CIRCULAR,
            .ConversionDataManagement = mode,
            .ExternalTrigConv = trigger ? ADC_EXTERNALTRIG_T2_TRGO : ADC_SOFTWARE_START,
            .ExternalTrigConvEdge = trigger ? ADC_EXTERNALTRIGCONVEDGE_RISING : ADC_EXTERNALTRIGCONVEDGE_NONE,
            .OversamplingMode = oversample,
            .Oversampling.Ratio = 16,
        }
    };
    CHECK(HAL_ADC_Init(&adc));
}

static void channel(unsigned input, unsigned rank, unsigned diff) {
    ADC_ChannelConfTypeDef cfg = {
        .Channel = input, .Rank = rank, .SingleDiff = diff,
        .SamplingTime = ADC_SAMPLETIME_810CYCLES_5,
    };
    CHECK(HAL_ADC_ConfigChannel(&adc, &cfg));
}

static void poll(void) {
    CHECK(HAL_ADC_Start(&adc));
    CHECK(HAL_ADC_PollForConversion(&adc, HAL_MAX_DELAY));
    number(HAL_ADC_GetValue(&adc));
    CHECK(HAL_ADC_Stop(&adc));
}

static void scan(unsigned circular) {
    // AXI SRAM is accessible to DMA1. The CMSIS stack and globals live in DTCM.
    volatile uint16_t *samples = (volatile uint16_t *)0x24000000;
    unsigned count = circular ? 4 : 2;
    for (unsigned i = 0; i < count; i++) samples[i] = 0;
    init(ADC1, circular ? ADC_CONVERSIONDATA_DMA_CIRCULAR : ADC_CONVERSIONDATA_DMA_ONESHOT, 0, 0);
    channel(ADC_CHANNEL_10, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    channel(ADC_CHANNEL_11, ADC_REGULAR_RANK_2, ADC_SINGLE_ENDED);
    dma = (DMA_HandleTypeDef){
        .Instance = DMA1_Stream0,
        .Init = {
            .Request = DMA_REQUEST_ADC1, .Direction = DMA_PERIPH_TO_MEMORY,
            .MemInc = DMA_MINC_ENABLE, .Mode = circular ? DMA_CIRCULAR : DMA_NORMAL,
            .PeriphDataAlignment = DMA_PDATAALIGN_HALFWORD,
            .MemDataAlignment = DMA_MDATAALIGN_HALFWORD,
        }
    };
    CHECK(HAL_DMA_Init(&dma));
    __HAL_LINKDMA(&adc, DMA_Handle, dma);
    CHECK(HAL_ADC_Start_DMA(&adc, (uint32_t *)samples, count));
    while (!__HAL_DMA_GET_FLAG(&dma, DMA_FLAG_TCIF0_4)) {}
    if (circular) {
        __HAL_DMA_CLEAR_FLAG(&dma, DMA_FLAG_TCIF0_4);
        while (!__HAL_DMA_GET_FLAG(&dma, DMA_FLAG_TCIF0_4)) {}
    }
    CHECK(HAL_ADC_Stop_DMA(&adc));
    for (unsigned i = 0; i < count; i++) number(samples[i]);
    text("\n");
}

void ADC_IRQHandler(void) { HAL_ADC_IRQHandler(&adc); }
void HAL_ADC_LevelOutOfWindowCallback(ADC_HandleTypeDef *handle) { alarms++; }

int main(void) {
    RCC->AHB4ENR |= RCC_AHB4ENR_GPIODEN | RCC_AHB4ENR_ADC3EN;
    RCC->AHB1ENR |= RCC_AHB1ENR_ADC12EN | RCC_AHB1ENR_DMA1EN;
    RCC->APB1LENR |= RCC_APB1LENR_USART3EN | RCC_APB1LENR_TIM2EN;
    GPIOD->MODER = (GPIOD->MODER & ~(15u << 16)) | (10u << 16);
    GPIOD->AFR[1] = (GPIOD->AFR[1] & ~255u) | 0x77;
    USART3->BRR = (64000000 + 57600) / 115200;
    USART3->CR1 = USART_CR1_UE | USART_CR1_TE;

    text("poll");
    init(ADC1, 0, 0, 0);
    CHECK(HAL_ADCEx_Calibration_Start(&adc, ADC_CALIB_OFFSET_LINEARITY, ADC_SINGLE_ENDED));
    channel(ADC_CHANNEL_10, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    poll();
    text("\ndiff1");
    init(ADC1, 0, 0, 0);
    CHECK(HAL_ADCEx_Calibration_Start(&adc, ADC_CALIB_OFFSET, ADC_DIFFERENTIAL_ENDED));
    channel(ADC_CHANNEL_3, ADC_REGULAR_RANK_1, ADC_DIFFERENTIAL_ENDED);
    poll();
    text("\ndiff3");
    init(ADC3, 0, 0, 0);
    CHECK(HAL_ADCEx_Calibration_Start(&adc, ADC_CALIB_OFFSET, ADC_DIFFERENTIAL_ENDED));
    channel(ADC_CHANNEL_5, ADC_REGULAR_RANK_1, ADC_DIFFERENTIAL_ENDED);
    // RM0433 §25.4.12 and DS12110: PF4 is INN5 and INP9. Cube
    // ADC_CHANNEL_DIFF_NEG_INPUT omits ADC3 on ADC_VER_V5_X.
    poll();
    text("\ncircular");
    scan(1);
    text("once");
    scan(0);

    text("watch");
    init(ADC1, 0, 0, 0);
    channel(ADC_CHANNEL_10, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    ADC_AnalogWDGConfTypeDef watchdog = {
        .WatchdogNumber = ADC_ANALOGWATCHDOG_1, .WatchdogMode = ADC_ANALOGWATCHDOG_ALL_REG,
        .HighThreshold = 10000, .ITMode = ENABLE,
    };
    CHECK(HAL_ADC_AnalogWDGConfig(&adc, &watchdog));
    NVIC_EnableIRQ(ADC_IRQn);
    CHECK(HAL_ADC_Start(&adc));
    CHECK(HAL_ADC_PollForConversion(&adc, HAL_MAX_DELAY));
    CHECK(HAL_ADC_Stop(&adc));
    number(alarms);
    NVIC_DisableIRQ(ADC_IRQn);

    text("\ninjected");
    ADC_InjectionConfTypeDef inj = {
        .InjectedChannel = ADC_CHANNEL_11, .InjectedSingleDiff = ADC_SINGLE_ENDED, .InjectedRank = ADC_INJECTED_RANK_1,
        .InjectedNbrOfConversion = 1, .InjectedSamplingTime = ADC_SAMPLETIME_810CYCLES_5,
        .ExternalTrigInjecConv = ADC_INJECTED_SOFTWARE_START,
    };
    CHECK(HAL_ADCEx_InjectedConfigChannel(&adc, &inj));
    CHECK(HAL_ADCEx_InjectedStart(&adc));
    CHECK(HAL_ADCEx_InjectedPollForConversion(&adc, HAL_MAX_DELAY));
    number(HAL_ADCEx_InjectedGetValue(&adc, ADC_INJECTED_RANK_1));
    CHECK(HAL_ADCEx_InjectedStop(&adc));

    text("\ntrigger");
    init(ADC1, 0, 1, 0);
    channel(ADC_CHANNEL_10, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    TIM2->ARR = 16000 - 1;
    TIM2->CR2 = TIM_CR2_MMS_1;
    CHECK(HAL_ADC_Start(&adc));
    TIM2->CR1 = TIM_CR1_CEN | TIM_CR1_OPM;
    CHECK(HAL_ADC_PollForConversion(&adc, HAL_MAX_DELAY));
    number(HAL_ADC_GetValue(&adc));
    CHECK(HAL_ADC_Stop(&adc));

    text("\nx16");
    init(ADC1, 0, 0, 1);
    channel(ADC_CHANNEL_10, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    poll();
    text("\ninternal");
    init(ADC3, 0, 0, 0);
    channel(ADC_CHANNEL_TEMPSENSOR, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    poll();
    channel(ADC_CHANNEL_VREFINT, ADC_REGULAR_RANK_1, ADC_SINGLE_ENDED);
    poll();
    number(*TEMPSENSOR_CAL1_ADDR);
    number(*VREFINT_CAL_ADDR);
    text("\n");
    for (;;) __WFI();
}
