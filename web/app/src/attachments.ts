// Attachments, the phone's side: pictures shrunk here before they go (less to send over a
// phone's network; the computer normalizes them as it does its own), everything sent in chunks
// with progress, and fetched back (a picture's thumbnail when it's shown, the whole of anything
// when it's opened). Thumbnails are kept on the phone, so a thread opens without fetching them
// again.

import * as P from "./generated";

/** What sends and fetches go through (the store's connection). */
export interface Caller {
  call<T>(method: string, params: unknown): Promise<T>;
}

/** The longest side a picture is shrunk to before it's sent (as the computer keeps them). */
export const MAX_EDGE = 1568;

/** Whether pasted text becomes a "Pasted text" attachment (as on the computer: over 4096 characters). */
export function isLongPaste(text: string): boolean {
  let n = 0;
  for (const _ of text) if (++n > P.LONG_PASTE) return true;
  return false;
}

export function base64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export function unbase64(text: string): Uint8Array<ArrayBuffer> {
  const s = atob(text);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

/** A picture, shrunk to [`MAX_EDGE`] and turned upright; the original if it can't be read here. */
export async function shrink(file: Blob): Promise<Blob> {
  try {
    const bitmap = await createImageBitmap(file);
    const scale = Math.min(1, MAX_EDGE / Math.max(bitmap.width, bitmap.height));
    if (scale === 1 && file.size < 1_500_000) return file;
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(bitmap.width * scale);
    canvas.height = Math.round(bitmap.height * scale);
    canvas.getContext("2d")!.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    bitmap.close();
    // PNG may be transparent: it stays PNG. Everything else becomes JPEG.
    const type = file.type === "image/png" ? "image/png" : "image/jpeg";
    return await new Promise((resolve) => canvas.toBlob((b) => resolve(b ?? file), type, 0.85));
  } catch {
    return file;
  }
}

/** Send `blob` for thread `threadId`'s next message; `onProgress` gets 0…1. */
export async function upload(
  caller: Caller,
  threadId: string,
  kind: P.AttachmentKind,
  blob: Blob,
  name: string,
  onProgress: (done: number) => void,
): Promise<{ uploadId: string; attachment: P.Attachment }> {
  const started = await caller.call<P.UploadStarted>(P.UPLOAD_START, {
    threadId,
    kind,
    name,
    mime: blob.type || "application/octet-stream",
    size: blob.size,
  } satisfies P.UploadStart);
  for (let offset = 0; offset < blob.size; offset += started.chunk) {
    const bytes = new Uint8Array(await blob.slice(offset, offset + started.chunk).arrayBuffer());
    await caller.call(P.UPLOAD_CHUNK, { uploadId: started.uploadId, offset, data: base64(bytes) } satisfies P.UploadChunk);
    onProgress(Math.min(1, (offset + bytes.length) / blob.size));
  }
  const attachment = await caller.call<P.Attachment>(P.UPLOAD_FINISH, { uploadId: started.uploadId } satisfies P.UploadRef);
  return { uploadId: started.uploadId, attachment };
}

/** All of an attachment (or a picture's thumbnail), fetched in chunks. */
export async function fetchWhole(caller: Caller, threadId: string, attachmentId: string, thumbnail: boolean): Promise<Blob> {
  const parts: Uint8Array<ArrayBuffer>[] = [];
  let offset = 0;
  let mime = "application/octet-stream";
  for (;;) {
    const got = await caller.call<P.Fetched>(P.FETCH, { threadId, attachmentId, thumbnail, offset } satisfies P.FetchParams);
    const bytes = unbase64(got.data);
    mime = got.mime;
    parts.push(bytes);
    offset += bytes.length;
    if (bytes.length === 0 || offset >= got.size) break;
  }
  return new Blob(parts, { type: mime });
}

const THUMBNAILS = "space-thumbnails";
const shown = new Map<string, Promise<string>>();

/**
 * A thumbnail's (or a whole attachment's) object URL: fetched once, thumbnails kept on the phone
 * across launches (attachments never change: they're named by what's in them).
 */
export function objectUrl(caller: Caller, host: string, threadId: string, attachmentId: string, thumbnail: boolean): Promise<string> {
  const key = `${host}/${threadId}/${attachmentId}/${thumbnail ? "thumbnail" : "whole"}`;
  let url = shown.get(key);
  if (!url) {
    url = (async () => {
      const request = new Request(`/__space/${encodeURIComponent(key)}`);
      const cache = thumbnail && "caches" in window ? await caches.open(THUMBNAILS).catch(() => null) : null;
      const hit = await cache?.match(request);
      if (hit) return URL.createObjectURL(await hit.blob());
      const blob = await fetchWhole(caller, threadId, attachmentId, thumbnail);
      await cache?.put(request, new Response(blob, { headers: { "content-type": blob.type } })).catch(() => {});
      return URL.createObjectURL(blob);
    })();
    url.catch(() => shown.delete(key));
    shown.set(key, url);
  }
  return url;
}

/** "1.2 MB", "340 KB". */
export function sizeLabel(bytes: number | null | undefined): string {
  if (bytes == null) return "";
  if (bytes >= 1 << 20) return `${(bytes / (1 << 20)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}
