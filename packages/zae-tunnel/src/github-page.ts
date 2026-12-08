// The GitHub App bridge issues broker JWTs after checking team membership.
// Its browser handoff has a separate state namespace from the native listener.

import { TunnelError } from "./errors.js";
import { base64url, verifySignedToken } from "./page-token.js";

export function githubState(broker: string, nonce: string): string {
  const prefix = base64url(new TextEncoder().encode(broker));
  return `${prefix}.page.${nonce}`;
}

export async function githubIdentity(
  token: string,
  server: { issuer: string; jwks: string; clientId: string; scope: string },
  broker: string,
): Promise<{ subject: string; expires: number }> {
  try {
    const {
      claims: c,
      key,
      expires,
    } = await verifySignedToken(new URL(server.jwks), token);
    if (key.alg !== "RS256" || key.use !== "sig") throw new Error();
    const audience =
      Array.isArray(c.aud) && c.aud.length === 1 ? c.aud[0] : c.aud;
    if (
      c.iss !== server.issuer ||
      audience !== broker ||
      c.client_id !== server.clientId ||
      c.token_use !== "access" ||
      typeof c.scope !== "string" ||
      !c.scope.split(" ").includes(server.scope) ||
      typeof c.sub !== "string" ||
      !/^github:[1-9][0-9]*$/.test(c.sub)
    )
      throw new Error();
    return { subject: c.sub, expires };
  } catch {
    // Never interpolate provider responses: they can contain access credentials.
    throw new TunnelError(
      "sign-in needed",
      "the GitHub broker access token could not be verified",
    );
  }
}
