# ADR-0058 · mosaic's clock sets itself, with the platform's time and the country of the request

- **Status:** Accepted (the owner's direction; the details are this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0055](0055-boot-sequences.md), [ADR-0057](0057-wifi-is-set-up-on-the-device.md)

## Context

A buyer expects the right time as soon as there is Wi-Fi. UTC is easy to get. The time zone is not: the device has no GPS, and asking everybody for it is one more step.

## Decision

1. UTC is the `Date` header of the platform's answers, which the device receives anyway.
2. The server tells the device its country, which Cloudflare already adds to every request. It is used for the answer and not stored.
3. The device has a table of time zones by country. With one zone, nobody is asked. With several, the user chooses once.
4. Summer time is calculated on the device, from the rules of the time zone database.
5. It can be switched off ([Time](../../mosaic/docs/time.md)).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A time server (SNTP) | The usual way, exact to milliseconds | Another protocol and server, not encrypted, and no better for a clock that shows minutes |
| A service that finds the time zone from the address | Also right in the USA | Tells a third party where our users are |
| Cloudflare's time zone header | Also right in the USA, no third party more | Has to be switched on for the whole site. Can be added later, for countries with several zones |
| The server calculates the local time | No table on the device | Summer time begins only with a network |

## Consequences

- Easier: in most countries the time is right a few seconds after joining Wi-Fi, without a question.
- Harder: new rules of a country reach devices only with a new firmware.
- Watch out: LVGL's memory is in PSRAM now. The list of places had used up the internal RAM, and the device restarted.
