// What the board shows while it starts: a wall of tiles comes alive within a second, and the name rises out of it.
// See docs/system.md.
#pragma once

// Shows the wall and starts the animation, which runs in the LVGL task.
// Neither function may be called with the lock held: both wait for something to be drawn.
void splash_start(void);

// Waits for the end of the animation. The finished wall stays until another screen is loaded, which deletes it.
void splash_finish(void);
