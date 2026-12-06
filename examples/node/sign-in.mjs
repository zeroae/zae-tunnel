// The sign-in that `zae-tunnel auth login <BROKER>` keeps, as an access token function: a
// program of your own has a sign-in of its own, and gives the client its function.
//
// The command line keeps the refresh token in a file of its folder, one for each broker.
// This renews it with OAuth's refresh grant (RFC 6749, section 6), at the token endpoint
// that the sign-in got it from, and holds the access token until a minute before it
// expires. A refresh token that the renewal replaces is kept in its place.
import { readFile, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { TunnelError } from "@zeroae/zae-tunnel";

/** The command line's folder, as it finds it. */
export function configFolder() {
  if (process.env.ZAE_TUNNEL_CONFIG_DIR)
    return process.env.ZAE_TUNNEL_CONFIG_DIR;
  const base =
    process.platform === "win32"
      ? process.env.LOCALAPPDATA
      : process.platform === "darwin"
        ? join(homedir(), "Library", "Application Support")
        : process.env.XDG_CONFIG_HOME || join(homedir(), ".config");
  return join(base ?? homedir(), "zae-tunnel");
}

/** How long before it expires an access token is renewed, in milliseconds. */
const EARLY = 60_000;

/** A function that gives an access token for the broker, from the kept sign-in. */
export function keptSignIn(broker, folder = configFolder()) {
  const origin = new URL(broker).origin;
  // A file's name on Windows has no colon and no slash.
  const file = join(
    folder,
    "sign-in",
    `${origin.replace("://", "_").replaceAll(":", "-")}.json`,
  );
  let held;
  let renewing;
  return () => {
    if (held !== undefined && Date.now() < held.until) return held.token;
    renewing ??= renew(origin, file).then(
      (token) => {
        held = token;
        renewing = undefined;
        return token.token;
      },
      (error) => {
        renewing = undefined;
        throw error;
      },
    );
    return renewing;
  };
}

async function renew(origin, file) {
  let text;
  try {
    text = await readFile(file, "utf8");
  } catch (error) {
    if (error.code === "ENOENT") {
      throw new TunnelError("sign-in needed", `not signed in to ${origin}`);
    }
    throw new TunnelError("sign-in needed", `${file}: ${error.message}`);
  }
  let kept;
  try {
    kept = JSON.parse(text);
  } catch {
    throw new TunnelError("sign-in needed", `${file}: not a sign-in`);
  }
  const { token_endpoint, client_id, refresh_token } = kept;
  const endpoint = new URL(token_endpoint);
  // The refresh token goes only where the sign-in got it, and over TLS but on this machine.
  if (
    endpoint.protocol !== "https:" &&
    !(endpoint.protocol === "http:" && endpoint.hostname === "127.0.0.1")
  ) {
    throw new TunnelError("sign-in needed", `${file}: not a sign-in`);
  }
  const asked = Date.now();
  let answer;
  try {
    answer = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "refresh_token",
        refresh_token,
        client_id,
      }),
      signal: AbortSignal.timeout(30_000),
    });
  } catch (error) {
    throw new TunnelError(
      "broker unreachable",
      `${endpoint}: ${error.message}`,
    );
  }
  const body = await answer.json().catch(() => ({}));
  if (!answer.ok || typeof body.access_token !== "string") {
    throw new TunnelError(
      "sign-in needed",
      `${endpoint} did not renew the sign-in: ${body.error ?? answer.status}`,
    );
  }
  if (
    typeof body.refresh_token === "string" &&
    body.refresh_token !== refresh_token &&
    (await readFile(file, "utf8")) === text
  ) {
    await writeFile(
      file,
      JSON.stringify({ ...kept, refresh_token: body.refresh_token }),
    );
  }
  const lasts = (Number(body.expires_in) || 0) * 1000;
  return { token: body.access_token, until: asked + lasts - EARLY };
}
