// PROTOTYPE (#472). One command: every question, in order. About 15 minutes, in the foreground.
//   node packages/zae-tunnel/prototype-stand-ins/run.mjs            all
//   ONLY=1,5 node packages/zae-tunnel/prototype-stand-ins/run.mjs   some (see SCRIPTS)
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const HERE = fileURLToPath(new URL("./", import.meta.url));
const SCRIPTS = {
  1: ["s1-websocket.mjs", "s1b-flow.mjs"],
  2: ["s2-fetch.mjs"],
  3: ["s3-tabs.mjs"],
  4: ["s4-token.mjs", "s4-end.mjs"],
  5: ["s5-signout.mjs", "s5-discard.mjs"],
  6: ["s6-build.mjs"],
  7: ["s7-cost.mjs"],
};
const only = process.env.ONLY?.split(",");
execFileSync("node", [`${HERE}build.mjs`], { stdio: "inherit" });
for (const [n, files] of Object.entries(SCRIPTS)) {
  if (only && !only.includes(n)) continue;
  for (const file of files) {
    console.log(`\n===== question ${n}: ${file}`);
    execFileSync("node", [`${HERE}${file}`], {
      stdio: "inherit",
      env: { ...process.env, BUSY: process.env.BUSY ?? "2500" },
    });
  }
}
