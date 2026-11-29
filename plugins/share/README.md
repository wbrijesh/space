# Share plugin

A Rust service plugin (`space-share`) that puts a thread online behind a link. It provides
`share`, observes `thread/deleted` and uses `read:transcript`.

The title bar's share button sends the thread as Space shows it (`share/publish`). The plugin
uploads it as a **secret GitHub gist** through the GitHub CLI (`gh`), signed in as you, and
answers a link to the viewer, `https://space.brijesh.dev/t#<owner>/<gist id>`. The viewer
(`web/share`) reads the gist's raw files in the browser; the part after `#` never reaches its
server. Sharing again updates the same gist, so the link stays the same. Stop Sharing
(`share/unpublish`) and deleting the thread delete the gist.

```
gist
  thread.jsonl        a header line, then one transcript item per line
  <sha256>.jpg.b64    each image, base64
  <sha256>.txt        each long paste
```

Before uploading it:
- names images and pastes by their files' names, and attachments by theirs, never their paths;
- writes your home folder as `~` everywhere.

Without `gh`, signed out, or signed in without the `gist` scope, `share/publish` answers a
problem with the command that fixes it (`gh auth login`, `gh auth refresh -s gist`), which the
app runs in a terminal. Links are remembered in `<spaceDir>/share/shares.json`.

`SPACE_SHARE_GH` (the `gh` to run) and `SPACE_SHARE_VIEWER` (the viewer's address) are for tests
and scenarios.
