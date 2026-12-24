// Requests to the platform and the bucket. They run one after the other in a task of their own, which keeps
// the radio on while there is work and a little longer.
#pragma once

#include <stdbool.h>
#include <stddef.h>

#define NET_ANSWER_MAX (128 * 1024)

typedef struct {
    const char *method; // GET if NULL
    const char *url;    // or a path on the platform
    const char *body;   // JSON, or NULL
    size_t body_size;   // if it is something else, of this type
    const char *type;
    const char *etag;   // ask only for something else than this, or NULL
    const char *token;  // access token of the owner, or NULL
    bool as_device;     // prove which device this is. Only for mosaic's own server
    // Gets the body of a 200 piece by piece, for what does not fit in memory; `data` then stays NULL. After it
    // returns false it is not called again, and the status is 0.
    bool (*receive)(void *arg, const void *data, size_t size);
    void *arg;
} net_request_t;

typedef struct {
    int status;    // 0 if the server could not be reached
    char *data;    // at most NET_ANSWER_MAX, in PSRAM with a zero at the end, or NULL. Free it
    size_t size;
    char etag[80]; // empty if there was none
} net_answer_t;

// Run `job` in the network task. Returns false if there are too many. Call with the LVGL lock held; the job itself runs without it.
bool net_start(void (*job)(void *arg), void *arg);

// The same before all others that wait, for what the user is looking at.
bool net_start_first(void (*job)(void *arg), void *arg);

// The last time it tried, the device did not reach the platform. False until the first try after a start.
bool net_is_cut_off(void);

// How long the radio stays on after the last job, at least 15 s. With power from USB it can stay on until the next one.
void net_set_linger(int seconds);

// The rest is only for jobs.

// Returns NULL, or why there is no network.
const char *net_join(void);

net_answer_t net_request(const net_request_t *request);

// This device, as mosaic's server knows it. `secret` is made on the first call.
#define NET_ID_SIZE     13
#define NET_SECRET_SIZE 65 // 32 random bytes in hexadecimal
void net_get_identity(char id[NET_ID_SIZE], char secret[NET_SECRET_SIZE]);
