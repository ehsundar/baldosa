# ADR-0007 · Fully native client per platform

- **Status:** Accepted — supersedes [ADR-0003](0003-frontend-expo-skia.md); web UI toolkit superseded by [ADR-0020](0020-shared-bui-react-shadcn-static-web.md)
- **Date:** 2026-11-29

## Context

ADR-0003 proposed one Expo/React Native codebase for web and iOS. The author rejects cross-platform UI
frameworks: each client should be built with its platform's own tools. Code duplication across clients
is contained by server-driven UI ([ADR-0008](0008-own-sdui-protocol.md)) for everything except the grid
and a few native islands.

## Decision

| | Web | iOS | Android (later) |
|---|---|---|---|
| Language | TypeScript (strict) | Swift 6 | Kotlin |
| UI toolkit | Web platform: **Lit** Web Components, semantic HTML, CSS custom properties | **SwiftUI** (iOS 17+), UIKit where needed | Jetpack Compose |
| Grid renderer | **WebGL2**, hand-written instanced-quad renderer | **Metal** (`MTKView` hosted in SwiftUI) | OpenGL ES 3 / Vulkan |
| Gestures | Pointer Events + wheel, custom inertia | UIKit gesture recognisers | Compose gestures |
| Routing | History API, routes = URLs | `NavigationStack` + Universal Links | Navigation Compose + App Links |
| Networking | `fetch` | `URLSession` async/await | Ktor / OkHttp |
| Sign-in | Google Identity Services | GoogleSignIn-iOS (SPM), later Sign in with Apple | Credential Manager |
| Build | Vite → static files (nginx on the VM, cached by Cloudflare) | Xcode, Swift Package Manager, TestFlight | Gradle |
| Contract types | Generated from OpenAPI + `bui.schema.json` | Generated (`quicktype` / `swift-openapi-generator`) | Generated |

Principles:

1. **Thin clients.** Business rules live on the server. Clients render grid data and BUI screens.
2. **The grid is the only large hand-written component**, and it follows one design ([Grid & rendering](../../tiles/docs/grid-and-rendering.md))
   implemented twice: instanced quads, a colour layer and an image layer with per-LOD texture atlases.
3. **Shared conformance, not shared code.** Grid maths is re-implemented per platform and verified
   against the same JSON test vectors (`grid_vectors.json`). BUI renderers are verified against the same fixtures.
4. **No cross-platform UI framework** (React Native, Flutter, Compose Multiplatform, Capacitor) in any client.
5. **Minimal dependencies.** Web: Lit only (plus dev tooling). iOS: GoogleSignIn only.

Why a hand-written WebGL2 renderer rather than PixiJS: the grid is uniform squares — the simplest possible
instanced draw. A custom renderer is a few hundred lines, mirrors the Metal design one-to-one, and avoids a
large dependency. PixiJS remains the fallback if the custom renderer stalls.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Expo + React Native + Skia (ADR-0003) | One codebase | Rejected by the author; non-native feel; heavy web bundle |
| Flutter | One codebase | Same objections; weak web |
| Rust core shared via WASM + UniFFI | Shared grid maths and caches | Build complexity across three toolchains for ~300 lines of maths; revisit if client logic grows |
| PixiJS on web | Less renderer code | Big dependency for a simple scene; diverges from Metal design |
| SpriteKit on iOS | Less code than Metal | Less control over batching and atlases; diverges from WebGL design |

## Consequences

- iOS feels like an iOS app; the web app is a lean web app (fast first load, no WASM runtime).
- Two (later three) grid renderers to maintain; mitigated by a single written design and shared test vectors.
- Non-grid screens are written once on the server thanks to BUI.
- Android becomes a real project when wanted, not a free by-product.
