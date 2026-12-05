// Deleting what Claude Code keeps of sessions whose Space threads were deleted
// (`_space/sessions/delete`): the transcript (`projects/<folder>/<id>.jsonl`) and the folder beside
// it (subagents' transcripts, long tool results), the file checkpoints (`file-history/<id>`), the
// shell environment (`session-env/<id>`), and anything else named for the session (todos,
// tasks, debug logs). Only what's named by a session id, which must be a UUID; never anything
// else of the user's Claude Code.

import { existsSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { uuid } from "./params.js";
import { configDir, transcriptPath } from "./rewind.js";

/** Delete what's kept of each session; how many had anything kept. */
export function forgetSessions(sessions: { sessionId: string; cwd: string }[]): number {
	const root = configDir();
	let deleted = 0;
	for (const s of sessions) {
		const id = uuid(s.sessionId);
		if (!id) continue;
		const paths: string[] = [];
		const transcript = transcriptPath(id, s.cwd);
		if (transcript) paths.push(transcript, transcript.replace(/\.jsonl$/, ""));
		for (const dir of ["file-history", "session-env", "tasks"]) paths.push(join(root, dir, id));
		for (const dir of ["todos", "debug"]) {
			let names: string[] = [];
			try {
				names = readdirSync(join(root, dir));
			} catch {}
			for (const name of names) if (name.startsWith(id)) paths.push(join(root, dir, name));
		}
		let any = false;
		for (const p of paths) {
			if (!existsSync(p)) continue;
			rmSync(p, { recursive: true, force: true });
			any = true;
		}
		if (any) deleted++;
	}
	return deleted;
}
