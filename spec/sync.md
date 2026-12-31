# Unopod sync (draft)

Playback progress for podcast players, discovered through the RSS feed.
Nothing here is implemented yet, and any of it may change. The address
`unopod.steakholdermeating.com` is temporary and must be settled before anyone
else adopts this.

## Discovery

A feed declares the namespace and links each item to its state:

```xml
<rss version="2.0" xmlns:sync="https://unopod.steakholdermeating.com/ns/sync/1.0">
  <channel>
    <sync:changes href="https://unopod.steakholdermeating.com/user/{userId}/{deviceToken}/changes"/>
    <item>
      <guid isPermaLink="false">ep_8f3a</guid>
      <sync:state href="https://unopod.steakholdermeating.com/user/{userId}/{deviceToken}/episodes/ep_8f3a"/>
    </item>
  </channel>
</rss>
```

Players that do not know the namespace ignore it. Clients use the `href`
values as given and do not build URLs themselves.

## State

See [examples/state.json](examples/state.json).

| Field        | Type    | Meaning                                |
| ------------ | ------- | -------------------------------------- |
| `position`   | integer | Seconds from the start of the episode  |
| `completed`  | boolean | The listener has finished the episode  |
| `listenedAt` | string  | When this position was heard (RFC 3339, UTC) |

## Requests

- `GET {state href}` returns the stored state, or `404` if there is none.
- `PUT {state href}` sends a state. The server keeps whichever has the newest
  `listenedAt` and returns the one it kept, so repeating a request is safe.

## Authentication

The secret is in the URL. Anyone holding a feed URL can read and change that
user's progress. Each device has its own URL, which can be revoked.

## Open questions

- The shape of the `changes` response, and how a client says where it left off.
- How to upload many queued states at once.
- What the server does with a `listenedAt` in the future.
- Matching field names with the Open Podcast API.
