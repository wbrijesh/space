// Deleting what Claude Code keeps of a deleted thread's sessions, and nothing else.

import { afterEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { forgetSessions } from "./forget.js";

const A = "11111111-1111-4111-8111-111111111111";
const B = "22222222-2222-4222-8222-222222222222";
const saved = process.env.CLAUDE_CONFIG_DIR;
afterEach(() => {
	if (saved === undefined) delete process.env.CLAUDE_CONFIG_DIR;
	else process.env.CLAUDE_CONFIG_DIR = saved;
});

function file(path: string) {
	mkdirSync(join(path, ".."), { recursive: true });
	writeFileSync(path, "x");
}

test("a session's transcript, its folder, checkpoints and the rest go; other sessions stay", () => {
	const root = mkdtempSync(join(tmpdir(), "claude-config-"));
	process.env.CLAUDE_CONFIG_DIR = root;
	const project = join(root, "projects", "-work-app");
	for (const id of [A, B]) {
		file(join(project, `${id}.jsonl`));
		file(join(project, id, "subagents", "agent-1.jsonl"));
		file(join(root, "file-history", id, "f@v1"));
		file(join(root, "session-env", id, "env"));
		file(join(root, "todos", `${id}-agent-${id}.json`));
	}
	file(join(root, "settings.json"));

	expect(forgetSessions([{ sessionId: A, cwd: "/work/app" }, { sessionId: "../settings.json", cwd: "/" }])).toBe(1);
	expect(existsSync(join(project, `${A}.jsonl`))).toBe(false);
	expect(existsSync(join(project, A))).toBe(false);
	expect(existsSync(join(root, "file-history", A))).toBe(false);
	expect(existsSync(join(root, "session-env", A))).toBe(false);
	expect(existsSync(join(root, "todos", `${A}-agent-${A}.json`))).toBe(false);
	for (const p of [join(project, `${B}.jsonl`), join(project, B), join(root, "file-history", B), join(root, "todos", `${B}-agent-${B}.json`), join(root, "settings.json")]) {
		expect(existsSync(p)).toBe(true);
	}
	// Nothing kept (deleted already, or another agent's): nothing to do.
	expect(forgetSessions([{ sessionId: A, cwd: "/work/app" }])).toBe(0);
});
