#include "wordmark.h"

#include <math.h>
#include <stdlib.h>
#include "wordmark.inc"

#define SCALE   0.128f // the font at 128 px, and its outlines have 1000 units
#define MARGIN  0.25f  // centres the name in the mask
#define STEPS   8      // lines per curve. The largest curve is about 40 px long
#define COLUMNS (WORDMARK_WIDTH + 2) // the edge at the right end still writes to the next two

typedef struct {
    float x, y;
} point_t;

// Every edge adds, per row, by how much it changes the covered part of the pixels from there to the right.
// Adding these up along a row gives the covered part of each pixel, so corners and curves come out smooth.
static void add_line(float *changes, point_t from, point_t to)
{
    if (from.y == to.y) {
        return;
    }
    float direction = from.y < to.y ? 1 : -1;
    if (direction < 0) {
        point_t swap = from;
        from = to;
        to = swap;
    }
    float slope = (to.x - from.x) / (to.y - from.y);
    for (int row = (int)from.y; row < WORDMARK_HEIGHT && row < to.y; row++) {
        float top = fmaxf(from.y, row), bottom = fminf(to.y, row + 1);
        float x1 = from.x + (top - from.y) * slope, x2 = from.x + (bottom - from.y) * slope;
        float left = fminf(x1, x2), right = fmaxf(x1, x2);
        float *line = changes + row * COLUMNS;
        // In pieces that each stay within one column
        for (int column = (int)left; column <= (int)right; column++) {
            float start = fmaxf(left, column), end = fminf(right, column + 1);
            float height = right > left ? (bottom - top) * (end - start) / (right - left) : bottom - top;
            float beside = (start + end) / 2 - column; // the part of this pixel that is left of the edge
            line[column] += direction * height * (1 - beside);
            line[column + 1] += direction * height * beside;
        }
    }
}

static void add_curve(float *changes, point_t from, point_t control, point_t to)
{
    point_t last = from;
    for (int i = 1; i <= STEPS; i++) {
        float t = (float)i / STEPS, a = (1 - t) * (1 - t), b = 2 * t * (1 - t), c = t * t;
        point_t next = {a * from.x + b * control.x + c * to.x, a * from.y + b * control.y + c * to.y};
        add_line(changes, last, next);
        last = next;
    }
}

static point_t point_at(const int16_t *numbers, int x)
{
    return (point_t){MARGIN + (numbers[0] + x) * SCALE, MARGIN + numbers[1] * SCALE};
}

_Static_assert(sizeof(letters) / sizeof(letters[0]) == WORDMARK_LETTERS, "WORDMARK_LETTERS is wrong");

void wordmark_letter(int index, int *left, int *right)
{
    *left = (int)(MARGIN + letters[index].left * SCALE);
    *right = (int)ceilf(MARGIN + letters[index].right * SCALE);
}

bool wordmark_draw(uint8_t *mask, int stride)
{
    float *changes = calloc(COLUMNS * WORDMARK_HEIGHT, sizeof(*changes));
    if (changes == NULL) {
        return false;
    }
    for (int i = 0; i < WORDMARK_LETTERS; i++) {
        // Per contour: how many curves, the start, then a control point and an end for each. Ends with 0
        const int16_t *numbers = letters[i].outline;
        for (int curves; (curves = *numbers++) > 0;) {
            point_t last = point_at(numbers, letters[i].x);
            for (numbers += 2; curves > 0; curves--, numbers += 4) {
                point_t end = point_at(numbers + 2, letters[i].x);
                add_curve(changes, last, point_at(numbers, letters[i].x), end);
                last = end;
            }
        }
    }
    for (int y = 0; y < WORDMARK_HEIGHT; y++) {
        float covered = 0;
        for (int x = 0; x < WORDMARK_WIDTH; x++) {
            covered += changes[y * COLUMNS + x];
            mask[y * stride + x] = (uint8_t)(fminf(fabsf(covered), 1) * 255 + 0.5f);
        }
    }
    free(changes);
    return true;
}
