// Movements as the motion sensor would measure them
#include <stdio.h>
#include "../src/motion.c"

#define DT 0.02f

static int failed;

static void expect(const char *what, int got, int wanted)
{
    if (got != wanted) {
        printf("FAILED: %s: %d instead of %d\n", what, got, wanted);
        failed++;
    }
}

static unsigned run(motion_t *m, motion_sample_t sample, float seconds)
{
    unsigned happened = 0;
    for (float t = 0; t < seconds; t += DT) {
        happened |= motion_update(m, &sample, DT);
    }
    return happened;
}

static const motion_sample_t up = {0, 1, 0, 0}, right_up = {1, 0, 0, 0}, left_up = {-1, 0, 0, 0},
                             upside_down = {0, -1, 0, 0}, flat = {0, 0, 1, 0}, over = {0, 0, -1, 0};

int main(void)
{
    motion_t m = {0};
    expect("the first position is not a turn", run(&m, right_up, 1), 0);
    expect("but it is known", m.quarter, 1);

    m = (motion_t){0};
    run(&m, up, 1);
    expect("counterclockwise", run(&m, right_up, 1), MOTION_TURNED);
    expect("its direction", m.turned, 1);
    expect("back", run(&m, up, 1), MOTION_TURNED);
    expect("back is clockwise", m.turned, -1);
    expect("clockwise", run(&m, left_up, 1), MOTION_TURNED);
    expect("left edge up", m.quarter, 3);
    expect("half a turn", run(&m, right_up, 1), MOTION_TURNED);
    expect("has no direction", m.turned, 2);
    expect("upside down", run(&m, upside_down, 1), MOTION_TURNED);
    expect("quarter 2", m.quarter, 2);

    m = (motion_t){0};
    run(&m, up, 1);
    expect("leaning by 45 degrees", run(&m, (motion_sample_t){0.707f, 0.707f, 0, 0}, 2), 0);
    expect("laid down", run(&m, flat, 1), 0);
    expect("turning on the table", run(&m, (motion_sample_t){0, 0, 1, 180}, 0.5f), 0);
    expect("counts once it rests", run(&m, flat, 1), MOTION_TURNED);
    expect("counterclockwise on the table", m.quarter, 1);
    run(&m, (motion_sample_t){0, 0, 1, -180}, 0.5f);
    expect("clockwise on the table", run(&m, flat, 1), MOTION_TURNED);
    expect("is where it was", m.quarter, 0);
    run(&m, (motion_sample_t){0, 0, 1, 90}, 0.4f);
    expect("a nudge", run(&m, flat, 1), 0);
    expect("a sensor that is a little off", run(&m, (motion_sample_t){0, 0, 1, 5}, 60), 0);

    expect("put on its face", run(&m, over, 1), MOTION_FACE_DOWN);
    expect("moved there", run(&m, (motion_sample_t){0, 0, -1, 200}, 1), 0);
    expect("picked up", run(&m, flat, 1), MOTION_FACE_UP);

    unsigned happened = 0;
    for (int i = 0; i < 3; i++) {
        happened |= run(&m, (motion_sample_t){2.5f, 0, 1, 0}, 0.08f) | run(&m, (motion_sample_t){-2.5f, 0, 1, 0}, 0.08f)
                    | run(&m, flat, 0.06f);
    }
    expect("three jolts", happened & MOTION_SHAKEN, 0);
    run(&m, flat, 2);
    happened = 0;
    for (int i = 0; i < 6; i++) {
        happened |= run(&m, (motion_sample_t){2.5f, 0, 1, 0}, 0.08f) | run(&m, flat, 0.06f);
    }
    expect("shaken", happened & MOTION_SHAKEN, MOTION_SHAKEN);

    motion_zero_t zero = {0};
    float speed[3];
    for (int i = 0; i < 100; i++) {
        speed[0] = 10 + (i % 2), speed[1] = -4, speed[2] = 0;
        motion_correct(&zero, speed, DT);
    }
    expect("what it says at rest is zero", fabsf(speed[0]) < 1 && fabsf(speed[1]) < 1, 1);
    for (int i = 0; i < 100; i++) {
        speed[0] = 100 + 10, speed[1] = -4, speed[2] = 0;
        motion_correct(&zero, speed, DT);
    }
    expect("an even movement is not rest", lroundf(speed[0] / 10), 10);
    printf(failed ? "%d failed\n" : "all movements recognised\n", failed);
    return failed != 0;
}
