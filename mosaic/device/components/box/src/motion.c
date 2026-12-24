#include "motion.h"

#include <math.h>

#define DEGREES     57.29578f
#define SMOOTH_S    0.1f
#define UPRIGHT_G   0.55f // this much of gravity along the screen says which edge is up
#define FLAT_G      0.4f
#define TURN_DEG    60.0f // a quarter turn does not have to be exact
#define SETTLE_S    0.25f
#define TURNING_DPS 15.0f // slower than this is not a turn
#define DOWN_G      -0.8f
#define UP_G        -0.4f
#define DOWN_S      0.5f
#define SHAKE_G     1.0f // more than gravity
#define SHAKES      4
#define SHAKE_GAP_S 0.5f
#define SHAKE_PAUSE 1.5f
#define STILL_DPS   3.0f  // how much a sensor at rest varies
#define ZERO_MAX    25.0f // more is a movement, however even it is
#define STILL_S     1.0f

static unsigned turn_to(motion_t *m, int quarter)
{
    int turned = (quarter - m->quarter + 4) % 4;
    m->quarter = quarter;
    if (turned == 0 || !m->known) {
        return 0;
    }
    m->turned = turned == 3 ? -1 : turned;
    return MOTION_TURNED;
}

// Held up: gravity says which edge is on top
static unsigned check_upright(motion_t *m, bool calm, float dt)
{
    m->yaw = m->rest = 0;
    float angle = atan2f(m->x, m->y) * DEGREES;
    float off = remainderf(angle - m->quarter * 90, 360);
    int next = ((int)lroundf(angle / 90) + 4) % 4;
    if (m->known && fabsf(off) < TURN_DEG) {
        m->held = 0;
        return 0;
    }
    m->held = calm && next == m->next ? m->held + dt : 0;
    m->next = next;
    if (m->held < SETTLE_S) {
        return 0;
    }
    m->held = 0;
    unsigned happened = turn_to(m, next);
    m->known = true;
    return happened;
}

// Lying on a table: gravity says nothing, so count how far it was turned
static unsigned check_flat(motion_t *m, float gz, float dt)
{
    m->held = 0;
    m->yaw += gz * dt;
    m->rest = fabsf(gz) > TURNING_DPS ? 0 : m->rest + dt;
    if (m->rest < SETTLE_S) {
        return 0;
    }
    m->known = true;
    int turns = fabsf(m->yaw) >= TURN_DEG ? (int)lroundf(m->yaw / 90) : 0;
    m->yaw = 0;
    return turn_to(m, ((m->quarter + turns) % 4 + 4) % 4);
}

static unsigned check_face(motion_t *m, float dt)
{
    m->over = m->z < DOWN_G ? m->over + dt : 0;
    if (!m->face_down && m->over >= DOWN_S) {
        m->face_down = true;
        return MOTION_FACE_DOWN;
    }
    if (m->face_down && m->z > UP_G) {
        m->face_down = false;
        return MOTION_FACE_UP;
    }
    return 0;
}

static unsigned check_shake(motion_t *m, float force, float dt)
{
    m->since_peak += dt;
    m->pause -= dt;
    if (m->since_peak > SHAKE_GAP_S) {
        m->peaks = 0;
    }
    if (force < SHAKE_G / 2) {
        m->peak = false;
    } else if (force > SHAKE_G && !m->peak) {
        m->peak = true;
        m->since_peak = 0;
        m->peaks++;
    }
    if (m->peaks < SHAKES || m->pause > 0) {
        return 0;
    }
    m->peaks = 0;
    m->pause = SHAKE_PAUSE;
    return MOTION_SHAKEN;
}

unsigned motion_update(motion_t *m, const motion_sample_t *s, float dt)
{
    float follow = dt / (dt + SMOOTH_S);
    m->x += follow * (s->ax - m->x);
    m->y += follow * (s->ay - m->y);
    m->z += follow * (s->az - m->z);
    float force = fabsf(sqrtf(s->ax * s->ax + s->ay * s->ay + s->az * s->az) - 1);

    m->upright = hypotf(m->x, m->y) > (m->upright ? FLAT_G : UPRIGHT_G);
    unsigned happened = check_face(m, dt) | check_shake(m, force, dt);
    if (m->upright) {
        happened |= check_upright(m, force < 0.3f, dt);
    } else if (m->z > 0) {
        happened |= check_flat(m, s->gz, dt);
    } else {
        m->yaw = m->rest = m->held = 0;
    }
    return happened;
}

void motion_correct(motion_zero_t *z, float speed[3], float dt)
{
    bool still = true;
    for (int i = 0; i < 3; i++) {
        z->low[i] = z->still > 0 ? fminf(z->low[i], speed[i]) : speed[i];
        z->high[i] = z->still > 0 ? fmaxf(z->high[i], speed[i]) : speed[i];
        still = still && z->high[i] - z->low[i] < STILL_DPS && fabsf(speed[i]) < ZERO_MAX;
    }
    z->still = still ? z->still + dt : 0;
    for (int i = 0; i < 3; i++) {
        if (z->still >= STILL_S) {
            z->zero[i] = (z->low[i] + z->high[i]) / 2;
        }
        speed[i] -= z->zero[i];
    }
    if (z->still >= STILL_S) {
        z->still = 0;
    }
}
