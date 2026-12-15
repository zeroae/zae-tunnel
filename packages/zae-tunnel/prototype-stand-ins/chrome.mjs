// PROTOTYPE. A Chromium process of its own, driven over the DevTools protocol by hand.
// Playwright keeps every page it drives "visible", so nothing under it is hidden, frozen or
// discarded as a person's background tab is.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function launch(url, { headless = true, args = [] } = {}) {
  const profile = mkdtempSync(join(tmpdir(), "zt-proto-profile-"));
  // `chrome://discards` is one of Chromium's debugging pages, which this preference turns on.
  writeFileSync(
    join(profile, "Local State"),
    JSON.stringify({ internal_only_uis_enabled: true }),
  );
  const child = spawn(
    chromium.executablePath(),
    [
      ...(headless ? ["--headless=new"] : []),
      "--remote-debugging-port=0",
      "--no-sandbox",
      "--disable-gpu",
      "--no-first-run",
      "--no-default-browser-check",
      "--password-store=basic",
      "--use-mock-keychain",
      `--user-data-dir=${profile}`,
      ...args,
      url,
    ],
    {
      detached: true,
      stdio: [
        "ignore",
        "ignore",
        process.env.CHROME_LOG ? "inherit" : "ignore",
      ],
    },
  );
  let port;
  for (let i = 0; i < 200 && !port; i += 1) {
    await sleep(50);
    try {
      port = readFileSync(join(profile, "DevToolsActivePort"), "utf8").split(
        "\n",
      );
    } catch {}
  }
  const socket = new WebSocket(`ws://127.0.0.1:${port[0]}${port[1]}`);
  await new Promise((r, j) => ((socket.onopen = r), (socket.onerror = j)));
  const waiting = new Map();
  const listeners = [];
  let id = 0;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) {
      const { resolve, reject } = waiting.get(message.id) ?? {};
      waiting.delete(message.id);
      if (message.error) reject?.(new Error(message.error.message));
      else resolve?.(message.result);
    } else listeners.forEach((l) => l(message));
  };
  const send = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      waiting.set(++id, { resolve, reject });
      socket.send(JSON.stringify({ id, method, params, sessionId }));
      setTimeout(
        () => reject(new Error(`${method} had no answer in 5 s`)),
        5000,
      ).unref();
    });
  const targets = async () =>
    (await send("Target.getTargets", { filter: [{}] })).targetInfos;
  /** A session with the target that `is` picks. */
  const attach = async (is) => {
    for (let i = 0; i < 100; i += 1) {
      const target = (await targets()).find(is);
      if (target) {
        const { sessionId } = await send("Target.attachToTarget", {
          targetId: target.targetId,
          flatten: true,
        });
        return {
          targetId: target.targetId,
          send: (method, params) => send(method, params, sessionId),
          evaluate: async (expression) =>
            (
              await send(
                "Runtime.evaluate",
                { expression, returnByValue: true, awaitPromise: true },
                sessionId,
              )
            ).result.value,
          detach: () => send("Target.detachFromTarget", { sessionId }),
        };
      }
      await sleep(50);
    }
    throw new Error("no such target");
  };
  const stop = async () => {
    socket.close();
    try {
      process.kill(-child.pid, "SIGKILL");
    } catch {}
    await sleep(300);
    rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
  };
  return { send, targets, attach, stop, listeners };
}
