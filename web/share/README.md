# Shared thread viewer

The page a shared thread's link opens: `https://space.brijesh.dev/t#<owner>/<gist id>`. It's
static (plain HTML, CSS and JavaScript, no build step) and reads the thread in the browser from
the secret gist the share plugin (`plugins/share`) made. The part after `#` never reaches the
server, so it never learns which thread is read.

- `public/t.html`, `t/viewer.js`, `t/viewer.css`: the page. It lays a thread out as the app does
  (`crates/space-ui/src/components/{transcript,turns}.rs`, colors from `theme/mod.rs`).
- `public/t/icons.js`: the Lucide icons it uses (generated from the app's copies).
- `public/t/vendor/`: marked 15.0.12 (MIT), DOMPurify 3.2.6 (Apache-2.0 / MPL-2.0) and
  highlight.js 11.11.1 (BSD-3-Clause), served from here rather than a CDN.
- `public/_headers`: never indexed, no referrer, and a CSP (content security policy) that runs
  only this site's scripts and fetches only gist files.

Everything it serves is under `/t`: the rest of `space.brijesh.dev` is the phone app's
(`web/app`), whose Worker owns the domain and passes `/t` and `/t/…` here over a service binding.

`just share-site-dev` serves it locally; `just share-site` deploys it to Cloudflare (a Worker
with static files only, and no route of its own), after `wrangler login`.
