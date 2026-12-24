// What the motion sensor's numbers mean: turned, shaken, face down. Plain C, tested by ./dev test box.
//
// Seen from the front, x points right, y up and z at the viewer. A device at rest measures +1 g upwards.
#pragma once

#include <stdbool.h>

typedef struct {
    float ax, ay, az; // g
    float gz;         // degrees per second around z, positive counterclockwise
} motion_sample_t;

enum {
    MOTION_TURNED = 1,
    MOTION_SHAKEN = 2,
    MOTION_FACE_DOWN = 4,
    MOTION_FACE_UP = 8,
};

// Start with all zeros
typedef struct {
    int quarter;    // turns counterclockwise from upright: 0-3
    int turned;     // the last turn: 1 counterclockwise, -1 clockwise, 2 half a turn
    bool face_down;
    // Private
    bool known, upright, peak;
    float x, y, z;  // smoothed
    float held, yaw, rest, over;
    float since_peak, pause;
    int next, peaks;
} motion_t;

// Returns what has just happened. `dt` is in seconds.
unsigned motion_update(motion_t *motion, const motion_sample_t *sample, float dt);

// A gyroscope at rest does not say zero. This learns what it says instead, whenever nothing has moved for a second.
typedef struct {
    float zero[3];
    float low[3], high[3], still; // private
} motion_zero_t;

// Corrects `speed` in place
void motion_correct(motion_zero_t *zero, float speed[3], float dt);
