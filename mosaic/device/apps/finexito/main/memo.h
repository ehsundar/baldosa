// Voice memos on tasks: recorded while + is held, or until the screen is tapped. Kept as files until the server has them.
#pragma once

#include <stdbool.h>

void memo_start(int task, bool held); // `held`: by the + button
void memo_tick(void);                 // a few times a second
int memo_waiting(int task);           // not sent yet
