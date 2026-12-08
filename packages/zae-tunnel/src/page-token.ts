// Access tokens from the external sign-in methods are verified before a page can use them.
// Only keys from the discovered provider are considered; each provider checks its own claims.
import { TunnelError } from "./errors.js";

export function object(value: unknown): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("expected a JSON object");
  }
  return value as Record<string, unknown>;
}

export async function readJson(url: URL): Promise<Record<string, unknown>> {
  const response = await fetch(url, {
    credentials: "omit",
    redirect: "error",
    referrerPolicy: "no-referrer",
    signal: AbortSignal.timeout(30_000),
  });
  if (!response.ok) throw new Error(`answered ${response.status}`);
  return object(await response.json());
}

function bytes(part: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9_-]+$/.test(part)) throw new Error("invalid JWT encoding");
  return Uint8Array.from(
    atob(part.replaceAll("-", "+").replaceAll("_", "/")),
    (letter) => letter.charCodeAt(0),
  );
}

function decode(part: string): Record<string, unknown> {
  return object(
    JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes(part))),
  );
}

/** Check the signature and validity period shared by the three RS256 access token profiles. */
export async function verifySignedToken(jwks: URL, token: string) {
  try {
    const parts = token.split(".");
    if (parts.length !== 3) throw new Error();
    const [headerPart, claimPart, signature] = parts;
    const header = decode(headerPart);
    if (
      header.alg !== "RS256" ||
      typeof header.kid !== "string" ||
      !header.kid ||
      header.crit !== undefined
    ) {
      throw new Error();
    }
    const { keys } = await readJson(jwks);
    if (!Array.isArray(keys)) throw new Error();
    const matching = keys.filter((key) => key?.kid === header.kid);
    if (matching.length !== 1) throw new Error();
    const key = object(matching[0]);
    if (
      key.kty !== "RSA" ||
      (key.alg !== undefined && key.alg !== "RS256") ||
      (key.use !== undefined && key.use !== "sig") ||
      (key.key_ops !== undefined &&
        !(Array.isArray(key.key_ops) && key.key_ops.includes("verify")))
    )
      throw new Error();
    const publicKey = await crypto.subtle.importKey(
      "jwk",
      key as JsonWebKey,
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      false,
      ["verify"],
    );
    const valid = await crypto.subtle.verify(
      "RSASSA-PKCS1-v1_5",
      publicKey,
      bytes(signature),
      new TextEncoder().encode(`${headerPart}.${claimPart}`),
    );
    if (!valid) throw new Error();
    const claims = decode(claimPart);
    const now = Math.floor(Date.now() / 1000);
    const validTime = (time: unknown): time is number =>
      typeof time === "number" && Number.isSafeInteger(time) && time >= 0;
    if (
      !validTime(claims.exp) ||
      claims.exp <= now ||
      [claims.nbf, claims.iat].some(
        (time) => time !== undefined && (!validTime(time) || time > now),
      )
    ) {
      throw new Error();
    }
    return { header, claims, key, expires: claims.exp * 1000 };
  } catch {
    throw new TunnelError(
      "sign-in needed",
      "the provider did not give a valid signed access token",
    );
  }
}

export function base64url(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}
