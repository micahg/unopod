# Unopod

One combined podcast feed per device, with playback progress synced between devices.

## Working agreement

- This repository is public. Keep secrets, personal details and notes about other private projects out of it.
- Claude writes the code, and explains Rust ideas briefly as they come up.

## Design (agreed in discussion, mostly not built yet)

- Rust on Cloudflare Workers (`workers-rs`), JSON files in R2, no D1.
- Must stay portable: the backend should also be able to run in a Kubernetes pod. Platform code lives in `src/cloudflare.rs` and `src/server.rs`; app logic reaches it only through the `Platform` trait (`src/platform.rs`). The server needs S3 storage that enforces `If-Match` (LocalStack 3.8 does not).
- Users add their own RSS URLs. No podcast catalogue; search, if added, uses an existing registry (Podcast Index suggested).
- Audio enclosures point at the publisher's files. Nothing is re-hosted.
- Feed per device: `/user/{userId}/{deviceToken}`. Random token, only its hash is stored.
- Each item carries `<sync:state href=".../episodes/{episodeId}"/>`. `GET` reads state, `PUT` writes it; newest `listenedAt` wins. Episode IDs are the same across devices.
- R2 layout: `users/{userId}/account.json`, `subscriptions.json`, `progress.json`, `feeds/{feedHash}.json`. Use conditional writes; one write per second per key.
- Export as JSON and OPML, without secrets.
- Web frontend and backend come first; other clients later. Publish a one-page open spec, borrowing Open Podcast API field names where they exist.

## Layout

Monorepo: `spec/` (the contract between everything), `backend/`, then `web/`, `garmin/` (Monkey C), `android/` (Kotlin), created when needed. Each folder uses its own tools. Share the spec, not code. One Worker will serve both the web files and the API.

Build order: backend, web, Garmin, Android. An early Garmin test (download, play, report position) may come before the web player.

## Auth and subscriptions

- Subscriptions follow the Open Podcast API draft (schema 0.1.0), under `/v1`, JSON only.
- The web app stays signed in with rotating refresh tokens kept in local storage.
- Web and Android use Auth0 access tokens. Podcast players use the secret device URL. `{userId}` is SHA-256 of the token's `sub`.
- Auth0 dev tenant `unopod-dev.ca.auth0.com`; API `unopod-api`, audience `https://unopod.steakholdermeating.com/api`; SPA `unopod-web`, client ID `o05BV3G4UeaIW2jCIfH9tPV2DsrIJZOD` (public). Android gets a Native app later.
- `unopod.steakholdermeating.com` is the address for now.
- Subscriptions live in `users/{userId}/subscriptions.json`.
- Delete: R2 has no multi-file transaction, so the subscription is marked deleted and the deletion recorded in one write. Later per-subscription data needs cleaning up afterwards.
- Fetch user-typed URLs only with `Platform::fetch_feed`, which blocks private addresses in the server.

## State on 2026-12-31

- Built: Auth0 token check, all Open Podcast API subscription endpoints (including the background `podcast:guid` lookup), running as a Worker (R2) or a server (S3), local only. React + MUI web app in `web/` (sign in, add, list, remove). Not deployed.
- Not built: the combined feed, sync. A changed feed URL does not keep the old one.
- Sign-in has been tried locally with a real Auth0 account.
- Parsing a 3.2 MB feed took about 23 ms natively, over the free plan's 10 ms CPU limit.

## Commands

- In `web/`: `npm run dev` (5173, proxies `/v1` to 8787), `npm run build` (needed before the HTTP tests), `npm test`

In `backend/`:

- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`
- `npx wrangler dev` (http://localhost:8787)
- `cargo test --test http -- --ignored`: same HTTP tests against the server (Docker) and the Worker
- `cargo clippy --target wasm32-unknown-unknown -- -D warnings` for the Worker-only code
