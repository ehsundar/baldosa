// Who this device is paired with (mosaic/docs/pairing.md). Call with the LVGL lock held unless noted otherwise.
#pragma once

#include <stdbool.h>
#include <stddef.h>

#define ACCOUNT_OWNER_SIZE 64

// The owner's name as last heard from the server, or an empty text.
const char *account_owner(void);

const char *account_code(void);    // to type on the website. Empty until the server has answered
const char *account_problem(void); // of the last request, or empty
bool account_is_busy(void);

void account_refresh(void); // ask the server, in the background
void account_release(void); // let go of the owner
void account_enter_code(void); // open the page for the six digits
void account_moved(void);   // there is another server now: forget what belongs to the old one

// ---- For network jobs, without the lock ----

// Tell the server that this device is there. Returns false if it could not.
bool account_register(void);

// The server said that the device has no owner any more.
void account_lost(void);

// An access token of the owner, valid until the next call. NULL if not paired or not reachable.
const char *account_token(void);

// A server refused the token: the next one is new.
void account_drop_token(void);
