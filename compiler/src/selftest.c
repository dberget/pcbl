/* Test of board @board@ after soldering, for @chip@. Written by pcbl, do not edit.
 *
 * First it looks for pins that are stuck or joined by solder. Then each light
 * shines and each buzzer sounds for a moment, and each button has to be pressed.
 * If the board has a net TX at PB2, it reports there at 115200 baud. In the end
 * all lights shine if all is well, and blink if not. */
#include <avr/io.h>
#include <stdint.h>
#ifndef F_CPU
#define F_CPU 3333333UL
#endif
#include <util/delay.h>

enum kind { OTHER, LIGHT, LIGHT_LOW, BUTTON, BUZZER };
static const struct pin {
    PORT_t *port;
    uint8_t bit;
    uint8_t kind;
    const char *net, *part;
} pins[] = {
@rows@};
#define PINS (sizeof pins / sizeof *pins)

static uint8_t faults;

static void say(const char *s) {
#if @send@
    for (; *s; s++) {
        while (!(USART0.STATUS & USART_DREIF_bm)) {}
        USART0.TXDATAL = *s;
    }
#else
    (void)s;
#endif
}
static void fault(const char *a, const char *b, const char *c) {
    faults++;
    say("FAULT ");
    say(a);
    say(b);
    say(c);
    say("\r\n");
}
static uint8_t high(const struct pin *p) { return p->port->IN >> p->bit & 1; }
static void pull(const struct pin *p) {
    p->port->DIRCLR = 1 << p->bit;
    (&p->port->PIN0CTRL)[p->bit] = PORT_PULLUPEN_bm;
}
static void drive(const struct pin *p, uint8_t on) {
    if (on) p->port->OUTSET = 1 << p->bit;
    else p->port->OUTCLR = 1 << p->bit;
    p->port->DIRSET = 1 << p->bit;
}
static uint8_t is_light(const struct pin *p) { return p->kind == LIGHT || p->kind == LIGHT_LOW; }
static void light(const struct pin *p, uint8_t on) { drive(p, on == (p->kind == LIGHT)); }

/* All pins are held up weakly, and one after the other is driven low. A light
 * pulls its own pin, so it is not read, but it still shows who follows it. */
static void shorts(void) {
    uint8_t stuck[PINS];
    for (uint8_t i = 0; i < PINS; i++) pull(&pins[i]);
    _delay_ms(2);
    for (uint8_t i = 0; i < PINS; i++) {
        stuck[i] = is_light(&pins[i]);
        if (stuck[i]) {
            /* A light gets its current for a moment. A short holds the pin. */
            light(&pins[i], 1);
            _delay_us(20);
            uint8_t ok = high(&pins[i]) == (pins[i].kind == LIGHT);
            pull(&pins[i]);
            if (!ok) fault(pins[i].net, " is shorted", "");
        }
        if (!stuck[i] && !high(&pins[i])) {
            stuck[i] = 1;
            fault(pins[i].net, " is stuck low", "");
        }
    }
    for (uint8_t i = 0; i < PINS; i++) {
        drive(&pins[i], 0);
        _delay_ms(1);
        for (uint8_t k = 0; k < PINS; k++)
            if (k != i && !stuck[k] && !high(&pins[k]) && (k > i || is_light(&pins[i])))
                fault(pins[i].net, " is joined to ", pins[k].net);
        pull(&pins[i]);
        _delay_ms(1);
    }
    /* Two lights cannot be read, but one that is driven low holds the other. */
    for (uint8_t i = 0; i < PINS; i++) {
        if (!is_light(&pins[i])) continue;
        drive(&pins[i], 1);
        _delay_ms(1);
        for (uint8_t k = i + 1; k < PINS; k++) {
            if (!is_light(&pins[k])) continue;
            /* Without its pull-up it only follows if something joins them. */
            (&pins[k].port->PIN0CTRL)[pins[k].bit] = 0;
            drive(&pins[k], 0);
            _delay_us(50);
            pins[k].port->DIRCLR = 1 << pins[k].bit;
            _delay_ms(1);
            if (high(&pins[k])) fault(pins[i].net, " is joined to ", pins[k].net);
            pull(&pins[k]);
        }
        pull(&pins[i]);
    }
}
static void sound(const struct pin *p) {
    for (uint16_t i = 0; i < 600; i++) {
        drive(p, i & 1);
        _delay_us(500);
    }
    pull(p);
}

int main(void) {
#if @send@
    PORTB.OUTSET = 1 << 2;
    PORTB.DIRSET = 1 << 2;
    USART0.BAUD = (uint16_t)(64.0 * F_CPU / (16.0 * 115200) + 0.5);
    USART0.CTRLB = USART_TXEN_bm;
#endif
    say("test of @board@\r\n");
    shorts();
    for (uint8_t i = 0; i < PINS; i++) {
        const struct pin *p = &pins[i];
        if (is_light(p)) {
            say("light ");
            say(p->part);
            say("\r\n");
            light(p, 1);
            _delay_ms(300);
            light(p, 0);
        } else if (p->kind == BUZZER) {
            say("sound ");
            say(p->part);
            say("\r\n");
            sound(p);
        }
    }
    for (uint8_t i = 0; i < PINS; i++) {
        const struct pin *p = &pins[i];
        if (p->kind != BUTTON) continue;
        say("press ");
        say(p->part);
        say("\r\n");
        /* Ten seconds for each. */
        uint16_t t = 0;
        while (high(p) && ++t < 2000) _delay_ms(5);
        if (t == 2000) fault(p->part, " was not seen", "");
        _delay_ms(20);
        for (t = 0; !high(p) && t < 2000; t++) _delay_ms(5);
        _delay_ms(20);
    }
    say(faults ? "NOT OK\r\n" : "ALL OK\r\n");
    for (uint8_t on = 1;; on ^= faults != 0) {
        for (uint8_t i = 0; i < PINS; i++)
            if (is_light(&pins[i])) light(&pins[i], on);
        _delay_ms(250);
    }
}
