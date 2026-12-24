// Time zones and their summer time. Plain C, tested by ./dev test os. The table is made by board/zones.py.
#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef struct {
    const char *region, *place, *country; // "Europe", "London", "GB"
    const char *rule;                     // as POSIX writes it: GMT0BST,M3.5.0/1,M10.5.0
} zone_t;

extern const zone_t zones[];
extern const int zone_count;

// Seconds that local time is ahead of UTC then.
int zone_offset(const char *rule, int64_t utc);

// The one zone a country has. NULL if it has several, or is not known.
const zone_t *zone_of_country(const char *country);

const zone_t *zone_find(const char *place, const char *country);

// "Thu, 24 Dec 2026 15:53:35 GMT" as seconds since 1970, or 0.
int64_t zone_parse_date(const char *text);
