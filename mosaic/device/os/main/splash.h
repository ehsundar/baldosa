// What the board shows while it starts: a dark wall of tiles lights up, and then the name. See docs/system.md.
#pragma once

// Shows the wall and starts the animation, which runs in the LVGL task whenever that gets the lock.
// Neither function may be called with the lock held: both wait for something to be drawn.
void splash_start(void);

// Waits for the end of the animation. The name stays until another screen is loaded, which deletes the splash.
void splash_finish(void);
