// Native modules ask the servers of the platform's apps, as the device's owner (box_server_ask() in box.h). An app only lets
// devices do little: its calls under /v1/device/ (ADR-0059).
#include <stdlib.h>
#include <string.h>
#include "account.h"
#include "box_system.h"
#include "cJSON.h"
#include "loader.h"
#include "net.h"

#define NO_OWNER 409

typedef struct {
    unsigned module; // that asked
    char path[160];
    char *body;
    size_t size;      // of a file. JSON has none
    const char *type;
    box_answer_cb_t on_answer;
    void *user_data;
} ask_t;

static void ask_job(void *arg)
{
    ask_t *ask = arg;
    net_answer_t answer = {0};
    if (net_join() == NULL) {
        const char *token = account_token();
        if (token) {
            answer = net_request(&(net_request_t){
                .method = ask->body ? "POST" : NULL, .url = ask->path, .body = ask->body, .body_size = ask->size,
                .type = ask->type, .token = token});
        }
    }
    cJSON *json = answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    box_lock();
    if (loader_serial() == ask->module) {
        int status = answer.status ? answer.status : account_owner()[0] ? 0 : NO_OWNER;
        ask->on_answer(status, (const box_values_t *)json, ask->user_data);
    }
    box_unlock();
    cJSON_Delete(json);
    free(answer.data);
    free(ask->body);
    free(ask);
}

// Takes `body` over
static bool start(const char *path, char *body, size_t size, const char *type, box_answer_cb_t on_answer, void *user_data)
{
    ask_t *ask = calloc(1, sizeof(*ask));
    bool valid = ask && path[0] == '/' && strstr(path, "/api/v1/device/") && !strstr(path, "..") && loader_serial()
                 && strlcpy(ask->path, path, sizeof(ask->path)) < sizeof(ask->path);
    if (valid) {
        ask->module = loader_serial();
        ask->body = body;
        ask->size = size;
        ask->type = type;
        ask->on_answer = on_answer;
        ask->user_data = user_data;
        if (net_start(ask_job, ask)) {
            return true;
        }
    }
    free(body);
    free(ask);
    return false;
}

bool box_server_ask(const char *path, box_values_t *body, box_answer_cb_t on_answer, void *user_data)
{
    char *text = body ? box_values_write(body) : NULL;
    bool lost = body && text == NULL;
    box_values_free(body);
    return !lost && start(path, text, 0, NULL, on_answer, user_data);
}

bool box_server_send(const char *path, void *data, size_t size, const char *type, box_answer_cb_t on_answer, void *user_data)
{
    return start(path, data, size, type, on_answer, user_data);
}
