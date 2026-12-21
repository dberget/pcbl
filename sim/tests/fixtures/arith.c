/* The same sums on this computer and on the simulated chip. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#ifdef __AVR__
#include <avr/io.h>
#include <avr/pgmspace.h>
static void put(char c) {
    while (!(USART0.STATUS & USART_DREIF_bm)) {}
    USART0.TXDATAL = c;
}
#else
#include <stdio.h>
#define PROGMEM
#define pgm_read_byte(p) (*(p))
static void put(char c) { putchar(c); }
#endif
#ifndef SEED
#define SEED 1
#endif
static uint32_t x = SEED * 2654435761UL + 1, sum;
static uint32_t rnd(void) {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    /* Often an edge, where flags and carries go wrong. */
    if ((x & 0x700) == 0) return (uint32_t)0 - (x & 1);
    if ((x & 0x700) == 0x100) return x & 0x80808080UL;
    return x;
}
static void mix(uint32_t v) { sum = (sum << 5 | sum >> 27) ^ v; }
static void show(char c) {
    put(c);
    for (int8_t i = 28; i >= 0; i -= 4) put("0123456789abcdef"[sum >> i & 15]);
    put('\n');
}
#define OPS(T, U)                                                      \
    {                                                                  \
        volatile T va = (T)rnd(), vb = (T)rnd();                       \
        T a = va, b = vb;                                              \
        uint8_t s = rnd() % (8 * sizeof(T));                           \
        mix((uint32_t)(U)((U)a + (U)b));                               \
        mix((uint32_t)(U)((U)a - (U)b));                               \
        mix((uint32_t)(U)((U)a * (uint32_t)(U)b));                     \
        mix((uint32_t)(U)(a & b) + (uint32_t)(U)(a | b) * 3);          \
        mix((uint32_t)(U)(a ^ b) + (uint32_t)(U)~a);                   \
        mix((uint32_t)(U)((U)a << s));                                 \
        mix((uint32_t)(U)(a >> s));                                    \
        mix((a < b) | (a <= b) << 1 | (a == b) << 2 | (a > b) << 3);   \
        if (b != 0 && b != (T)-1) mix((uint32_t)(U)(a / b) ^ (uint32_t)(U)(a % b) << 1); \
        mix((uint32_t)(U)((U)0 - (U)a));                               \
        mix((a & 1) ? 5 : (a & 0x40) ? 6 : 7);                         \
    }
static const uint8_t table[] PROGMEM = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3};
static const uint16_t wide[] = {27182, 31415, 14142, 57721};
static int order(const void *a, const void *b) {
    int16_t p = *(const int16_t *)a, q = *(const int16_t *)b;
    return (p > q) - (p < q);
}
static uint32_t ackermann(uint16_t m, uint16_t n) {
    return m == 0 ? n + 1 : n == 0 ? ackermann(m - 1, 1) : ackermann(m - 1, ackermann(m, n - 1));
}
static uint8_t twice(uint8_t v) { return v * 2; }
static uint8_t less(uint8_t v) { return v - 1; }
int main(void) {
#ifdef __AVR__
    PORTB.DIRSET = 1 << 2;
    USART0.BAUD = 116;
    USART0.CTRLB = USART_TXEN_bm;
#endif
    for (uint8_t i = 0; i < 60; i++) OPS(uint8_t, uint8_t)
    show('a');
    for (uint8_t i = 0; i < 60; i++) OPS(int8_t, uint8_t)
    show('b');
    for (uint8_t i = 0; i < 60; i++) OPS(uint16_t, uint16_t)
    show('c');
    for (uint8_t i = 0; i < 60; i++) OPS(int16_t, uint16_t)
    show('d');
    for (uint8_t i = 0; i < 60; i++) OPS(uint32_t, uint32_t)
    show('e');
    for (uint8_t i = 0; i < 60; i++) OPS(int32_t, uint32_t)
    show('f');
    for (uint8_t i = 0; i < 40; i++) {
        uint64_t a = (uint64_t)rnd() << 32 | rnd(), b = rnd() | 1, c = a * b + a / b + a % b;
        mix(c);
        mix(c >> 32);
        mix(c >> (b & 63));
    }
    show('g');
    for (uint8_t i = 0; i < 40; i++) {
        /* Single precision is the same everywhere, if done right. */
        volatile float a = (int16_t)rnd(), b = (int16_t)rnd() / 16.0f + 0.25f;
        volatile float c = a * b, d = a / b, e = a + b, f = d - a;
        uint32_t v[4];
        memcpy(&v[0], (const void *)&c, 4);
        memcpy(&v[1], (const void *)&d, 4);
        memcpy(&v[2], (const void *)&e, 4);
        memcpy(&v[3], (const void *)&f, 4);
        for (uint8_t k = 0; k < 4; k++) mix(v[k]);
        mix((uint32_t)(int32_t)c);
        mix((a < b) | (a > b) << 1);
    }
    show('h');
    static int16_t list[60];
    for (uint8_t i = 0; i < 60; i++) list[i] = rnd();
    qsort(list, 60, sizeof *list, order);
    for (uint8_t i = 0; i < 60; i++) mix((uint16_t)list[i]);
    show('i');
    static char text[40], other[40];
    strcpy(text, "place R1 near U1");
    strcat(text, ", then route all");
    memmove(text + 3, text, 30);
    memcpy(other, text, 40);
    mix(strlen(text) + (memcmp(text, other, 40) == 0) + (strchr(text, 'U') - text) * 100);
    for (uint8_t i = 0; i < 40; i++) mix((uint8_t)text[i]);
    show('j');
    mix(ackermann(2, 5));
    uint8_t (*volatile step[2])(uint8_t) = {twice, less};
    uint8_t v = 77;
    for (uint8_t i = 0; i < 50; i++) v = step[rnd() & 1](v);
    mix(v);
    for (uint8_t i = 0; i < 16; i++) mix(pgm_read_byte(&table[i]) * (uint32_t)wide[i & 3]);
    show('k');
    put('.');
    put('\n');
#ifdef __AVR__
    for (;;) {}
#endif
    return 0;
}
