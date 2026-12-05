import { describe, expect, test } from "bun:test";

import type * as P from "./generated";
import { arrange, mostUrgent } from "./projects";

const group = (path: string): P.ProjectGroup => ({ path, name: path, parent: null, threads: [] });

describe("projects", () => {
  test("pinned projects lead, in the order pinned; the rest keep the Mac's order", () => {
    const groups = ["/a", "/b", "/c", "/home"].map(group);
    expect(arrange(groups, ["/home", "/c"]).map((g) => g.path)).toEqual(["/home", "/c", "/a", "/b"]);
    expect(arrange(groups, []).map((g) => g.path)).toEqual(["/a", "/b", "/c", "/home"]);
  });

  test("a collapsed project shows the most pressing icon of its threads", () => {
    expect(mostUrgent(["unread", "working", "none"])).toBe("working");
    expect(mostUrgent(["error", "unread"])).toBe("error");
    expect(mostUrgent(["needsYou", "paused"])).toBe("paused");
    expect(mostUrgent([])).toBe("none");
  });
});
