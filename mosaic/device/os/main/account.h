// Who this device is paired with. See mosaic/docs/pairing.md. Call with the LVGL lock held.
#pragma once

#include <stddef.h>

#define ACCOUNT_OWNER_SIZE 64

// The owner's name as last heard from the server, or an empty text.
void account_get_owner(char owner[ACCOUNT_OWNER_SIZE]);

void account_page_open(void);
