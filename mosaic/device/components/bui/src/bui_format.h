// How BUI's typed values look as text. Plain C, tested by ./dev test bui.
#pragma once

#include <stdbool.h>
#include <stddef.h>

// 12345 becomes "12,345". `sign` also shows a plus.
void bui_format_number(char *text, size_t size, long long number, bool sign);
void bui_format_coins(char *text, size_t size, long long amount, bool sign);

// The time of day, `offset` seconds east of UTC: "14:05".
void bui_format_time(char *text, size_t size, const char *iso, int offset);
// "2026-12-24T14:05:00Z" becomes "24 Dec 2026", or "24 Dec 2026, 14:05" with the time. Anything
// else is copied.
void bui_format_date(char *text, size_t size, const char *iso, bool with_time);

// Are there Arabic letters in it?
bool bui_format_is_rtl(const char *text);

// `text` as LVGL can draw it, to be freed with free(). In a text with Arabic letters it takes the half-space for a Latin
// letter, which tears words apart, and turns the digits of a Persian number around. So the half-space becomes another
// mark without a width, digits become 0 to 9, and dashes and quotes the ones it knows. Other texts are only copied.
char *bui_format_rtl(const char *text);

// Up to two letters: "Ana Pérez" becomes "AP". `text` needs 9 bytes.
void bui_format_initials(char text[9], const char *name);
