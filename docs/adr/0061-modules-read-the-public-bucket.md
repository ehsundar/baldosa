# ADR-0061 · mosaic's apps in C read the public bucket through the system, which decodes WebP

- **Status:** Accepted (the owner's direction: the wall of tiles on the device; the details are this ADR's)
- **Date:** 2026-12-25
- **Builds on:** [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0056](0056-apps-with-logic-are-written-in-c.md), [ADR-0059](0059-devices-in-other-apps.md)

## Context

The wall is read from the public bucket: `world.json`, chunks and WebP pictures. An app in C could only ask an app's server, under `/v1/device/` and as the owner, and the
system could only decode PNG. The device has 3 MB for its system, of which 2.2 MB were used.

## Decision

1. The system offers two more calls: `box_public_ask()` for JSON and `box_public_picture()` for a picture, scaled to the size it is shown in. Both take a path in the public bucket, never an address.
2. The bucket is where the server says that packages are, so nothing new has to be configured. The requests carry no token.
3. WebP is decoded by libwebp's decoder, copied unchanged into `mosaic/device/components/webp`. It is the copy that the server's own encoder comes with, with the fix for CVE-2023-4863. It takes 130 KB.
4. The wall on the device (`tiles`, called Baldosa) is an app in C that only looks. Renting stays on the website.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Calls for devices in the server of `tiles`, as Tasks has | No decoder; small answers | Public reads would go to the API, against ADR-0011; more work for a small server |
| Publish another kind of picture for devices | No decoder | A fourth variant of every picture, and all present ones to be made again |
| Screens in BUI | No code | BUI on the device has no pictures and no wall |

## Consequences

- Easier: any app in C can show public content, such as the blog's, and BUI on the device can get pictures later.
- Harder: `BOX_API` is 10, so the wall needs the new system on the device first. The store says so on older ones.
- Watch out: a fix in libwebp has to be copied by hand.
