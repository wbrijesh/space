#!/usr/bin/env bash
# Assemble the phone app's site (web/app/site) for `wrangler deploy`:
#   /            the loader (web/app/root): never changes what it does
#   /p/<N>/      a build of the app for each mobile protocol N, from web/app/builds/<N>
#   /p/builds.json  which builds there are, and the latest
#
# The build for the current protocol (crates/space-mobile/protocol.lock) is made now and kept in
# web/app/builds/<N>, replacing what was there: it speaks the protocol every Mac on N speaks.
# Builds for older protocols are left as they are (this code can't make them any more): they
# keep serving Macs that haven't updated. Commit web/app/builds with what you deploy.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
app="$root/web/app"
n="$(cut -d' ' -f1 "$root/crates/space-mobile/protocol.lock")"
[[ "$n" =~ ^[0-9]+$ ]] || { echo "can't read the protocol from protocol.lock" >&2; exit 1; }

(cd "$app" && bun test src > /dev/null && bun run build > /dev/null)
rm -rf "$app/builds/$n"
mkdir -p "$app/builds"
cp -R "$app/dist" "$app/builds/$n"

rm -rf "$app/site"
mkdir -p "$app/site/p"
cp -R "$app/root/." "$app/site/"
builds=()
for dir in "$app"/builds/*/; do
    b="$(basename "$dir")"
    [[ "$b" =~ ^[0-9]+$ ]] || continue
    cp -R "$dir" "$app/site/p/$b"
    builds+=("$b")
done
list="$(printf '%s\n' "${builds[@]}" | sort -n | paste -sd, -)"
printf '{"builds": [%s], "latest": %s}\n' "$list" "$n" > "$app/site/p/builds.json"
echo "web/app/site: the loader, builds [$list], latest $n"
