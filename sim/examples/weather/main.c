/* Weather station for the board in this folder.
 *
 * Twice a second it reads the SHTC3 and draws on the SSD1306. One button
 * changes between numbers and a graph, the other between Celsius and
 * Fahrenheit. */
#include <avr/interrupt.h>
#include <avr/pgmspace.h>
#include <stdint.h>
#include <string.h>
#include <util/delay.h>

#include "board.U2.h"
#include "font.h"

#define SENSOR 0x70
#define SCREEN 0x3c

static volatile uint16_t now;
static volatile uint8_t pressed;

/* A button counts once it was down for 10 ms, and again after it was up. */
ISR(TCB0_INT_vect) {
    static uint8_t down[2];
    TCB0.INTFLAGS = TCB_CAPT_bm;
    now++;
    uint8_t is[2] = {!(PAGE_KEY_PORT.IN & PAGE_KEY_bm), !(UNIT_KEY_PORT.IN & UNIT_KEY_bm)};
    for (uint8_t i = 0; i < 2; i++) {
        if (!is[i]) {
            if (down[i]) down[i]--;
        } else if (down[i] < 20 && ++down[i] == 10) {
            pressed |= 1 << i;
            down[i] = 20;
        }
    }
}
static uint16_t millis(void) {
    cli();
    uint16_t t = now;
    sei();
    return t;
}

/* ---- I2C ---- */
static uint8_t wire_done(uint8_t flag) {
    while (!(TWI0.MSTATUS & flag)) {}
    return TWI0.MSTATUS & (TWI_RXACK_bm | TWI_ARBLOST_bm | TWI_BUSERR_bm);
}
static uint8_t wire_start(uint8_t address, uint8_t read) {
    TWI0.MADDR = address << 1 | read;
    return wire_done(TWI_WIF_bm | TWI_RIF_bm);
}
static uint8_t wire_put(uint8_t v) {
    TWI0.MDATA = v;
    return wire_done(TWI_WIF_bm);
}
static void wire_stop(void) { TWI0.MCTRLB = TWI_ACKACT_NACK_gc | TWI_MCMD_STOP_gc; }

/* ---- Sensor ---- */
static uint8_t command(uint16_t c) {
    uint8_t bad = wire_start(SENSOR, 0) || wire_put(c >> 8) || wire_put(c);
    wire_stop();
    return bad;
}
static uint8_t crc(const uint8_t *p) {
    uint8_t c = 0xff;
    for (uint8_t i = 0; i < 2; i++) {
        c ^= p[i];
        for (uint8_t k = 0; k < 8; k++) c = c & 0x80 ? c << 1 ^ 0x31 : c << 1;
    }
    return c;
}
/* In tenths of a degree Celsius and of a percent. */
static uint8_t measure(int16_t *t, uint16_t *h) {
    uint8_t d[6];
    if (command(0x7866)) return 1;
    _delay_ms(13);
    if (wire_start(SENSOR, 1)) {
        wire_stop();
        return 1;
    }
    for (uint8_t i = 0; i < 6; i++) {
        if (i) {
            TWI0.MCTRLB = TWI_ACKACT_ACK_gc | TWI_MCMD_RECVTRANS_gc;
            wire_done(TWI_RIF_bm);
        }
        d[i] = TWI0.MDATA;
    }
    wire_stop();
    if (crc(d) != d[2] || crc(d + 3) != d[5]) return 1;
    *t = (int16_t)((1750UL * (d[0] << 8 | d[1]) + 0x8000) >> 16) - 450;
    *h = (1000UL * (d[3] << 8 | d[4]) + 0x8000) >> 16;
    return 0;
}

/* ---- Screen ---- */
static uint8_t picture[1024];
static void dot(uint8_t x, uint8_t y) {
    if (x < 128 && y < 64) picture[(y >> 3) * 128 + x] |= 1 << (y & 7);
}
static uint8_t letter(uint8_t x, uint8_t y, char c, uint8_t size) {
    for (uint8_t i = 0; i < sizeof font / sizeof *font; i++) {
        if ((char)pgm_read_byte(&font[i].c) != c) continue;
        for (uint8_t k = 0; k < 5 * size; k++) {
            uint8_t bits = pgm_read_byte(&font[i].column[k / size]);
            for (uint8_t r = 0; r < 7 * size; r++)
                if (bits >> (r / size) & 1) dot(x + k, y + r);
        }
    }
    return x + 6 * size;
}
static uint8_t words(uint8_t x, uint8_t y, const char *s, uint8_t size) {
    while (*s) x = letter(x, y, *s++, size);
    return x;
}
/* Tenths, such as -7.3 */
static uint8_t number(uint8_t x, uint8_t y, int16_t v, uint8_t size) {
    char s[7];
    uint8_t n = 6;
    uint16_t a = v < 0 ? -v : v;
    s[n] = 0;
    s[--n] = '0' + a % 10;
    s[--n] = '.';
    a /= 10;
    do s[--n] = '0' + a % 10;
    while ((a /= 10));
    if (v < 0) s[--n] = '-';
    return words(x, y, s + n, size);
}
static const uint8_t setup[] PROGMEM = {
    0x00,             /* commands follow */
    0xae,             /* off */
    0xa8, 63,         /* 64 lines */
    0x20, 0,          /* write along the lines */
    0x21, 0, 127,     /* all columns */
    0x22, 0, 7,       /* all lines */
    0xa1, 0xc8,       /* the header is at the top */
    0xda, 0x12, 0x81, 0x7f, 0xa6,
    0x8d, 0x14,       /* make the voltage for the pixels */
};
static void screen_on(uint8_t on) {
    wire_start(SCREEN, 0);
    wire_put(0x00);
    wire_put(on ? 0xaf : 0xae);
    wire_stop();
}
static void screen_setup(void) {
    wire_start(SCREEN, 0);
    for (uint8_t i = 0; i < sizeof setup; i++) wire_put(pgm_read_byte(&setup[i]));
    wire_stop();
}
static void screen_send(void) {
    wire_start(SCREEN, 0);
    wire_put(0x40);
    for (uint16_t i = 0; i < sizeof picture; i++) wire_put(picture[i]);
    wire_stop();
}

