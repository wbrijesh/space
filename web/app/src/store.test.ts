import { describe, expect, test } from "bun:test";

import type * as P from "./generated";
import { applyChange, shownIds } from "./store";
import cases from "./view-changes.json";

describe("views", () => {
  test("a change applies here exactly as on the Mac (space_mobile::view::apply)", () => {
    expect(cases.length).toBeGreaterThan(10);
    for (const c of cases as unknown as { old: P.ThreadView; change: P.ViewChange; new: P.ThreadView }[]) {
      expect(applyChange(c.old, c.change)).toEqual(c.new);
    }
  });

  test("a message is shown once the view has it, sent or waiting", () => {
    const last = (cases as unknown as { new: P.ThreadView }[]).at(-1)!.new;
    expect([...shownIds(last)].sort()).toEqual(["m1", "m10"]);
  });
});
