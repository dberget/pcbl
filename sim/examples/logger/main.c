/* Temperature and humidity logger for the board in this folder.
 *
 * Once a second it wakes the SHTC3, measures, prints a line over the serial
 * header at 115200 baud and blinks the LED. In between it sleeps.
 *
 * No pin number is written here. They come from board.U2.h, which pcbl writes. */
#include <avr/interrupt.h>
#include <avr/sleep.h>
#include <stdint.h>
#include <util/delay.h>

#include "board.U2.h"

#define SHTC3 0x70

ISR(RTC_PIT_vect) { RTC.PITINTFLAGS = RTC_PI_bm; }

static void put(char c) {
    while (!(USART0.STATUS & USART_DREIF_bm)) {}
    USART0.STATUS = USART_TXCIF_bm;
    USART0.TXDATAL = c;
}
static void print(const char *s) {
    while (*s) put(*s++);
}
/* A number in hundredths. */
static void print_hundredths(int32_t v) {
    char digits[10];
    uint8_t n = 0;
    if (v < 0) {
        put('-');
        v = -v;
    }
    do {
        digits[n++] = '0' + v % 10;
        v /= 10;
    } while (v || n < 3);
    while (n) {
        put(digits[--n]);
        if (n == 2) put('.');
    }
}

/* Zero if the sensor answers. */
static uint8_t wire_done(uint8_t flag) {
    while (!(TWI0.MSTATUS & flag)) {}
    return TWI0.MSTATUS & (TWI_RXACK_bm | TWI_ARBLOST_bm | TWI_BUSERR_bm);
}
static uint8_t wire_start(uint8_t read) {
    TWI0.MADDR = SHTC3 << 1 | read;
    return wire_done(TWI_WIF_bm | TWI_RIF_bm);
}
static void wire_stop(void) { TWI0.MCTRLB = TWI_ACKACT_NACK_gc | TWI_MCMD_STOP_gc; }

static uint8_t command(uint16_t c) {
    uint8_t bad = wire_start(0);
    if (!bad) {
        TWI0.MDATA = c >> 8;
        bad = wire_done(TWI_WIF_bm);
    }
    if (!bad) {
        TWI0.MDATA = c;
        bad = wire_done(TWI_WIF_bm);
    }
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
static uint8_t measure(uint16_t *t, uint16_t *h) {
    uint8_t d[6];
    if (command(0x3517)) return 1; /* wake up */
    _delay_us(250);
    if (command(0x7866)) return 2; /* temperature first, without stretching */
    _delay_ms(13);
    if (wire_start(1)) {
        wire_stop();
        return 3;
    }
    for (uint8_t i = 0; i < 6; i++) {
        if (i) {
            TWI0.MCTRLB = TWI_ACKACT_ACK_gc | TWI_MCMD_RECVTRANS_gc;
            wire_done(TWI_RIF_bm);
        }
        d[i] = TWI0.MDATA;
    }
    wire_stop();
    if (crc(d) != d[2] || crc(d + 3) != d[5]) return 4;
    if (command(0xb098)) return 5; /* sleep */
    *t = d[0] << 8 | d[1];
    *h = d[3] << 8 | d[4];
    return 0;
}

int main(void) {
#define OFF(port, bit) port.PIN##bit##CTRL = PORT_ISC_INPUT_DISABLE_gc;
    UNUSED_PINS(OFF)

    LED_DRIVE_PORT.DIRSET = LED_DRIVE_bm;
    TX_PORT.OUTSET = TX_bm;
    TX_PORT.DIRSET = TX_bm;
    USART0.BAUD = (uint16_t)(64.0 * F_CPU / (16.0 * 115200) + 0.5);
    USART0.CTRLB = USART_TXEN_bm;

    /* Rounded up, so that the bus is not faster than 100 kHz. */
    TWI0.MBAUD = (F_CPU + 199999UL) / 200000UL - 5;
    TWI0.MCTRLA = TWI_ENABLE_bm;
    TWI0.MSTATUS = TWI_BUSSTATE_IDLE_gc;

    /* A wake-up each second from the 32 kHz oscillator. */
    RTC.PITINTCTRL = RTC_PI_bm;
    RTC.PITCTRLA = RTC_PERIOD_CYC32768_gc | RTC_PITEN_bm;
    set_sleep_mode(SLEEP_MODE_PWR_DOWN);
    sei();

    print("logger\r\n");
    for (;;) {
        uint16_t t, h;
        uint8_t bad = measure(&t, &h);
        if (bad) {
            print("sensor error ");
            put('0' + bad);
        } else {
            LED_DRIVE_PORT.OUTSET = LED_DRIVE_bm;
            print("T ");
            print_hundredths((int32_t)((17500UL * t + 0x8000) >> 16) - 4500);
            print(" C, RH ");
            print_hundredths((10000UL * h + 0x8000) >> 16);
            print(" %");
        }
        print("\r\n");
        /* Asleep, the serial port stops, so let it finish. */
        while (!(USART0.STATUS & USART_TXCIF_bm)) {}
        _delay_ms(20);
        LED_DRIVE_PORT.OUTCLR = LED_DRIVE_bm;
        sleep_mode();
    }
}
