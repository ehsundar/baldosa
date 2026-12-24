#include "art.h"

#include <math.h>
#include <stdbool.h>

#define TWO_PI 6.2831853f

typedef struct {
    float r, g, b;
} color_t;

static float clamp(float value, float low, float high) { return value < low ? low : value > high ? high : value; }

static float smooth(float from, float to, float value)
{
    float t = clamp((value - from) / (to - from), 0, 1);
    return t * t * (3 - 2 * t);
}

static color_t mix(color_t a, color_t b, float t)
{
    return (color_t){a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t};
}

static uint32_t pack(color_t c, float opacity)
{
    return (uint32_t)(clamp(opacity, 0, 1) * 255) << 24 | (uint32_t)(clamp(c.r, 0, 1) * 255) << 16
           | (uint32_t)(clamp(c.g, 0, 1) * 255) << 8 | (uint32_t)(clamp(c.b, 0, 1) * 255);
}

// ---- Noise ----

static float hash(int x, int y, int seed)
{
    uint32_t h = (uint32_t)x * 374761393u + (uint32_t)y * 668265263u + (uint32_t)seed * 2246822519u;
    h = (h ^ h >> 13) * 1274126177u;
    return ((h ^ h >> 16) & 0xFFFF) / 65535.0f;
}

static float noise(float x, float y, int seed)
{
    int left = (int)(x + 64) - 64, top = (int)(y + 64) - 64; // rounds down, and is quicker than floorf()
    float u = x - left, v = y - top;
    u = u * u * (3 - 2 * u);
    v = v * v * (3 - 2 * v);
    float a = hash(left, top, seed), b = hash(left + 1, top, seed);
    float c = hash(left, top + 1, seed), d = hash(left + 1, top + 1, seed);
    return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v;
}

// ---- The ship: half of its outline from the nose down. The other half is its mirror image ----

typedef struct {
    float x, y;
} spot_t;

static const spot_t hull[] = {{0, 2}, {5, 12}, {9, 28}, {10, 46}, {12, 66}, {8, 80}, {0, 82}};
static const spot_t wing[] = {{7, 36}, {14, 44}, {36, 66}, {39, 78}, {28, 77}, {11, 72}, {7, 72}};
static const spot_t fin[] = {{35, 50}, {39, 54}, {40, 80}, {35, 80}};
static const spot_t glass[] = {{0, 20}, {3.6f, 27}, {4.6f, 36}, {3.4f, 44}, {0, 47}};

static bool is_inside(const spot_t *outline, int count, float x, float y)
{
    bool inside = false;
    for (int i = 0, j = count - 1; i < count; j = i++) {
        if ((outline[i].y > y) != (outline[j].y > y)
            && x < (outline[j].x - outline[i].x) * (y - outline[i].y) / (outline[j].y - outline[i].y) + outline[i].x) {
            inside = !inside;
        }
    }
    return inside;
}
#define IS_IN(outline, x, y) is_inside(outline, sizeof(outline) / sizeof(outline[0]), x, y)

static bool ship_color(float x, float y, color_t *color)
{
    float side = fabsf(x), light = x < 0 ? 1.0f : 0.72f; // from the left
    if (IS_IN(glass, side, y)) {
        *color = mix((color_t){0.55f, 0.95f, 1}, (color_t){0.05f, 0.35f, 0.75f}, (y - 20) / 27 + (x > 0 ? 0.2f : 0));
        return true;
    }
    if (IS_IN(hull, side, y)) {
        color_t white = {0.93f, 0.95f, 1}, grey = {0.45f, 0.51f, 0.64f};
        *color = mix(white, grey, clamp(0.55f * side / 11 + (x > 0 ? 0.35f : 0) + (y > 66 ? 0.25f : 0), 0, 1));
        if (y > 52 && y < 56) { // a stripe
            *color = (color_t){1 * light, 0.42f * light, 0.2f * light};
        }
        return true;
    }
    if (IS_IN(fin, side, y)) {
        *color = (color_t){1 * light, 0.42f * light, 0.2f * light};
        return true;
    }
    if (IS_IN(wing, side, y)) {
        float shade = light * (0.95f - 0.35f * (side - 7) / 32);
        *color = (color_t){0.42f * shade, 0.52f * shade, 0.78f * shade};
        if (side - 7 > (y - 36) * 0.98f - 4) { // the front edge catches the light
            *color = mix(*color, (color_t){0.8f, 0.9f, 1}, 0.6f * light);
        }
        return true;
    }
    return false;
}

