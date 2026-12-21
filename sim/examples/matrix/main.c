/* Scrolling text on the 8 x 8 matrix in this folder.
 *
 * A timer shows one row after the other, 100 times a second each. The two shift
 * registers are one chain: the first byte ends up in U3, which holds the rows. */
#include <avr/interrupt.h>
#include <avr/pgmspace.h>
#include <stdint.h>
#include <util/delay.h>

#include "board.U1.h"

/* Five columns for each character, the lowest bit is the top. */
struct glyph {
    char c;
    uint8_t column[5];
};
static const struct glyph font[] PROGMEM = {
    {'P', {0x7f, 0x09, 0x09, 0x09, 0x06}}, {'C', {0x3e, 0x41, 0x41, 0x41, 0x22}},
    {'B', {0x7f, 0x49, 0x49, 0x49, 0x36}}, {'L', {0x7f, 0x40, 0x40, 0x40, 0x40}},
    {'<', {0x0e, 0x1f, 0x3e, 0x1f, 0x0e}},
};
static const char text[] PROGMEM = " PCBL <";

/* A byte for each row, the highest bit is the left column. */
static volatile uint8_t picture[8];

static void send(uint8_t v) {
    SPI0.DATA = v;
    while (!(SPI0.INTFLAGS & SPI_IF_bm)) {}
}
ISR(TCB0_INT_vect) {
    static uint8_t row;
    TCB0.INTFLAGS = TCB_CAPT_bm;
    row = (row + 1) & 7;
    /* The LEDs of a row share their cathodes, so its output is the low one. */
    send(~(0x80 >> row));
    send(picture[row]);
    LATCH_PORT.OUTSET = LATCH_bm;
    LATCH_PORT.OUTCLR = LATCH_bm;
}
static uint8_t column(uint8_t at) {
    char c = pgm_read_byte(&text[at / 6]);
    if (at % 6 == 5) return 0;
    for (uint8_t i = 0; i < sizeof font / sizeof *font; i++)
        if ((char)pgm_read_byte(&font[i].c) == c) return pgm_read_byte(&font[i].column[at % 6]);
    return 0;
}

int main(void) {
#define OFF(port, bit) port.PIN##bit##CTRL = PORT_ISC_INPUT_DISABLE_gc;
    UNUSED_PINS(OFF)
    _PROTECTED_WRITE(CLKCTRL.MCLKCTRLB, CLKCTRL_PDIV_2X_gc | CLKCTRL_PEN_bm); /* 10 MHz */

    DATA_PORT.DIRSET = DATA_bm;
    CLOCK_PORT.DIRSET = CLOCK_bm;
    LATCH_PORT.DIRSET = LATCH_bm;
    SPI0.CTRLB = SPI_SSD_bm;
    SPI0.CTRLA = SPI_ENABLE_bm | SPI_MASTER_bm;
    TCB0.CCMP = F_CPU / 800 - 1;
    TCB0.INTCTRL = TCB_CAPT_bm;
    TCB0.CTRLA = TCB_ENABLE_bm;
    sei();

    for (uint8_t at = 0;; at = (at + 1) % ((sizeof text - 1) * 6)) {
        uint8_t c = column(at);
        for (uint8_t r = 0; r < 8; r++) picture[r] = picture[r] << 1 | (c >> r & 1);
        _delay_ms(70);
    }
}
