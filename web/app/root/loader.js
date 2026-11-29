// Space's phone app: the loader. NEVER CHANGE WHAT IT DOES, only add to it.
//
// Every build of the app is kept, under /p/<N>/, N being the mobile protocol it speaks
// (crates/space-mobile). The loader asks the Mac which protocol it speaks and loads that build,
// so a build only ever talks to Macs that speak exactly its protocol. Phones keep this file
// cached and Macs stay on old builds for months: what it reads and does is a contract with
// every build, past and future.
//
// The contract (localStorage, one origin for all builds):
//   space.macs     [{ "host": "mac.tailnet.ts.net[:port]", "token": "…", "name": "…" }]
//   space.mac      the host of the Mac in use
//   space.pairing  { "host": "…", "code": "…" }: a pairing link was opened (/pair#host/code)
// The hello: send {"space":"hello"}, read {"protocol": N} (crates/space-mobile/src/hello.rs).
// The builds: /p/builds.json is {"builds": [N, …], "latest": N}.
// A build is loaded as /p/<N>/, with "?mac=<protocol the Mac speaks>" when no build fits it.

(function () {
  "use strict";
  var HELLO_WAIT = 6000;

  function read(key) {
    try { return JSON.parse(localStorage.getItem(key) || "null"); } catch (e) { return null; }
  }

  // A pairing link: /pair#<host>/<code>. The part after # never reaches a server.
  if (location.pathname === "/pair" && location.hash.length > 1) {
    var parts = decodeURIComponent(location.hash.slice(1)).split("/");
    if (parts.length === 2 && parts[0] && parts[1]) {
      localStorage.setItem("space.pairing", JSON.stringify({ host: parts[0], code: parts[1] }));
    }
    history.replaceState(null, "", "/");
  }

  var pairing = read("space.pairing");
  var host = (pairing && pairing.host) || localStorage.getItem("space.mac");

  function url(h) {
    var local = /^(127\.0\.0\.1|localhost)(:|$)/.test(h);
    return (local ? "ws://" : "wss://") + h;
  }

  function load(builds, protocol) {
    var list = (builds && builds.builds) || [];
    var latest = (builds && builds.latest) || list[list.length - 1] || 1;
    if (protocol && list.indexOf(protocol) >= 0) {
      location.replace("/p/" + protocol + "/");
    } else {
      location.replace("/p/" + latest + "/" + (protocol ? "?mac=" + protocol : ""));
    }
  }

  function hello(h, done) {
    var finished = false;
    function finish(protocol) {
      if (finished) return;
      finished = true;
      try { ws.close(); } catch (e) {}
      done(protocol);
    }
    var ws;
    try { ws = new WebSocket(url(h)); } catch (e) { return done(null); }
    var timer = setTimeout(function () { finish(null); }, HELLO_WAIT);
    ws.onopen = function () { ws.send(JSON.stringify({ space: "hello" })); };
    ws.onmessage = function (m) {
      clearTimeout(timer);
      var reply = null;
      try { reply = JSON.parse(m.data); } catch (e) {}
      finish(reply && reply.space === "hello" && typeof reply.protocol === "number" ? reply.protocol : null);
    };
    ws.onerror = function () { clearTimeout(timer); finish(null); };
    ws.onclose = function () { clearTimeout(timer); finish(null); };
  }

  fetch("/p/builds.json", { cache: "no-cache" })
    .then(function (r) { return r.json(); })
    .catch(function () { return null; })
    .then(function (builds) {
      // No Mac yet: the latest build shows how to pair. A Mac that doesn't answer: the latest
      // build says why it can't be reached.
      if (!host) return load(builds, null);
      hello(host, function (protocol) { load(builds, protocol); });
    });
})();
