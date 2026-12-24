/* Baldosa boot splash. 480x480, one second, drawn by the CPU.
 * Integer maths only. No heap, no libraries, no stored frames. */
#ifndef BALDOSA_SPLASH_H
#define BALDOSA_SPLASH_H
#include <stdint.h>

#define BALDOSA_W 480
#define BALDOSA_H 480
#define BALDOSA_INTRO_MS 1000 /* the finished splash is on screen from here */
#define BALDOSA_IDLE_MS 1600  /* gentle loop after the intro, starts and ends on the finished splash */

/* Draw rows y0..y1-1 as they look t_ms after the start.
 * buf holds (y1 - y0) * 480 RGB565 pixels.
 * Whole screen: baldosa_splash_draw(t, 0, 480, framebuffer).
 * Little RAM:   call it in bands, e.g. 40 rows at a time, with the same t_ms.
 * Define BALDOSA_SWAP_BYTES if the display wants the high byte first (most SPI panels). */
void baldosa_splash_draw(uint32_t t_ms, int y0, int y1, uint16_t *buf);
#endif
