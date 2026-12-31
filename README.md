# Unopod

One combined podcast feed, with playback progress synced between devices.

**Early development.** You can add and list subscriptions. The combined feed
and progress sync are not built yet, and anything may change.

| Folder     | Contents                       |
| ---------- | ------------------------------ |
| `spec/`    | The sync spec and examples     |
| `backend/` | Rust: Worker or server         |

`web/`, `garmin/` and `android/` get added when there is something to put in them.

## Backend

The same code runs as a Cloudflare Worker or as a stand-alone server.
`src/cloudflare.rs` and `src/server.rs` are the only parts that differ.

```sh
cd backend
npm install
npx wrangler dev                        # Worker on http://localhost:8787
cargo test                              # quick tests
cargo test --test http -- --ignored     # HTTP tests against both (needs Docker)
docker build -t unopod .                # server image
```

The Auth0 and bucket settings in `backend/wrangler.toml` belong to this
project's development setup. To run your own, replace them with your tenant,
API identifier and bucket.

The server is configured with environment variables:

| Variable                       | Meaning                                              |
| ------------------------------ | ---------------------------------------------------- |
| `AUTH0_DOMAIN`                 | Auth0 tenant (required)                              |
| `AUTH0_AUDIENCE`               | API identifier (required)                            |
| `S3_BUCKET`                    | Bucket for user files (required)                     |
| `S3_ENDPOINT`                  | For S3-compatible stores; leave unset for AWS        |
| `AWS_REGION` and credentials   | The usual AWS variables, or a pod role               |
| `BIND_ADDRESS`                 | Default `0.0.0.0:8787`                               |

`GET /healthz` is for health checks. Put HTTPS in front with an ingress that
sets `X-Forwarded-Proto`.

The S3 store must enforce `If-Match` and `If-None-Match` on writes. Without
that, two requests can silently overwrite each other's changes.

## License

[MIT](LICENSE): use it as you like, but keep the copyright notice.
