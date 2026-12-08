// The external provider profile shared with the native CLI (sign_in/server.rs)
// and the broker's verified claim mapping (zae-tunnel-types/src/oidc.rs).
import { isThisMachine } from "./broker.js";
import { TunnelError } from "./errors.js";

const PATIENCE = 30_000;

interface Claims {
  subject: string;
  client: string;
  tokenKind: string;
  accessValue: string;
}

export interface OidcPage {
  issuer: string;
  jwks: URL;
  claims: Claims;
}

function object(value: unknown): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    throw new Error("expected a JSON object");
  return value as Record<string, unknown>;
}

function mapping(value: unknown): Claims {
  const fields = object(value);
  const { subject, client, tokenKind, accessValue } = fields;
  const names = [subject, client, tokenKind];
  const reserved = ["iss", "aud", "scope", "exp", "nbf", "iat"];
  if (
    Object.keys(fields).length !== 4 ||
    !names.every(
      (n) =>
        typeof n === "string" &&
        n.length > 0 &&
        n.length <= 64 &&
        !/[^A-Za-z0-9_]/.test(n) &&
        !reserved.includes(n),
    ) ||
    new Set(names).size !== 3 ||
    typeof accessValue !== "string" ||
    accessValue.length === 0 ||
    /[^!-~]/.test(accessValue)
  )
    throw new Error("invalid OIDC claim mapping");
  return {
    subject: subject as string,
    client: client as string,
    tokenKind: tokenKind as string,
    accessValue,
  };
}

async function readJson(url: URL) {
  const response = await fetch(url, {
    redirect: "error",
    credentials: "omit",
    referrerPolicy: "no-referrer",
    signal: AbortSignal.timeout(PATIENCE),
  });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return object(await response.json());
}

export async function discoverOidc(broker: URL, config: unknown) {
  try {
    const advertised = object(config);
    const claims = mapping(advertised.claims);
    const address = (text: unknown) => {
      if (typeof text !== "string") throw new Error("missing OIDC URL");
      const url = new URL(text);
      if (
        !(
          url.protocol === "https:" ||
          (isThisMachine(broker) && isThisMachine(url))
        ) ||
        url.username ||
        url.password ||
        /[?#]/.test(text)
      )
        throw new Error("invalid OIDC URL");
      return url;
    };
    const issuer = address(advertised.issuer);
    const exact = advertised.issuer as string;
    if (exact !== issuer.href && exact !== issuer.origin)
      throw new Error("invalid issuer");
    const metadata = await readJson(
      new URL(`${exact.replace(/\/$/, "")}/.well-known/openid-configuration`),
    );
    if (metadata.issuer !== exact)
      throw new Error("discovery issuer differs from configured issuer");
    const endpoint = (name: string) => {
      const url = address(metadata[name]);
      if (
        url.origin !== issuer.origin ||
        !url.pathname.startsWith(`${issuer.pathname.replace(/\/$/, "")}/`)
      )
        throw new Error(`${name} is outside the issuer`);
      return url;
    };
    for (const [field, required] of [
      ["response_types_supported", "code"],
      ["code_challenge_methods_supported", "S256"],
    ]) {
      if (
        !Array.isArray(metadata[field]) ||
        !metadata[field].includes(required)
      )
        throw new Error(`${field} lacks ${required}`);
    }
    return {
      issuer: exact,
      authorization: endpoint("authorization_endpoint"),
      token: endpoint("token_endpoint"),
      revocation:
        metadata.revocation_endpoint == null
          ? undefined
          : endpoint("revocation_endpoint"),
      logout:
        metadata.end_session_endpoint == null
          ? undefined
          : endpoint("end_session_endpoint"),
      oidc: { issuer: exact, jwks: endpoint("jwks_uri"), claims },
    };
  } catch (error) {
    throw new TunnelError(
      "broker unreachable",
      `cannot discover OIDC provider: ${(error as Error).message}`,
    );
  }
}

function bytes(segment: string) {
  if (segment.length === 0 || /[^A-Za-z0-9_-]/.test(segment))
    throw new Error("invalid JWT encoding");
  return Uint8Array.from(
    atob(segment.replaceAll("-", "+").replaceAll("_", "/")),
    (c) => c.charCodeAt(0),
  );
}

const json = (part: string) =>
  object(
    JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes(part))),
  );

/** Return a subject only after signature, time, audience and provider-specific checks. */
export async function checkOidcToken(
  provider: OidcPage,
  token: string,
  broker: string,
  clientId: string,
  scope: string,
) {
  try {
    const parts = token.split(".");
    if (parts.length !== 3) throw new Error();
    const header = json(parts[0]);
    if (
      header.alg !== "RS256" ||
      typeof header.kid !== "string" ||
      !header.kid ||
      header.crit !== undefined
    )
      throw new Error();
    const { keys } = await readJson(provider.jwks);
    if (!Array.isArray(keys)) throw new Error();
    const matching = keys.filter((k) => k?.kid === header.kid);
    const key = matching[0];
    if (
      matching.length !== 1 ||
      key.kty !== "RSA" ||
      (key.alg !== undefined && key.alg !== "RS256") ||
      (key.use !== undefined && key.use !== "sig") ||
      (key.key_ops !== undefined &&
        !(Array.isArray(key.key_ops) && key.key_ops.includes("verify")))
    )
      throw new Error();
    const publicKey = await crypto.subtle.importKey(
      "jwk",
      key,
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      false,
      ["verify"],
    );
    if (
      !(await crypto.subtle.verify(
        "RSASSA-PKCS1-v1_5",
        publicKey,
        bytes(parts[2]),
        new TextEncoder().encode(parts.slice(0, 2).join(".")),
      ))
    )
      throw new Error();
    const claims = json(parts[1]);
    const now = Math.floor(Date.now() / 1000);
    const validTime = (time: unknown): time is number =>
      typeof time === "number" && Number.isSafeInteger(time) && time >= 0;
    if (
      !validTime(claims.exp) ||
      claims.exp <= now ||
      [claims.nbf, claims.iat].some(
        (t) => t !== undefined && (!validTime(t) || t > now),
      )
    )
      throw new Error();
    const map = provider.claims;
    const subject = claims[map.subject];
    if (
      claims.iss !== provider.issuer ||
      claims.aud !== broker ||
      claims[map.client] !== clientId ||
      claims[map.tokenKind] !== map.accessValue ||
      typeof claims.scope !== "string" ||
      !claims.scope.split(" ").includes(scope) ||
      typeof subject !== "string" ||
      subject.length !== 36 ||
      !/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(subject) ||
      subject === "00000000-0000-0000-0000-000000000000"
    )
      throw new Error();
    return { subject, expires: claims.exp * 1000 };
  } catch {
    throw new TunnelError(
      "sign-in needed",
      "the provider did not give a valid signed access token for this broker and client",
    );
  }
}
