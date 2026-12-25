#include "pictures.h"

#include <stdlib.h>
#include <string.h>

#define ROOM  (7 * 512 * 1024) // bytes of pixels. The device has 8 MB for everything
#define LISTS 256

typedef struct entry {
    struct entry *next;
    uuid_t image;
    int side;
    uint16_t *pixels;
    uint32_t used;
} entry_t;

static entry_t *lists[LISTS]; // by the last byte of the id, which is random
static size_t total;
static uint32_t now;

static size_t size_of(const entry_t *entry) { return entry->pixels ? entry->side * entry->side * sizeof(uint16_t) : 0; }
static bool shows(const entry_t *entry, const uuid_t *image) { return memcmp(&entry->image, image, sizeof(*image)) == 0; }

static entry_t *find(const uuid_t *image, int side)
{
    entry_t *entry = lists[image->bytes[15]];
    while (entry && !(entry->side == side && shows(entry, image))) {
        entry = entry->next;
    }
    return entry;
}

picture_t pictures_find(const uuid_t *image, int side)
{
    entry_t *best = NULL;
    for (entry_t *entry = lists[image->bytes[15]]; entry; entry = entry->next) {
        if (entry->pixels && shows(entry, image)
            && (!best || entry->side == side || (best->side != side && entry->side > best->side))) {
            best = entry;
        }
    }
    if (best == NULL) {
        return (picture_t){0};
    }
    best->used = ++now;
    return (picture_t){best->pixels, best->side};
}

bool pictures_has(const uuid_t *image, int side) { return find(image, side) != NULL; }

static void drop(entry_t **link)
{
    entry_t *entry = *link;
    *link = entry->next;
    total -= size_of(entry);
    free(entry->pixels);
    free(entry);
}

static bool drop_oldest(void)
{
    entry_t **oldest = NULL;
    for (int i = 0; i < LISTS; i++) {
        for (entry_t **link = &lists[i]; *link; link = &(*link)->next) {
            if ((*link)->pixels && (!oldest || (*link)->used < (*oldest)->used)) {
                oldest = link;
            }
        }
    }
    if (oldest) {
        drop(oldest);
    }
    return oldest != NULL;
}

void pictures_add(const uuid_t *image, int side, uint16_t *pixels)
{
    entry_t *entry = find(image, side) ? NULL : malloc(sizeof(*entry));
    if (entry == NULL) {
        free(pixels);
        return;
    }
    entry_t **list = &lists[image->bytes[15]];
    *entry = (entry_t){.image = *image, .side = side, .pixels = pixels, .used = ++now};
    while (total + size_of(entry) > ROOM && drop_oldest()) {
    }
    entry->next = *list;
    *list = entry;
    total += size_of(entry);
}

void pictures_free(void)
{
    for (int i = 0; i < LISTS; i++) {
        while (lists[i]) {
            drop(&lists[i]);
        }
    }
}

int pictures_kb(void) { return total / 1024; }
