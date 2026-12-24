# Time

**Summary.** With Wi-Fi, the clock is right by itself: the time comes with every answer of the platform, the time zone from the country the request came from, and summer time from rules on the
device. Decision: [ADR-0058](../../docs/adr/0058-the-clock-sets-itself.md).

| What | Where it comes from |
|---|---|
| UTC | The `Date` header of every answer from the platform. A second at most is lost on the way. The clock is corrected when it is more than 2 seconds off |
| Country | `country` in the answer to `POST /v1/devices`, at every start. The server passes on what Cloudflare says (`CF-IPCountry`) and does not store it |
| Time zone | The only one of that country. If it has several, such as the USA, the home screen says **Choose your time zone**, with that country's zones first |
| Summer time | Rules for 306 places in the firmware ([`zones.inc`](../device/os/main/zones.inc)). Checked every 20 seconds, so it also changes without a network |

- Settings, Time: **Automatic** can be switched off. Then time and date are set by hand, as they are before there is Wi-Fi.
- A zone the user has chosen stays, also in another country. Switching Automatic off and on starts afresh.
- If the country is wrong, for example behind a VPN, the user chooses the zone.
- The clock chip keeps local time, and so does `time()` in apps ([`box_clock.c`](../device/components/box/src/box_clock.c)). An app that measures with it has to expect jumps; `lv_tick_get()` has none.

The code is [`timekeeper.c`](../device/os/main/timekeeper.c) and [`zone.c`](../device/os/main/zone.c).

## When a country changes its rules

```bash
uv run --no-project --with tzdata python board/zones.py
```

Run it in `mosaic/device/`. It writes the table, and every clock change until 2033 from the time zone database, which `./dev test os` compares with `zone.c`. Devices get the rules with the next firmware.

A rule cannot say what a country does only once. In tzdata 2026.6 that is Cuba, which stays on summer time until November 2027: the clock there is an hour slow this winter.
