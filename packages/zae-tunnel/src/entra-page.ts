// Microsoft public-cloud, single-tenant SPA profile (docs/reference/construct.md#entra).
// The native client and broker use the same permission and claims (types/src/entra.rs).
import { TunnelError } from "./errors.js";

const GUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const OIDC = ["openid", "profile", "offline_access"];
/** Reserved on registered Entra replies, including replies to a shared page (ADR 0005). */
export const ENTRA_REPLY = "zae_entra";

export interface EntraPage {
  tenant: string;
  api: string;
  client: string;
  issuer: string;
  keys: string;
  logout: URL;
  permission: string;
  scope: string;
  redirects: string[];
}

export function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}

export async function entraPage(
  broker: URL,
  registration: unknown,
  metadata: Record<string, unknown>,
  client: unknown,
  scope: unknown,
  redirects: unknown,
): Promise<EntraPage> {
  const fail = () =>
    new TunnelError(
      "broker unreachable",
      "invalid Entra registration, endpoints or permission for this broker",
    );
  const ids = registration as Record<string, unknown>;
  const guid = (value: unknown): string => {
    if (typeof value !== "string" || !GUID.test(value)) throw fail();
    return value.toLowerCase();
  };
  const tenant = guid(ids.tenant_id);
  const api = guid(ids.api_id);
  const publicClient = guid(ids.client_id);
  const authority = `https://login.microsoftonline.com/${tenant}`;
  const issuer = `${authority}/v2.0`;
  const keys = `${authority}/discovery/v2.0/keys`;
  const logout = new URL(`${authority}/oauth2/v2.0/logout`);
  let permission = `broker.${broker.host}`;
  if (permission.length > 64) {
    const hash = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(broker.origin),
    );
    permission = `broker_${base64url(new Uint8Array(hash))}`;
  }
  const scoped = `api://${api}/${permission}`;
  if (
    broker.protocol !== "https:" ||
    api === publicClient ||
    client !== publicClient ||
    scope !== scoped ||
    metadata.issuer !== issuer ||
    metadata.jwks_uri !== keys ||
    metadata.authorization_endpoint !== `${authority}/oauth2/v2.0/authorize` ||
    metadata.token_endpoint !== `${authority}/oauth2/v2.0/token` ||
    metadata.end_session_endpoint !== logout.href ||
    metadata.revocation_endpoint != null ||
    metadata.logout_endpoint != null ||
    !Array.isArray(redirects) ||
    !redirects.every((v) => typeof v === "string")
  )
    throw fail();
  return {
    tenant,
    api,
    client: publicClient,
    issuer,
    keys,
    logout,
    permission,
    scope: scoped,
    redirects,
  };
}

export function entraScopes(provider: EntraPage): string {
  return [provider.scope, ...OIDC].join(" ");
}

/** This library, not discovery, chooses the callback marker and its destination. */
export function entraRedirect(provider: EntraPage, base: string): string {
  const url = new URL(base);
  if (
    url.origin !== location.origin ||
    url.hash ||
    url.username ||
    url.password ||
    (url.protocol !== "https:" &&
      !(
        url.protocol === "http:" &&
        ["localhost", "127.0.0.1"].includes(url.hostname)
      )) ||
    !provider.redirects.some(
      (text) => URL.canParse(text) && new URL(text).href === url.href,
    ) ||
    url.searchParams.has(ENTRA_REPLY)
  ) {
    throw new TunnelError(
      "sign-in needed",
      "this page is not a registered redirect for the broker",
    );
  }
  url.searchParams.set(ENTRA_REPLY, provider.permission);
  return url.href;
}

function decodePart(encoded: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9_-]+$/.test(encoded)) throw new Error();
  return Uint8Array.from(
    atob(encoded.replaceAll("-", "+").replaceAll("_", "/")),
    (c) => c.charCodeAt(0),
  );
}

export async function verifyEntraAccess(
  provider: EntraPage,
  jwt: string,
  patience: number,
): Promise<{ owner: string; expires: number }> {
  const refused = () =>
    new TunnelError(
      "sign-in needed",
      "invalid signed delegated access token for this broker",
    );
  try {
    const parts = jwt.split(".");
    if (parts.length !== 3) throw refused();
    const json = (s: string) =>
      JSON.parse(
        new TextDecoder("utf-8", { fatal: true }).decode(decodePart(s)),
      );
    const header = json(parts[0]);
    if (
      header.alg !== "RS256" ||
      typeof header.kid !== "string" ||
      !header.kid ||
      header.crit !== undefined
    )
      throw refused();
    const response = await fetch(provider.keys, {
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(patience),
    });
    if (!response.ok) throw refused();
    const { keys } = await response.json();
    const jwk = keys.find(
      (k: JsonWebKey & { kid?: string }) =>
        k.kid === header.kid &&
        k.kty === "RSA" &&
        (k.use === undefined || k.use === "sig") &&
        (k.alg === undefined || k.alg === "RS256"),
    );
    const key = await crypto.subtle.importKey(
      "jwk",
      jwk,
      { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
      false,
      ["verify"],
    );
    if (
      !(await crypto.subtle.verify(
        "RSASSA-PKCS1-v1_5",
        key,
        decodePart(parts[2]),
        new TextEncoder().encode(parts.slice(0, 2).join(".")),
      ))
    )
      throw refused();
    const claim = json(parts[1]);
    const now = Date.now() / 1000;
    const permissions =
      typeof claim.scp === "string"
        ? claim.scp.split(/\s+/).filter((v: string) => v && !OIDC.includes(v))
        : [];
    if (
      claim.ver !== "2.0" ||
      claim.iss !== provider.issuer ||
      claim.tid !== provider.tenant ||
      claim.aud !== provider.api ||
      claim.azp !== provider.client ||
      claim.idtyp === "app" ||
      typeof claim.oid !== "string" ||
      !GUID.test(claim.oid) ||
      !Number.isSafeInteger(claim.exp) ||
      claim.exp <= now ||
      (claim.nbf !== undefined &&
        (!Number.isSafeInteger(claim.nbf) || claim.nbf > now)) ||
      permissions.length !== 1 ||
      permissions[0] !== provider.permission
    )
      throw refused();
    return {
      owner: `entra:${provider.tenant}:${claim.oid.toLowerCase()}`,
      expires: claim.exp * 1000,
    };
  } catch {
    throw refused();
  }
}
