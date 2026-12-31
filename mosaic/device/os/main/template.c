#include "template.h"

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define PATH_MAX_SIZE 96

typedef struct {
    const cJSON *data;
    const cJSON *item; // inside $each, or NULL
} scope_t;

// Text that grows
typedef struct {
    char *text;
    size_t length, size;
} buffer_t;

static void append(buffer_t *buffer, const char *text, size_t length)
{
    if (buffer->length + length + 1 > buffer->size) {
        size_t size = (buffer->length + length + 1) * 2;
        char *grown = cJSON_malloc(size);
        if (grown == NULL) {
            return;
        }
        if (buffer->text) {
            memcpy(grown, buffer->text, buffer->length);
            cJSON_free(buffer->text);
        }
        buffer->text = grown;
        buffer->size = size;
    }
    memcpy(buffer->text + buffer->length, text, length);
    buffer->length += length;
    buffer->text[buffer->length] = '\0';
}

// Finds the next {{path}} in `text`. `start` and `end` surround it with its braces.
static bool next_placeholder(const char *text, const char **start, const char **end, char path[PATH_MAX_SIZE])
{
    for (const char *open = strstr(text, "{{"); open; open = strstr(open + 2, "{{")) {
        const char *close = strstr(open, "}}");
        if (close == NULL) {
            return false;
        }
        const char *from = open + 2, *to = close;
        while (from < to && *from == ' ') {
            from++;
        }
        while (to > from && to[-1] == ' ') {
            to--;
        }
        size_t length = to - from;
        if (length > 0 && length < PATH_MAX_SIZE
            && strspn(from, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-.") >= length) {
            memcpy(path, from, length);
            path[length] = '\0';
            *start = open;
            *end = close + 2;
            return true;
        }
    }
    return false;
}

static const cJSON *look_up(scope_t scope, const char *path)
{
    const cJSON *node = scope.data;
    bool first = true;
    while (node) {
        char key[PATH_MAX_SIZE];
        size_t length = strcspn(path, ".");
        if (length >= sizeof(key)) {
            return NULL;
        }
        memcpy(key, path, length);
        key[length] = '\0';
        if (first && scope.item && strcmp(key, "item") == 0) {
            node = scope.item;
        } else {
            node = cJSON_IsObject(node) ? cJSON_GetObjectItemCaseSensitive(node, key) : NULL;
        }
        first = false;
        if (path[length] == '\0') {
            break;
        }
        path += length + 1;
    }
    return node;
}

// Free the result with cJSON_free(). NULL only without memory.
static char *fill_in(scope_t scope, const char *text)
{
    buffer_t out = {0};
    const char *start, *end;
    char path[PATH_MAX_SIZE], number[24];
    while (next_placeholder(text, &start, &end, path)) {
        append(&out, text, start - text);
        const cJSON *value = look_up(scope, path);
        if (cJSON_IsString(value)) {
            append(&out, value->valuestring, strlen(value->valuestring));
        } else if (cJSON_IsNumber(value)) {
            append(&out, number, snprintf(number, sizeof(number), "%lld", (long long)value->valuedouble));
        } else if (cJSON_IsBool(value)) {
            const char *word = cJSON_IsTrue(value) ? "true" : "false";
            append(&out, word, strlen(word));
        }
        text = end;
    }
    append(&out, text, strlen(text));
    return out.text;
}

// The value at the path in node[key], which may itself hold placeholders
static const cJSON *refer(scope_t scope, const cJSON *node, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(node, key));
    char *path = text ? fill_in(scope, text) : NULL;
    const cJSON *found = path ? look_up(scope, path) : NULL;
    cJSON_free(path);
    return found;
}

static bool is_truthy(const cJSON *value)
{
    if (cJSON_IsNumber(value)) {
        return value->valuedouble != 0;
    }
    if (cJSON_IsString(value)) {
        return value->valuestring[0] != '\0';
    }
    if (cJSON_IsArray(value) || cJSON_IsObject(value)) {
        return value->child != NULL;
    }
    return cJSON_IsTrue(value);
}

static bool is_kept(scope_t scope, const cJSON *node)
{
    return (!cJSON_HasObjectItem(node, "$if") || is_truthy(refer(scope, node, "$if")))
           && (!cJSON_HasObjectItem(node, "$unless") || !is_truthy(refer(scope, node, "$unless")));
}

static cJSON *expand(scope_t scope, const cJSON *node);

static void add(cJSON *list, cJSON *entry)
{
    if (entry) {
        cJSON_AddItemToArray(list, entry);
    }
}

static cJSON *expand_list(scope_t scope, const cJSON *node)
{
    cJSON *list = cJSON_CreateArray();
    const cJSON *entry, *item;
    cJSON_ArrayForEach(entry, node) {
        if (!cJSON_IsObject(entry) || !cJSON_HasObjectItem(entry, "$each")) {
            add(list, expand(scope, entry));
            continue;
        }
        const cJSON *found = refer(scope, entry, "$each");
        if (cJSON_IsObject(found)) {
            add(list, expand((scope_t){scope.data, found}, entry));
        } else if (cJSON_IsArray(found)) {
            cJSON_ArrayForEach(item, found) {
                add(list, expand((scope_t){scope.data, item}, entry));
            }
        }
    }
    return list;
}

static cJSON *expand_object(scope_t scope, const cJSON *node)
{
    if (!is_kept(scope, node)) {
        return NULL;
    }
    if (cJSON_HasObjectItem(node, "$live")) { // looked up by whoever draws it, again and again
        const char *path = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(node, "$live"));
        char *text = path ? fill_in(scope, path) : NULL;
        cJSON *live = text ? cJSON_CreateObject() : NULL;
        if (live) {
            cJSON_AddStringToObject(live, "$live", text);
        }
        cJSON_free(text);
        return live;
    }
    if (cJSON_HasObjectItem(node, "$value")) {
        const cJSON *value = refer(scope, node, "$value");
        return value && !cJSON_IsNull(value) ? cJSON_Duplicate(value, true) : NULL;
    }
    cJSON *object = cJSON_CreateObject();
    const cJSON *field;
    cJSON_ArrayForEach(field, node) {
        cJSON *value = field->string[0] == '$' ? NULL : expand(scope, field);
        if (value) {
            cJSON_AddItemToObject(object, field->string, value);
        }
    }
    return object;
}

static cJSON *expand(scope_t scope, const cJSON *node)
{
    if (cJSON_IsString(node)) {
        char *text = fill_in(scope, node->valuestring);
        cJSON *result = text ? cJSON_CreateString(text) : NULL;
        cJSON_free(text);
        return result;
    }
    if (cJSON_IsArray(node)) {
        return expand_list(scope, node);
    }
    if (cJSON_IsObject(node)) {
        return expand_object(scope, node);
    }
    return node == NULL || cJSON_IsNull(node) ? NULL : cJSON_Duplicate(node, false);
}

cJSON *template_expand(const cJSON *template, const cJSON *data)
{
    return expand((scope_t){data, NULL}, template);
}
