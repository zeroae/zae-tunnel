// The external provider profile shared with the native CLI (sign_in/server.rs)
// and the broker's verified claim mapping (zae-tunnel-types/src/oidc.rs).
import { isThisMachine } from "./broker.js";
import { TunnelError } from "./errors.js";
import { object, readJson, verifySignedToken } from "./page-token.js";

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

function mapping(value: unknown): Claims {
  const { subject, client, tokenKind, accessValue } = object(value);
  const names = [subject, client, tokenKind];
  const reserved = ["iss", "aud", "scope", "exp", "nbf", "iat"];
  if (
    Object.keys(object(value)).length !== 4 ||
    !names.every(
      (n) =>
        typeof n === "string" &&
        /^[A-Za-z0-9_]{1,64}$/.test(n) &&
        !reserved.includes(n),
    ) ||
    new Set(names).size !== 3 ||
    typeof accessValue !== "string" ||
    !/^[!-~]+$/.test(accessValue)
  )
    throw new Error("invalid OIDC claim mapping");
  return {
    subject: subject as string,
    client: client as string,
    tokenKind: tokenKind as string,
    accessValue,
  };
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

/** Return a subject only after signature, time, audience and provider-specific checks. */
export async function checkOidcToken(
  provider: OidcPage,
  token: string,
  broker: string,
  clientId: string,
  scope: string,
) {
  try {
    const { claims, expires } = await verifySignedToken(provider.jwks, token);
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
    return { subject, expires };
  } catch {
    throw new TunnelError(
      "sign-in needed",
      "the provider did not give a valid signed access token for this broker and client",
    );
  }
}
