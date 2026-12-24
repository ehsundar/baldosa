#include "baldosa_splash.h"
#include "baldosa_wordmark.h"

/* Positions are Q8 (256 = one pixel). Progress is Q12 (4096 = done). */
#define PX(v) ((int32_t)(v) * 256)
#define ONE 4096

#define BG    0x0B1310u
#define UNLIT 0x1F2A24u
#define GLOW  0x3A3A29u
#define GOLD  0xD4B26Au
#define LIGHT 0xE3C47Eu
#define CREAM 0xECE4D0u
#define ROSE  0xC4887Au
#define SLATE 0x6F7A70u

typedef struct { uint16_t *buf; int y0, y1; } band_t;

/* ---- timing curves ---- */
static int32_t progress(int32_t t, int32_t start, int32_t dur) {
    if (t <= start) return 0;
    if (t >= start + dur) return ONE;
    return (t - start) * ONE / dur;
}
/* Fast start, soft landing. s adds a small overshoot: 0 = none, 1.7 * 4096 = springy. */
static int32_t ease_out(int32_t p, int32_t s) {
    int32_t u = p - ONE;                       /* -4096..0 */
    int32_t u2 = (u * u) >> 12;                /*  0..4096 */
    int32_t u3 = -((u2 * -u) >> 12);           /* -4096..0 */
    return ONE + (((s + ONE) >> 4) * u3 >> 8) + ((s >> 4) * u2 >> 8);
}
/* 0 -> 1 -> 0 */
static int32_t bump(int32_t p) {
    int32_t h = (p * (ONE - p)) >> 10;
    return (h * h) >> 12;
}
static int32_t lerp(int32_t a, int32_t b, int32_t e) { return a + (int32_t)(((int64_t)(b - a) * e) >> 12); }
static uint32_t mix(uint32_t a, uint32_t b, int32_t e) {
    uint32_t o = 0;
    for (int s = 0; s <= 16; s += 8)
        o |= (uint32_t)(lerp((a >> s) & 255, (b >> s) & 255, e) & 255) << s;
    return o;
}

/* ---- pixels ---- */
static inline uint16_t swap16(uint16_t v) {
#ifdef BALDOSA_SWAP_BYTES
    return (uint16_t)(v << 8 | v >> 8);
#else
    return v;
#endif
}
static inline uint16_t rgb565(uint32_t c) {
    return swap16((uint16_t)(((c >> 8) & 0xF800) | ((c >> 5) & 0x07E0) | ((c >> 3) & 0x001F)));
}
/* a: 0..256 */
static inline void blend(uint16_t *p, uint32_t c, int32_t a) {
    uint16_t v = swap16(*p);
    int32_t r = (v >> 8) & 0xF8, g = (v >> 3) & 0xFC, b = (v << 3) & 0xF8;
    r |= r >> 5; g |= g >> 6; b |= b >> 5;
    r += (((int32_t)(c >> 16 & 255) - r) * a) >> 8;
    g += (((int32_t)(c >> 8 & 255) - g) * a) >> 8;
    b += (((int32_t)(c & 255) - b) * a) >> 8;
    *p = rgb565((uint32_t)r << 16 | (uint32_t)g << 8 | (uint32_t)b);
}
static int32_t isqrt(uint32_t n) {
    uint32_t r = 0, bit = 1u << 30;
    while (bit > n) bit >>= 2;
    while (bit) {
        if (n >= r + bit) { n -= r + bit; r = (r >> 1) + bit; } else r >>= 1;
        bit >>= 2;
    }
    return (int32_t)r;
}

/* Filled rounded rectangle with smooth edges. All sizes Q8. */
static void rrect(band_t *k, int32_t x, int32_t y, int32_t w, int32_t h, int32_t r, uint32_t c) {
    if (w < 64 || h < 64) return;
    if (r > w / 2) r = w / 2;
    if (r > h / 2) r = h / 2;
    int xa = x >> 8, xb = (x + w + 255) >> 8, ya = y >> 8, yb = (y + h + 255) >> 8;
    if (xa < 0) xa = 0;
    if (xb > BALDOSA_W) xb = BALDOSA_W;
    if (ya < k->y0) ya = k->y0;
    if (yb > k->y1) yb = k->y1;
    if (xa >= xb) return;
    uint16_t solid = rgb565(c);
    for (int py = ya; py < yb; py++) {
        int32_t dy = PX(py) + 128 - (y + h / 2);
        int32_t qy = (dy < 0 ? -dy : dy) - (h / 2 - r);
        /* pixels from fa to fb are fully covered, so they can be filled without maths */
        int32_t in = qy > 0 ? r : 0;
        int fa = (x + in + 511) >> 8, fb = (x + w - in - 256) >> 8;
        if (qy - r > -128) fb = fa; /* top or bottom edge row */
        uint16_t *row = k->buf + (py - k->y0) * BALDOSA_W;
        for (int px = xa; px < xb; px++) {
            if (px >= fa && px < fb) {
                int e = fb < xb ? fb : xb;
                while (px < e) row[px++] = solid;
                if (px >= xb) break;
            }
            int32_t dx = PX(px) + 128 - (x + w / 2);
            int32_t qx = (dx < 0 ? -dx : dx) - (w / 2 - r), d;
            if (qx > 0 && qy > 0) d = isqrt((uint32_t)(qx * qx) + (uint32_t)(qy * qy));
            else d = qx > qy ? qx : qy;
            int32_t a = 128 + r - d;
            if (a >= 256) row[px] = solid;
            else if (a > 0) blend(&row[px], c, a);
        }
    }
}
/* A square drawn at scale e (Q12) around its own centre. */
static void square(band_t *k, int32_t x, int32_t y, int size, int r, int32_t e, uint32_t c) {
    if (e <= 0) return;
    int32_t s = (PX(size) * (e >> 2)) >> 10, o = (PX(size) - s) / 2;
    rrect(k, x + o, y + o, s, s, (PX(r) * (e >> 2)) >> 10, c);
}