void art_ship(uint32_t *pixels)
{
    enum { STEPS = 3 };
    for (int y = 0; y < ART_SHIP_H; y++) {
        for (int x = 0; x < ART_SHIP_W; x++) {
            color_t sum = {0, 0, 0}, color;
            int hits = 0;
            for (int i = 0; i < STEPS * STEPS; i++) { // smooth edges
                float px = x + (i % STEPS + 0.5f) / STEPS - ART_SHIP_W / 2.0f, py = y + (i / STEPS + 0.5f) / STEPS - 4;
                if (ship_color(px, py, &color)) {
                    sum = (color_t){sum.r + color.r, sum.g + color.g, sum.b + color.b};
                    hits++;
                }
            }
            pixels[y * ART_SHIP_W + x] =
                hits ? pack((color_t){sum.r / hits, sum.g / hits, sum.b / hits}, hits / (float)(STEPS * STEPS)) : 0;
        }
    }
}

// Yellow in the middle, then orange and blue around it, and a little different each time
void art_flame(uint32_t *pixels, int number)
{
    static const float lengths[] = {36, 42, 30};
    for (int y = 0; y < ART_FLAME_H; y++) {
        for (int x = 0; x < ART_FLAME_W; x++) {
            float down = y / lengths[number], side = fabsf(x + 0.5f - ART_FLAME_W / 2.0f);
            float width = 9 * (1 - down) + 2 + 2 * (noise(y * 0.3f, number * 7.0f, 5) - 0.5f);
            float heat = down < 1 ? clamp(1 - side / width, 0, 1) * (1 - down * down) : 0;
            float glow = down < 1.2f ? 0.35f * clamp(1 - side / (width * 2.0f), 0, 1) * clamp(1.2f - down, 0, 1) : 0;
            color_t color = heat > 0.45f ? mix((color_t){1, 0.75f, 0.25f}, (color_t){1, 1, 0.9f}, (heat - 0.45f) / 0.55f)
                                         : mix((color_t){0.25f, 0.45f, 1}, (color_t){1, 0.75f, 0.25f}, heat / 0.45f);
            pixels[y * ART_FLAME_W + x] = pack(color, clamp(heat * 2.2f, 0, 1) + glow);
        }
    }
}

void art_shot(uint32_t *pixels)
{
    for (int y = 0; y < ART_SHOT_H; y++) {
        for (int x = 0; x < ART_SHOT_W; x++) {
            float dx = x + 0.5f - ART_SHOT_W / 2.0f, dy = clamp(fabsf(y + 0.5f - ART_SHOT_H / 2.0f) - 10, 0, 99);
            float distance = sqrtf(dx * dx + dy * dy);
            float core = 1 - smooth(2, 4, distance), glow = 0.55f * (1 - smooth(2, 10, distance));
            pixels[y * ART_SHOT_W + x] = pack(mix((color_t){0.15f, 0.8f, 1}, (color_t){0.92f, 1, 1}, core), fmaxf(core, glow));
        }
    }
}

// ---- Asteroids: a lumpy ball with craters. It turns, but the light stays where it is ----

int art_rock_side(float radius) { return 2 * ((int)(radius * 1.18f) + 2); }

