import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// A build speaks one mobile protocol and lives under /p/<N>/ (see root/loader.js). N comes from
// crates/space-mobile/protocol.lock, which the Rust tests keep in step with the types.
const lock = readFileSync(fileURLToPath(new URL("../../crates/space-mobile/protocol.lock", import.meta.url)), "utf8");
const protocol = Number(lock.split(" ")[0]);
if (!Number.isInteger(protocol) || protocol < 1) throw new Error("can't read the mobile protocol from protocol.lock");

export default defineConfig(({ command }) => ({
  base: command === "build" ? `/p/${protocol}/` : "/",
  plugins: [react(), tailwindcss()],
  build: { outDir: "dist", emptyOutDir: true, sourcemap: false, target: "safari16" },
  server: { host: "127.0.0.1", port: 5173, strictPort: true },
}));
