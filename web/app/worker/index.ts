// space.brijesh.dev: the phone app, and shared threads under /t.
//
// This Worker owns the domain. Shared threads (/t, /t/…) are the share Worker's (web/share),
// reached over a service binding, so the two deploy on their own and never claim the same
// paths. Everything else is the phone app's static files: the loader at /, each build under
// /p/<N>/ (see root/loader.js).

interface Env {
  ASSETS: { fetch(request: Request): Promise<Response> };
  SHARE: { fetch(request: Request): Promise<Response> };
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (pathname === "/t" || pathname.startsWith("/t/")) {
      return env.SHARE.fetch(request);
    }
    return env.ASSETS.fetch(request);
  },
};
