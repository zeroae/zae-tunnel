// The GitHub App bridge issues broker JWTs after checking team membership.
// Its browser handoff has a separate state namespace from the native listener.
import { TunnelError } from "./errors.js";

export function githubState(broker: string, nonce: string): string {
  const prefix = btoa(broker)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
  return `${prefix}.page.${nonce}`;
}

function bytes(encoded: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9_-]+$/.test(encoded)) throw new Error();
  return Uint8Array.from(
    atob(encoded.replaceAll("-", "+").replaceAll("_", "/")),
    (c) => c.charCodeAt(0),
  );
}

function json(encoded: string) {
  return JSON.parse(
    new TextDecoder("utf-8", { fatal: true }).decode(bytes(encoded)),
  );
}

export async function githubIdentity(
  token: string,
  server: { issuer: string; jwks: string; clientId: string; scope: string },
  broker: string,
): Promise<{ subject: string; expires: number }> {
  try {
    const parts = token.split(".");
    if (parts.length !== 3) throw new Error();
    const [head, payload, signature] = parts;
    const header = json(head);
    if (
      header.alg !== "RS256" ||
      typeof header.kid !== "string" ||
      !header.kid ||
      header.crit !== undefined
    )
      throw new Error();
    const res = await fetch(server.jwks, {
      credentials: "omit",
      redirect: "error",
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) throw new Error();
    const { keys } = (await res.json()) as {
      keys: (JsonWebKey & { kid?: string })[];
    };
    const matching = keys.filter(
      (k) =>
        k.kid === header.kid &&
        k.kty === "RSA" &&
        k.alg === "RS256" &&
        k.use === "sig",
    );
    if (matching.length !== 1) throw new Error();
    const key = await crypto.subtle.importKey(
      "jwk",
      matching[0],
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      false,
      ["verify"],
    );
    if (
      !(await crypto.subtle.verify(
        "RSASSA-PKCS1-v1_5",
        key,
        bytes(signature),
        new TextEncoder().encode(`${head}.${payload}`),
      ))
    )
      throw new Error();
    const c = json(payload);
    const now = Date.now() / 1000;
    const audience =
      Array.isArray(c.aud) && c.aud.length === 1 ? c.aud[0] : c.aud;
    if (
      c.iss !== server.issuer ||
      audience !== broker ||
      c.client_id !== server.clientId ||
      c.token_use !== "access" ||
      typeof c.scope !== "string" ||
      !c.scope.split(" ").includes(server.scope) ||
      !Number.isSafeInteger(c.exp) ||
      c.exp <= now ||
      (c.nbf !== undefined && (!Number.isSafeInteger(c.nbf) || c.nbf > now)) ||
      typeof c.sub !== "string" ||
      !/^github:[1-9][0-9]*$/.test(c.sub)
    )
      throw new Error();
    return { subject: c.sub, expires: c.exp * 1000 };
  } catch {
    // Never interpolate provider responses: they can contain access credentials.
    throw new TunnelError(
      "sign-in needed",
      "the GitHub broker access token could not be verified",
    );
  }
}
