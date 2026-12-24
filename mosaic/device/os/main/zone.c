#include "zone.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DAY 86400

const zone_t zones[] = {
#include "zones.inc"
};
const int zone_count = sizeof(zones) / sizeof(zones[0]);

// ---- The calendar ----

// Days from 1970 to a date, after Howard Hinnant's days_from_civil()
static int64_t days_to(int year, int month, int day)
{
    year -= month <= 2;
    int64_t era = (year >= 0 ? year : year - 399) / 400;
    int of_era = year - era * 400, of_year = (153 * (month + (month > 2 ? -3 : 9)) + 2) / 5 + day - 1;
    return era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468;
}

static int year_of(int64_t seconds)
{
    int year = 1970 + seconds / (365.2425 * DAY);
    while (seconds < days_to(year, 1, 1) * DAY) {
        year--;
    }
    while (seconds >= days_to(year + 1, 1, 1) * DAY) {
        year++;
    }
    return year;
}

// ---- Rules ----

// "GMT" or "<+0330>"
static const char *skip_name(const char *text)
{
    if (*text == '<') {
        const char *end = strchr(text, '>');
        return end ? end + 1 : text + strlen(text);
    }
    return text + strspn(text, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ");
}

// "-3:30" in seconds
static int read_time(const char **text)
{
    int sign = **text == '-' ? -1 : 1, seconds = 0, unit = 3600;
    *text += **text == '-' || **text == '+';
    for (;;) {
        char *end;
        seconds += strtol(*text, &end, 10) * unit;
        *text = end;
        if (*end != ':') {
            return sign * seconds;
        }
        unit /= 60;
        (*text)++;
    }
}

// ",M10.5.0/3": the last (5) Sunday (0) of October at 3:00, in seconds since 1970 on the clocks there
static int64_t read_change(const char **text, int year)
{
    int month, week, weekday, length = 0;
    if (sscanf(*text, ",M%d.%d.%d%n", &month, &week, &weekday, &length) != 3) {
        *text += strlen(*text);
        return 0;
    }
    *text += length;
    int time = 2 * 3600;
    if (**text == '/') {
        (*text)++;
        time = read_time(text);
    }
    int64_t first = days_to(year, month, 1), next = month == 12 ? days_to(year + 1, 1, 1) : days_to(year, month + 1, 1);
    int64_t day = first + ((weekday - (first + 4)) % 7 + 7) % 7 + 7 * (week - 1); // 1970 began on a Thursday
    while (day >= next) {
        day -= 7;
    }
    return day * DAY + time;
}

int zone_offset(const char *rule, int64_t utc)
{
    const char *at = skip_name(rule);
    int normal = -read_time(&at); // POSIX counts to the west
    if (*at == '\0') {
        return normal;
    }
    at = skip_name(at);
    int summer = *at == ',' || *at == '\0' ? normal + 3600 : -read_time(&at);
    int year = year_of(utc + normal);
    int64_t begins = read_change(&at, year) - normal, ends = read_change(&at, year) - summer;
    bool is_summer = begins < ends ? utc >= begins && utc < ends : utc >= begins || utc < ends; // south of the equator
    return is_summer ? summer : normal;
}

// ---- The table ----

const zone_t *zone_of_country(const char *country)
{
    const zone_t *found = NULL;
    for (int i = 0; i < zone_count; i++) {
        if (strcmp(zones[i].country, country) == 0) {
            if (found) {
                return NULL;
            }
            found = &zones[i];
        }
    }
    return found;
}

const zone_t *zone_find(const char *place, const char *country)
{
    for (int i = 0; i < zone_count; i++) {
        if (strcmp(zones[i].place, place) == 0 && strcmp(zones[i].country, country) == 0) {
            return &zones[i];
        }
    }
    return NULL;
}

int64_t zone_parse_date(const char *text)
{
    static const char months[] = "JanFebMarAprMayJunJulAugSepOctNovDec";
    int day, year, hour, minute, second;
    char month[4];
    if (sscanf(text, "%*3s, %d %3s %d %d:%d:%d GMT", &day, month, &year, &hour, &minute, &second) != 6) {
        return 0;
    }
    const char *found = strstr(months, month);
    if (found == NULL || (found - months) % 3 || strlen(month) != 3 || year < 2026 || year > 2099) {
        return 0;
    }
    return days_to(year, (found - months) / 3 + 1, day) * DAY + hour * 3600 + minute * 60 + second;
}
