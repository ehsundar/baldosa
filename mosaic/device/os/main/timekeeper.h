// Sets the clock from the internet (mosaic/docs/time.md): UTC from the platform's answers, the time zone from the country or
// from the user, summer time from zone.c. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include <stdint.h>

void timekeeper_init(void);

// The platform has just said what time it is, and which country this is ("GB", or empty).
void timekeeper_take_utc(int64_t utc);
void timekeeper_take_country(const char *country);

bool timekeeper_is_on(void);
void timekeeper_set_on(bool on);

// Is the clock set by itself now? Then there is nothing for the user to do.
bool timekeeper_is_automatic(void);

const char *timekeeper_place(void); // "London", or "Choose"
const char *timekeeper_todo(void);  // what the user should do, or empty

// Open the page to choose a zone.
void timekeeper_choose(void);
