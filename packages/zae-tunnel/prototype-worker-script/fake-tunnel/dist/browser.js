import { core } from "./core.js";
export const page = core;
export function shared() { return new Promise((ok) => {
  const w = new SharedWorker(new URL("./shared-worker.js", import.meta.url), { type: "module", name: "v1", extendedLifetime: true });
  w.onerror = (e) => ok("worker FAILED to load"); w.port.onmessage = (e) => ok(e.data); setTimeout(() => ok("worker silent"), 4000); }); }