void art_rock(uint32_t *pixels, float radius, int number, float turn)
{
    enum { CRATERS = 5 };
    static const color_t colors[] = {{0.72f, 0.55f, 0.44f}, {0.60f, 0.58f, 0.62f}, {0.66f, 0.48f, 0.40f}};
    int side = art_rock_side(radius);
    float c = cosf(turn * TWO_PI), s = sinf(turn * TWO_PI);
    float bumps = 1.5f / radius;
    struct {
        float x, y, size;
    } craters[CRATERS];
    for (int i = 0; i < CRATERS; i++) {
        craters[i].x = 1.3f * (hash(i, 1, number) - 0.5f);
        craters[i].y = 1.3f * (hash(i, 2, number) - 0.5f);
        craters[i].size = 0.13f + 0.15f * hash(i, 3, number);
    }
    for (int py = 0; py < side; py++) {
        for (int px = 0; px < side; px++) {
            float x = px + 0.5f - side / 2.0f, y = py + 0.5f - side / 2.0f;
            float u = (x * c + y * s) / radius, v = (y * c - x * s) / radius; // on the rock itself
            float distance = sqrtf(u * u + v * v);
            if (distance > 1.2f) { // outside of the largest bump
                pixels[py * side + px] = 0;
                continue;
            }
            float around = distance > 0.01f ? 1 / distance : 0;
            float edge = 0.86f + 0.3f * noise(u * around * 1.6f + 5, v * around * 1.6f + 5, 11 + number);
            float cover = clamp((edge - distance) * radius + 0.5f, 0, 1);
            if (cover <= 0) {
                pixels[py * side + px] = 0;
                continue;
            }
            // Height in three places gives the slope, and with it the light
            float here = noise(u * 4 + 9, v * 4 + 9, 21 + number), right = noise((u + bumps) * 4 + 9, v * 4 + 9, 21 + number),
                  below = noise(u * 4 + 9, (v + bumps) * 4 + 9, 21 + number);
            float slope_u = (right - here) / bumps * 0.35f, slope_v = (below - here) / bumps * 0.35f, dark = 0;
            for (int i = 0; i < CRATERS; i++) {
                float size = craters[i].size, dx = u - craters[i].x, dy = v - craters[i].y;
                float square = dx * dx + dy * dy;
                if (square < 1.25f * 1.25f * size * size) {
                    float away = sqrtf(square) / size;
                    float wall = away < 1 ? away : -(1.25f - away) * 2.5f; // sinks inside, and has a rim
                    slope_u += 0.9f * wall * dx / size;
                    slope_v += 0.9f * wall * dy / size;
                    dark = fmaxf(dark, 0.22f * (1 - smooth(0.5f, 1, away)));
                }
            }
            float bulge = distance / edge, z = sqrtf(fmaxf(0.04f, 1 - bulge * bulge));
            float nu = u / edge - slope_u, nv = v / edge - slope_v;
            float nx = nu * c - nv * s, ny = nu * s + nv * c, length = sqrtf(nx * nx + ny * ny + z * z);
            float light = (-0.55f * nx - 0.62f * ny + 0.56f * z) / length;
            float level = 0.10f + 0.95f * fmaxf(light, 0) - dark + 0.12f * (here - 0.5f);
            color_t color = colors[number % 3];
            color = (color_t){color.r * level, color.g * level, color.b * level};
            float rim = smooth(0.75f, 1, bulge) * fmaxf(0, 0.6f * nx + 0.5f * ny) / length; // a little blue from behind
            color = mix(color, (color_t){0.25f, 0.4f, 0.8f}, 0.35f * rim);
            pixels[py * side + px] = pack(color, cover);
        }
    }
}

// ---- The sky: dark clouds in violet and blue, and stars that stand still ----

void art_sky(uint16_t *line, int y)
{
    static const uint8_t pattern[4][4] = {{0, 8, 2, 10}, {12, 4, 14, 6}, {3, 11, 1, 9}, {15, 7, 13, 5}}; // hides steps between colours
    for (int x = 0; x < 480; x++) {
        float cloud = 0.6f * noise(x / 120.0f, y / 120.0f, 31) + 0.28f * noise(x / 48.0f, y / 48.0f, 32)
                      + 0.12f * noise(x / 18.0f, y / 18.0f, 33);
        float violet = smooth(0.48f, 0.85f, cloud), blue = smooth(0.5f, 0.9f, 1 - cloud);
        color_t color = {0.20f * violet + 0.01f * blue, 0.03f * violet + 0.06f * blue, 0.26f * violet + 0.17f * blue};
        float star = hash(x, y, 41);
        if (star > 0.9988f) {
            float bright = 0.25f + 0.75f * hash(x, y, 42);
            color = (color_t){bright * 0.9f, bright * 0.93f, bright};
        }
        float shift = (pattern[y % 4][x % 4] + 0.5f) / 16;
        line[x] = (uint16_t)(color.r * 31 + shift) << 11 | (uint16_t)(color.g * 63 + shift) << 5 | (uint16_t)(color.b * 31 + shift);
    }
}
