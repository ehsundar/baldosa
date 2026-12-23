# Pomodoro

Focus timer: work for 25 minutes, rest for 5, and take a longer break after four sessions. All of it can be changed.

| Action | How |
| --- | --- |
| Start, pause, resume | Tap the middle of the screen, or press KEY |
| Skip to the next phase | Bottom right, or hold KEY |
| Start this phase again | Bottom left |
| Settings | Top left |
| Today and the last 7 days | Top right |

- The dots show the focus sessions finished in this cycle.
- Skipping a focus session adds the time spent to the statistics but does not count as a session. Restarting it discards the time.
- Changing a length does not affect a phase that has already begun.
- While the timer runs, the screen dims but stays on, unless **Always on** is switched off.
- Leaving the app pauses the timer. It continues from there next time.
- The statistics need the date. Set it in Settings or with `./dev time`.

```bash
./dev run pomodoro
```

The rules are in `main/pomodoro.c` and tested by `./dev test pomodoro`.
