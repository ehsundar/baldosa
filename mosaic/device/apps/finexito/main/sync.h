// The board and the server: loading, sending what has changed, and keeping both in a file for when there is no network.
#pragma once

#include "board.h"
#include "box.h"

extern board_t board;

typedef enum { SYNC_FINE, SYNC_NEVER, SYNC_OFFLINE, SYNC_NO_OWNER, SYNC_REFUSED } sync_state_t;

void sync_load(void);          // from the file. Before anything else
void sync_now(void);
void sync_change(change_t change); // apply it, save it and send it soon
void sync_tick(void);          // every second
sync_state_t sync_state(void);
bool sync_is_asking(void);
