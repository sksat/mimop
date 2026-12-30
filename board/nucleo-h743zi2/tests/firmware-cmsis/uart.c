#include "stm32h7xx_ll_usart.h"

void _init(void) {}

int main(void) {
    RCC->APB1LENR |= RCC_APB1LENR_USART3EN;
    USART3->BRR = 64;
    LL_USART_ConfigHalfDuplexMode(USART3);
    LL_USART_SetTransferDirection(USART3, LL_USART_DIRECTION_TX_RX);
    LL_USART_SetRxTimeout(USART3, 12);
    LL_USART_EnableRxTimeout(USART3);
    LL_USART_Enable(USART3);
    LL_USART_TransmitData8(USART3, 'H');
    while (!LL_USART_IsActiveFlag_RXNE_RXFNE(USART3)) {}
    uint8_t echo = LL_USART_ReceiveData8(USART3);
    while (!LL_USART_IsActiveFlag_RTO(USART3)) {}
    LL_USART_ClearFlag_RTO(USART3);
    LL_USART_Disable(USART3);
    LL_USART_DisableHalfDuplex(USART3);
    LL_USART_EnableDEMode(USART3);
    LL_USART_SetDEAssertionTime(USART3, 2);
    LL_USART_SetDEDeassertionTime(USART3, 3);
    LL_USART_Enable(USART3);
    LL_USART_TransmitData8(USART3, echo + 1);
    for (;;) __WFI();
}
