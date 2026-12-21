/* Simon, for the board in this folder.
 *
 * It plays a row of lights and tones, and you repeat it. Each round adds one.
 * Any button starts a game. The time of that press decides the row. */
#include <avr/interrupt.h>
#include <stdint.h>

#include "board.U1.h"

static volatile uint16_t now;
ISR(TCB0_INT_vect) {
    TCB0.INTFLAGS = TCB_CAPT_bm;
    now++;
}
ISR(TCB1_INT_vect) {
    TCB1.INTFLAGS = TCB_CAPT_bm;
    TONE_PORT.OUTTGL = TONE_bm;
}
static uint16_t millis(void) {
    cli();
    uint16_t t = now;
    sei();
    return t;
}
static void wait(uint16_t ms) {
    for (uint16_t t = millis(); (uint16_t)(millis() - t) < ms;) {}
}

static void put(char c) {
    while (!(USART0.STATUS & USART_DREIF_bm)) {}
    USART0.TXDATAL = c;
}
static void print(const char *s) {
    while (*s) put(*s++);
}
static void print_number(uint8_t n) {
    if (n > 9) put('0' + n / 10);
    put('0' + n % 10);
}

static void tone(uint16_t hz) {
    TCB1.CTRLA = 0;
    TONE_PORT.OUTCLR = TONE_bm;
    if (!hz) return;
    /* At half the clock, since 60 Hz does not fit in 16 bits otherwise. */
    TCB1.CCMP = F_CPU / 4 / hz - 1;
    TCB1.CNT = 0;
    TCB1.CTRLA = TCB_CLKSEL_CLKDIV2_gc | TCB_ENABLE_bm;
}
static void light(uint8_t i, uint8_t on) {
    if (i == 0) on ? (LED1_PORT.OUTSET = LED1_bm) : (LED1_PORT.OUTCLR = LED1_bm);
    if (i == 1) on ? (LED2_PORT.OUTSET = LED2_bm) : (LED2_PORT.OUTCLR = LED2_bm);
    if (i == 2) on ? (LED3_PORT.OUTSET = LED3_bm) : (LED3_PORT.OUTCLR = LED3_bm);
    if (i == 3) on ? (LED4_PORT.OUTSET = LED4_bm) : (LED4_PORT.OUTCLR = LED4_bm);
}
/* The tones of the game of 1978: green, red, yellow, blue. */
static const uint16_t tones[4] = {415, 310, 252, 209};
static void show(uint8_t i, uint8_t on) {
    light(i, on);
    tone(on ? tones[i] : 0);
}

/* The button that is down, or 4. Buttons connect to ground. */
static uint8_t key(void) {
    if (!(KEY1_PORT.IN & KEY1_bm)) return 0;
    if (!(KEY2_PORT.IN & KEY2_bm)) return 1;
    if (!(KEY3_PORT.IN & KEY3_bm)) return 2;
    if (!(KEY4_PORT.IN & KEY4_bm)) return 3;
    return 4;
}
/* The same for 8 ms, since contacts bounce. */
static uint8_t steady_key(void) {
    uint8_t k = key();
    for (uint16_t t = millis(); (uint16_t)(millis() - t) < 8;) {
        uint8_t n = key();
        if (n != k) {
            k = n;
            t = millis();
        }
    }
    return k;
}

static uint16_t chance;
static uint8_t next_colour(void) {
    /* 16-bit xorshift, which never gets stuck unless it starts at zero. */
    chance ^= chance << 7;
    chance ^= chance >> 9;
    chance ^= chance << 8;
    return chance >> 6 & 3;
}

/* The round that was not completed. */
static uint8_t play(void) {
    uint8_t row[50];
    for (uint8_t n = 0;; n++) {
        row[n] = next_colour();
        print("round ");
        print_number(n + 1);
        print("\r\n");
        wait(400);
        for (uint8_t i = 0; i <= n; i++) {
            show(row[i], 1);
            wait(220);
            show(row[i], 0);
            wait(60);
        }
        for (uint8_t i = 0; i <= n; i++) {
            uint8_t k = 4;
            for (uint16_t t = millis(); k > 3;) {
                k = steady_key();
                if ((uint16_t)(millis() - t) > 3000) return n + 1;
            }
            if (k != row[i]) return n + 1;
            show(k, 1);
            while (steady_key() < 4) {}
            show(k, 0);
        }
        if (n + 1 == sizeof row) return n + 1;
    }
}

int main(void) {
    _PROTECTED_WRITE(CLKCTRL.MCLKCTRLB, CLKCTRL_PDIV_2X_gc | CLKCTRL_PEN_bm); /* 10 MHz */
    LED1_PORT.DIRSET = LED1_bm;
    LED2_PORT.DIRSET = LED2_bm;
    LED3_PORT.DIRSET = LED3_bm;
    LED4_PORT.DIRSET = LED4_bm;
    TONE_PORT.DIRSET = TONE_bm;
    KEY1_PINCTRL = KEY2_PINCTRL = KEY3_PINCTRL = KEY4_PINCTRL = PORT_PULLUPEN_bm;
    TX_PORT.OUTSET = TX_bm;
    TX_PORT.DIRSET = TX_bm;
    USART0.BAUD = (uint16_t)(64.0 * F_CPU / (16.0 * 115200) + 0.5);
    USART0.CTRLB = USART_TXEN_bm;
    TCB0.CCMP = F_CPU / 1000 - 1;
    TCB0.INTCTRL = TCB_CAPT_bm;
    TCB0.CTRLA = TCB_ENABLE_bm;
    TCB1.INTCTRL = TCB_CAPT_bm;
    sei();

    for (;;) {
        print("press a button\r\n");
        /* The lights go round until somebody comes. */
        static const uint8_t circle[4] = {0, 1, 3, 2};
        uint8_t i = 0;
        while (key() > 3) {
            light(circle[i & 3], 1);
            for (uint16_t t = millis(); (uint16_t)(millis() - t) < 90 && key() > 3;) {}
            light(circle[i++ & 3], 0);
        }
        chance = millis() | 1;
        while (steady_key() < 4) {}

        uint8_t n = play();
        print("game over in round ");
        print_number(n);
        print("\r\n");
        tone(60);
        for (uint8_t k = 0; k < 4; k++) light(k, 1);
        wait(700);
        for (uint8_t k = 0; k < 4; k++) light(k, 0);
        tone(0);
        wait(300);
    }
}
