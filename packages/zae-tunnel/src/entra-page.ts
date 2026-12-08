// Microsoft public-cloud, single-tenant SPA profile (docs/reference/construct.md#entra).
// The native client and broker use the same permission and claims (types/src/entra.rs).

import { TunnelError } from "./errors.js";
import { base64url, verifySignedToken } from "./page-token.js";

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

export async function verifyEntraAccess(
  provider: EntraPage,
  jwt: string,
): Promise<{ subject: string; expires: number }> {
  const refused = () =>
    new TunnelError(
      "sign-in needed",
      "invalid signed delegated access token for this broker",
    );
  try {
    const { claims: claim, expires } = await verifySignedToken(
      new URL(provider.keys),
      jwt,
    );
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
      permissions.length !== 1 ||
      permissions[0] !== provider.permission
    )
      throw refused();
    return {
      subject: `entra:${provider.tenant}:${claim.oid.toLowerCase()}`,
      expires,
    };
  } catch {
    throw refused();
  }
}