/* ---- What it shows ---- */
#define POINTS 34
#define STEP 3 /* pixels between two of them */
static int16_t past[POINTS];
static uint8_t count;
static uint8_t fahrenheit;

static int16_t shown(int16_t t) {
    return fahrenheit ? (t * 9L + (t < 0 ? -2 : 2)) / 5 + 320 : t;
}
static void numbers(int16_t t, uint16_t h) {
    words(0, 0, "TEMPERATURE", 1);
    uint8_t x = number(0, 14, shown(t), 3);
    x = letter(x, 14, '*', 1);
    letter(x, 14, fahrenheit ? 'F' : 'C', 3);
    words(0, 44, "HUMIDITY", 1);
    x = number(62, 42, h, 2);
    letter(x, 42, '%', 2);
}
static void graph(void) {
    int16_t least = past[0], most = past[0];
    for (uint8_t i = 1; i < count; i++) {
        if (past[i] < least) least = past[i];
        if (past[i] > most) most = past[i];
    }
    /* At least two degrees from top to bottom. */
    if (most - least < 20) {
        least -= (20 - (most - least)) / 2;
        most = least + 20;
    }
    number(0, 0, shown(most), 1);
    number(0, 56, shown(least), 1);
    for (uint8_t y = 0; y < 64; y += 3) dot(27, y);
    uint8_t before = 0;
    for (uint8_t x = 0; x <= (count - 1) * STEP; x++) {
        /* On the line from one measurement to the next. */
        uint8_t i = x / STEP, k = x % STEP;
        int16_t t = k ? (past[i] * (STEP - k) + past[i + 1] * k) / STEP : past[i];
        uint8_t y = 62 - (int32_t)(t - least) * 60 / (most - least);
        uint8_t a = y, z = y;
        if (x && before < y) a = before;
        if (x && before > y) z = before;
        for (; a <= z; a++) dot(28 + x, a);
        before = y;
    }
}

int main(void) {
#define OFF(port, bit) port.PIN##bit##CTRL = PORT_ISC_INPUT_DISABLE_gc;
    UNUSED_PINS(OFF)
    _PROTECTED_WRITE(CLKCTRL.MCLKCTRLB, CLKCTRL_PDIV_2X_gc | CLKCTRL_PEN_bm); /* 10 MHz */
    ALIVE_PORT.DIRSET = ALIVE_bm;
    PAGE_KEY_PINCTRL = UNIT_KEY_PINCTRL = PORT_PULLUPEN_bm;
    TCB0.CCMP = F_CPU / 1000 - 1;
    TCB0.INTCTRL = TCB_CAPT_bm;
    TCB0.CTRLA = TCB_ENABLE_bm;
    /* Rounded up, so that the bus is not faster than 400 kHz. */
    TWI0.MBAUD = (F_CPU + 799999UL) / 800000UL - 5;
    TWI0.MCTRLA = TWI_ENABLE_bm;
    TWI0.MSTATUS = TWI_BUSSTATE_IDLE_gc;
    sei();

    _delay_ms(2);
    command(0x3517); /* it may still sleep after a reset */
    _delay_us(250);
    screen_setup();
    uint8_t page = 0, on = 0;
    for (;;) {
        uint16_t start = millis();
        int16_t t = 0;
        uint16_t h = 0;
        ALIVE_PORT.OUTSET = ALIVE_bm;
        uint8_t bad = measure(&t, &h);
        if (!bad) {
            if (count == POINTS) memmove(past, past + 1, sizeof past - sizeof *past);
            else count++;
            past[count - 1] = t;
        }
        do {
            cli();
            uint8_t p = pressed;
            pressed = 0;
            sei();
            if (p & 1) page ^= 1;
            if (p & 2) fahrenheit ^= 1;
            memset(picture, 0, sizeof picture);
            if (bad) words(0, 28, "NO SENSOR", 2);
            else if (page) graph();
            else numbers(t, h);
            screen_send();
            /* Only now, so that nobody sees what was in its memory. */
            if (!on) screen_on(on = 1);
            ALIVE_PORT.OUTCLR = ALIVE_bm;
            while (!pressed && (uint16_t)(millis() - start) < 500) {}
        } while (pressed);
    }
}
