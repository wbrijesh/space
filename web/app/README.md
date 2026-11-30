# Space on your phone

A web app, added to the iPhone's Home Screen, that talks to your own Mac over Tailscale: a
WebSocket from the phone straight to `wss://<mac>.<tailnet>.ts.net`, which `tailscale serve`
passes to the Space server on `127.0.0.1` (Settings ▸ Mobile turns it on). Nothing goes through
a server of ours: `space.brijesh.dev` only hands out the app's files.

The protocol is `crates/space-mobile`: a hello that never changes, then JSON-RPC. The Mac works
out what a thread shows with the desktop's own rules and sends it ready to draw; `src/store.ts`
only applies its changes (checked against the Rust in `src/view-changes.json`).

## Attachments

The composer's + opens iOS's own menu (photo library, camera, Files); a pasted screenshot is
attached, and a paste over 4096 characters becomes "Pasted text", as on the computer. Pictures
are shrunk here (at most 1568 px) before they go, then normalized on the computer by the same
code the app uses. Everything goes in chunks, with a ring on each while it uploads, and Send
waits until all of them are up. In a thread, pictures show as thumbnails (fetched once, kept on
the phone), pastes as their first lines and files by name; a tap fetches the whole.

## Scrolling

On an iPhone, a swipe that nothing in the app can take goes to the page under it, and the whole
app moves (a Home Screen app has no pull to refresh of its own either). So the page never
scrolls (`html, body` are locked, and `ui/viewport.ts` puts it back if iOS moves it), and
everything that scrolls up and down is a `ScrollArea` (`src/ui/ScrollArea.tsx`), whose content
is always a pixel taller than it, so there's always something of ours to scroll.
`src/ui/scroll.test.ts` fails on a scroller made another way. The thread list's `ScrollArea`
takes `onRefresh`: pulled down, it checks the Mac still answers (reconnecting at once if not)
and reads the list again.

## One build per protocol

Phones keep the app and Macs stay on old builds for a while, so the site keeps a build for every
mobile protocol:

- `/` is the **loader** (`root/loader.js`). It asks the Mac which protocol it speaks and loads
  `/p/<N>/`. Its behaviour, the `localStorage` keys it reads (`space.macs`, `space.mac`,
  `space.pairing`) and `/p/builds.json` are a contract with every build: add to them, never
  change them.
- `/p/<N>/` is the app built for protocol N (`crates/space-mobile/protocol.lock`), kept in
  `builds/<N>`. `just mobile-site` rebuilds the current one; older ones stay as they shipped.
  Commit `builds/` with what you deploy.
- A Mac on a protocol with no build gets the latest build, which says to update Space (or that
  the app hasn't caught up).

## The domain

This Worker (`worker/index.ts`) owns `space.brijesh.dev`. Shared threads, `/t` and `/t/…`, are
the share viewer's (`web/share`), reached over a service binding; everything else is this app.
Each keeps its own headers (`root/_headers`, `web/share/public/_headers`).

## Working on it

- `just mobile-dev` serves the app on `http://127.0.0.1:5173`. Run a Space with
  `SPACE_MOBILE_LOCAL=1` (phones served on 127.0.0.1, no Tailscale) and
  `SPACE_MOBILE_ORIGINS=http://127.0.0.1:5173`, and pair with its Settings ▸ Mobile.
- `bun test src` here (also in `just test`); `bun run typecheck` (in `just lint`).
- `just mobile-protocol` after changing `crates/space-mobile`: it rewrites `src/generated.ts`
  and the golden view changes, and insists on a new protocol number for a change on the wire.

## Deploying

`just share-site` (the share viewer, when it changed), then `just mobile-deploy`.
