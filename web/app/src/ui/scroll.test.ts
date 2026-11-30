// What scrolls is a ScrollArea: one made another way lets a swipe on a short list move the page
// under the app on an iPhone (see ScrollArea.tsx). Sideways scrolling (code, tables) is fine.

import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const dir = import.meta.dir;
/** `overflow-y-auto` and the like, or the old `scroll` class, in a className. */
const vertical = /\boverflow-(y-)?(auto|scroll)\b|className=\{?["'`][^"'`]*(?<![\w-])scroll(?![\w-])/;

describe("scrolling", () => {
  test("only ScrollArea makes things scroll up and down", () => {
    const found: string[] = [];
    for (const name of readdirSync(dir).filter((n) => n.endsWith(".tsx") && n !== "ScrollArea.tsx")) {
      readFileSync(join(dir, name), "utf8")
        .split("\n")
        .forEach((line, i) => vertical.test(line) && found.push(`${name}:${i + 1}: ${line.trim()}`));
    }
    expect(found).toEqual([]);
  });

  test("the page itself is locked, and an area always has something to scroll", () => {
    const css = readFileSync(join(dir, "../styles.css"), "utf8");
    expect(css).toMatch(/html, body \{ overflow: hidden; overscroll-behavior: none; \}/);
    expect(css).toMatch(/\.scroll-area > \.scroll-content \{ min-height: calc\(100% \+ 1px\); \}/);
    expect(css).not.toMatch(/^\.scroll \{/m);
  });
});