/* The name. Each letter has its own vertical offset; nothing shows below row 350. */
static void wordmark(band_t *k, int32_t t) {
    for (int i = 0; i < 7; i++) {
        int32_t p = progress(t, 470 + 35 * i, 280);
        if (!p) continue;
        int top = WORDMARK_Y + (int)((116 * (ONE - ease_out(p, 4500))) >> 12);
        int ca = wordmark_cut[i], cb = wordmark_cut[i + 1];
        for (int sy = 0; sy < WORDMARK_H; sy++) {
            int y = top + sy;
            if (y < k->y0 || y >= k->y1 || y >= 350) continue;
            uint16_t *row = k->buf + (y - k->y0) * BALDOSA_W + WORDMARK_X;
            const uint8_t *q = wordmark_rle + wordmark_row[sy];
            for (int x = 0; x < cb;) { /* one byte: level in the high 4 bits, run - 1 in the low 4 */
                int lv = *q >> 4, end = x + (*q & 15) + 1;
                q++;
                if (lv)
                    for (int c = x < ca ? ca : x; c < end && c < cb; c++) blend(&row[c], CREAM, lv * 256 / 15);
                x = end;
            }
        }
    }
}

void baldosa_splash_draw(uint32_t t_ms, int y0, int y1, uint16_t *buf) {
    static const int16_t row_y[5] = { -70, 26, 122, 356, 452 };
    band_t k = { buf, y0, y1 };
    int32_t t = t_ms < BALDOSA_INTRO_MS ? (int32_t)t_ms : BALDOSA_INTRO_MS;
    int32_t idle = t_ms < BALDOSA_INTRO_MS ? 0 : (int32_t)((t_ms - BALDOSA_INTRO_MS) % BALDOSA_IDLE_MS);

    uint16_t bg = rgb565(BG);
    for (int i = 0; i < (y1 - y0) * BALDOSA_W; i++) buf[i] = bg;

    /* how far each moving part has got */
    int32_t slide2 = lerp(PX(-384), 0, ease_out(progress(t, 90, 450), 2800)); /* row 2 comes from the left  */
    int32_t slide3 = lerp(PX(288), 0, ease_out(progress(t, 60, 520), 2000));  /* row 3 comes from the right */
    int32_t grow   = ease_out(progress(t, 530, 270), 6500);                   /* gold tile takes 2 x 2      */
    int32_t eaten  = ONE - progress(t, 530, 110);                             /* the tiles it replaces      */
    int32_t push   = PX(8) * bump(progress(t, 540, 300)) / ONE;               /* neighbours get nudged      */
    int32_t glow   = progress(t, 580, 180);
    int32_t lit    = progress(t, 260, 240);

    for (int r = 0; r < 5; r++) {
        for (int c = (r == 3 ? -3 : 0); c < (r == 2 ? 10 : 6); c++) {
            int32_t x = PX(-43 + 96 * c), y = PX(row_y[r]);
            int32_t start = r == 2 ? 30 : r == 3 ? 50 : 18 * c + 14 * r;
            int32_t pop = ease_out(progress(t, start, 210), 6900);
            uint32_t col = UNLIT;
            if (r == 2) x += slide2;
            if (r == 3) x += slide3;
            if (r == 2 && c == 3) continue; /* the gold tile, drawn last */
            if ((r == 1 && (c == 3 || c == 4)) || (r == 2 && c == 4)) pop = (pop * (eaten >> 2)) >> 10;
            if (r == 0 && (c == 3 || c == 4)) { col = mix(UNLIT, GLOW, glow); y -= push; }
            if ((r == 1 || r == 2) && c == 2) { col = mix(UNLIT, GLOW, glow); x -= push; }
            if ((r == 1 || r == 2) && c == 5) { col = mix(UNLIT, GLOW, glow); x += push; }
            if ((r == 2 && c == 0) || (r == 3 && c == 5)) col = mix(UNLIT, GOLD, lit);
            square(&k, x, y, 86, 10, pop, col);
            if (r == 3 && (c == 1 || c == 4)) { /* little pictures, with a hop while idle */
                int late = c == 4;
                int32_t in = ease_out(progress(t, 380 + 90 * late, 220), 9000);
                int32_t hop = PX(6) * bump(progress(idle, 700 + 160 * late, 340)) / ONE;
                square(&k, x + PX(30), y + PX(30) - hop, 26, 5, in, late ? SLATE : ROSE);
            }
        }
    }

    /* the gold tile: rides in on row 2, then grows up and to the right */
    int32_t size = lerp(PX(86), PX(182), grow);
    int32_t gx = PX(245) + slide2, gy = PX(208) - size, gr = lerp(PX(10), PX(14), grow);
    int32_t ring = lerp(0, PX(7), ease_out(progress(t, 740, 200), 7000));
    ring += PX(2) * bump(progress(idle, 100, 900)) / ONE;
    if (ring > 0) {
        int32_t gap = ring - PX(3);
        rrect(&k, gx - ring, gy - ring, size + 2 * ring, size + 2 * ring, gr + ring, LIGHT);
        if (gap > 0) rrect(&k, gx - gap, gy - gap, size + 2 * gap, size + 2 * gap, gr + gap, BG);
    }
    rrect(&k, gx, gy, size, size, gr, LIGHT);

    wordmark(&k, t);
}
