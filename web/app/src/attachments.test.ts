import { describe, expect, test } from "bun:test";

import { base64, fetchWhole, isLongPaste, sizeLabel, unbase64, upload } from "./attachments";
import * as P from "./generated";

/** A computer that takes uploads and serves fetches as the protocol says. */
function computer(chunk: number) {
  const calls: { method: string; params: any }[] = [];
  const kept = new Map<string, Uint8Array>();
  let gathering: number[] = [];
  return {
    calls,
    kept,
    async call<T>(method: string, params: any): Promise<T> {
      calls.push({ method, params });
      if (method === P.UPLOAD_START) {
        gathering = [];
        return { uploadId: "u1", chunk } as T;
      }
      if (method === P.UPLOAD_CHUNK) {
        expect(params.offset).toBe(gathering.length);
        gathering.push(...unbase64(params.data));
        return null as T;
      }
      if (method === P.UPLOAD_FINISH) {
        kept.set("a1", new Uint8Array(gathering));
        return { id: "a1", kind: "file", name: "x", mime: "x", size: gathering.length, width: null, height: null, chars: null, preview: null } as T;
      }
      if (method === P.FETCH) {
        const whole = kept.get(params.attachmentId)!;
        const part = whole.subarray(params.offset, params.offset + chunk);
        return { mime: "application/pdf", size: whole.length, offset: params.offset, data: base64(part) } as T;
      }
      throw new Error(method);
    },
  };
}

describe("attachments", () => {
  test("go in chunks, in order, with progress, and come back whole", async () => {
    const mac = computer(4);
    const bytes = new Uint8Array(Array.from({ length: 10 }, (_, i) => i));
    const progress: number[] = [];
    const { uploadId, attachment } = await upload(mac, "t", "file", new Blob([bytes]), "x.pdf", (p) => progress.push(p));
    expect(uploadId).toBe("u1");
    expect(attachment.size).toBe(10);
    expect(mac.calls.filter((c) => c.method === P.UPLOAD_CHUNK).map((c) => c.params.offset)).toEqual([0, 4, 8]);
    expect(progress).toEqual([0.4, 0.8, 1]);
    const back = await fetchWhole(mac, "t", "a1", false);
    expect(new Uint8Array(await back.arrayBuffer())).toEqual(bytes);
    expect(back.type).toBe("application/pdf");
  });

  test("long pastes are over 4096 characters, as on the computer", () => {
    expect(isLongPaste("a".repeat(4096))).toBe(false);
    expect(isLongPaste("a".repeat(4097))).toBe(true);
    // Characters, not UTF-16 units: 4096 emoji are 8192 units, and not long.
    expect(isLongPaste("😀".repeat(4096))).toBe(false);
  });

  test("base64 both ways, and sizes", () => {
    const bytes = new Uint8Array(70000).map((_, i) => i % 251);
    expect(unbase64(base64(bytes))).toEqual(bytes);
    expect([sizeLabel(512), sizeLabel(2048), sizeLabel(3 << 20)]).toEqual(["512 B", "2 KB", "3.0 MB"]);
  });
});
