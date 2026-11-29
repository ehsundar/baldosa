# ADR-0003 · Expo + React Native + Skia for web and iOS

- **Status:** Superseded by [ADR-0007](0007-native-clients.md) — native clients per platform, with server-driven UI ([ADR-0008](0008-own-sdui-protocol.md))
- **Date:** 2026-11-29

## Context

Baldosa needs:

1. A **high-performance 2D renderer** for the tile grid: smooth pan/pinch, thousands of coloured squares,
   hundreds of images, level-of-detail switching.
2. **Ordinary app UI** around it: bottom sheets, forms, account screens, admin pages.
3. **Both web and iOS**, built and maintained by one person in spare time.

## Decision

One TypeScript codebase:

- **Expo** (React Native) with **React Native Web** for the web target and **Expo Router** for screens and deep links.
- **`@shopify/react-native-skia`** for the grid canvas — native Skia on iOS, CanvasKit (WebAssembly Skia) on web.
  Same drawing code on both.
- **Reanimated + Gesture Handler** for UI-thread gestures and camera state.
- **`@gorhom/bottom-sheet`** (or an equivalent) for sheets; a side panel layout on wide screens.
- **TanStack Query** for server state.

A thin `Renderer` interface separates grid logic (camera, LOD, caches) from drawing, so a web-specific
renderer (e.g. PixiJS / WebGL) could replace Skia on web if CanvasKit proves too heavy.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| **Expo + Skia** (chosen) | One codebase; real native iOS app; same renderer on both; good sheets/forms ecosystem | CanvasKit adds ≈ 3 MB (WASM) to the web download; RN Web is not "native web" |
| Web (React + PixiJS) now, native SwiftUI + Metal later | Best-in-class on each platform; tiny web bundle | Two UIs and two renderers to build and keep in sync |
| Flutter | One codebase, excellent canvas | Web output is heavy and un-web-like; Dart instead of TS; weaker web text/SEO/accessibility |
| Rust core → WASM + Swift (wgpu) | Share Rust with the server | Highest effort; UI components must still be built twice |
| Capacitor (web app in an iOS shell) | Cheapest iOS path | Weaker native feel; App Store review risk for thin wrappers |

## Consequences

- iOS comes almost for free once web works; Android too if ever wanted.
- Web first-load is heavier; mitigate by showing a colour-only placeholder (HTML canvas) while CanvasKit loads,
  and caching the WASM aggressively.
- **Spike before committing** (M0): render a 256 × 256 world with 2 000 images, pan/zoom on a mid-range phone browser
  and on the author's laptop. Target 60 fps. If it fails, fall back to PixiJS on web behind the `Renderer` interface.
