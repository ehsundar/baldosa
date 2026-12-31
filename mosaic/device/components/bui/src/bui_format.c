#include "bui_format.h"

#include <stdio.h>
#include <string.h>

void bui_format_number(char *text, size_t size, long long number, bool sign)
{
    char digits[24], grouped[32];
    unsigned long long positive = number < 0 ? 0ULL - (unsigned long long)number : (unsigned long long)number;
    int length = snprintf(digits, sizeof(digits), "%llu", positive), used = 0;
    for (int i = 0; i < length; i++) {
        if (i > 0 && (length - i) % 3 == 0) {
            grouped[used++] = ',';
        }
        grouped[used++] = digits[i];
    }
    grouped[used] = '\0';
    // The fonts have no real minus sign, and an en dash looks closest to it
    snprintf(text, size, "%s%s", number < 0 ? "\u2013" : sign && number > 0 ? "+" : "", grouped);
}

void bui_format_coins(char *text, size_t size, long long amount, bool sign)
{
    char number[40];
    bui_format_number(number, sizeof(number), amount, sign);
    snprintf(text, size, "%s \u00A2", number);
}

void bui_format_date(char *text, size_t size, const char *iso, bool with_time)
{
    static const char months[][4] = {"Jan", "Feb", "Mar", "Apr", "May", "Jun",
                                     "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};
    int year, month, day, hour, minute;
    if (sscanf(iso, "%4d-%2d-%2dT%2d:%2d", &year, &month, &day, &hour, &minute) != 5 || month < 1 || month > 12) {
        snprintf(text, size, "%s", iso);
    } else if (with_time) {
        snprintf(text, size, "%d %s %d, %02d:%02d", day, months[month - 1], year, hour, minute);
    } else {
        snprintf(text, size, "%d %s %d", day, months[month - 1], year);
    }
}

void bui_format_time(char *text, size_t size, const char *iso, int offset)
{
    int hour, minute;
    if (sscanf(iso, "%*4d-%*2d-%*2dT%2d:%2d", &hour, &minute) != 2) {
        snprintf(text, size, "%s", iso);
        return;
    }
    int minutes = (((hour * 60 + minute + offset / 60) % 1440) + 1440) % 1440;
    snprintf(text, size, "%02d:%02d", minutes / 60, minutes % 60);
}

// Copies one UTF-8 character and returns its length.
static size_t copy_character(char *text, const char *from)
{
    size_t length = from[0] ? 1 : 0;
    while (length && length < 4 && (from[length] & 0xC0) == 0x80) {
        length++;
    }
    memcpy(text, from, length);
    text[length] = '\0';
    return length;
}

void bui_format_initials(char text[9], const char *name)
{
    size_t used = copy_character(text, name + strspn(name, " "));
    const char *last = strrchr(name, ' ');
    if (used && last && last[1]) {
        copy_character(text + used, last + 1);
    }
}
