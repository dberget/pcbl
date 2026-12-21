/* A piano with eight keys, for the board in this folder.
 *
 * The buzzer can make one tone at a time. If several keys are down, their
 * tones take turns quickly, as in old computer games. The compiler chose the
 * pins, so the ports of the keys are only known through board.U1.h. */
#include <avr/interrupt.h>
#include <stdint.h>

#include "board.U1.h"

/* C5 to C6. */
static const uint16_t tones[8] = {523, 587, 659, 698, 784, 880, 988, 1047};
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
static void tone(uint16_t hz) {
    if (!hz) {
        TCB1.CTRLA = 0;
        TONE_PORT.OUTCLR = TONE_bm;
        return;
    }
    TCB1.CCMP = F_CPU / 2 / hz - 1;
    if (!TCB1.CTRLA) TCB1.CNT = 0;
    TCB1.CTRLA = TCB_ENABLE_bm;
}
/* One bit for each key that is down. */
static uint8_t keys(void) {
    uint8_t k = 0;
#define KEY(n) if (!(KEY##n##_PORT.IN & KEY##n##_bm)) k |= 1 << (n - 1);
    KEY(1) KEY(2) KEY(3) KEY(4) KEY(5) KEY(6) KEY(7) KEY(8)
    return k;
}

int main(void) {
    _PROTECTED_WRITE(CLKCTRL.MCLKCTRLB, CLKCTRL_PDIV_2X_gc | CLKCTRL_PEN_bm); /* 10 MHz */
#define PULL(n) KEY##n##_PINCTRL = PORT_PULLUPEN_bm;
    PULL(1) PULL(2) PULL(3) PULL(4) PULL(5) PULL(6) PULL(7) PULL(8)
    TONE_PORT.DIRSET = TONE_bm;
    LAMP_PORT.DIRSET = LAMP_bm;
    TCB0.CCMP = F_CPU / 1000 - 1;
    TCB0.INTCTRL = TCB_CAPT_bm;
    TCB0.CTRLA = TCB_ENABLE_bm;
    TCB1.INTCTRL = TCB_CAPT_bm;
    sei();

    uint8_t down = 0, before = 0, playing = 8;
    uint16_t steady = 0, turn = 0;
    for (;;) {
        uint16_t t = millis();
        uint8_t k = keys();
        /* Contacts bounce, so a change counts after 5 ms. */
        if (k != before) {
            before = k;
            steady = t;
        }
        if ((uint16_t)(t - steady) >= 5) down = before;
        if (!down) {
            if (playing < 8) tone(0);
            playing = 8;
            LAMP_PORT.OUTCLR = LAMP_bm;
            continue;
        }
        LAMP_PORT.OUTSET = LAMP_bm;
        uint8_t gone = playing > 7 || !(down >> playing & 1);
        if (gone || (uint16_t)(t - turn) >= 30) {
            uint8_t next = playing;
            do next = (next + 1) & 7;
            while (!(down >> next & 1));
            if (next != playing) tone(tones[next]);
            playing = next;
            turn = t;
        }
    }
}
