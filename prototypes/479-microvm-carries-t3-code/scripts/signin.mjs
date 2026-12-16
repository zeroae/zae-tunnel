// PROTOTYPE #479: signs the throwaway user in with the command line, as scripts/examples does.
// usage: ZAE_TUNNEL_CONFIG_DIR=<dir> node signin.mjs <zae-tunnel binary> <broker url> <user> <password>
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { signInOnPage } from "../../../scripts/examples/sign-in.mjs";

const [bin, broker, user, password] = process.argv.slice(2);
const child = spawn(bin, ["auth", "login", broker], { stdio: ["ignore", "pipe", "pipe"] });
let started = false;
let signed;
const done = new Promise((r) => (signed = r));
const onLine = async (line) => {
  if (line.startsWith("https://") && !started) {
    started = true;
    await signInOnPage(line, user, password);
  }
  if (line.startsWith("Signed in to ")) { console.log(line); signed(); }
};
createInterface({ input: child.stdout }).on("line", onLine);
createInterface({ input: child.stderr }).on("line", onLine);
await Promise.race([done, new Promise((_, j) => setTimeout(() => j(new Error("timeout")), 60000))]);
child.kill();
