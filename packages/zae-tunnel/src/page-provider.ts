import { isThisMachine } from "./broker.js";
import { type EntraPage, entraPage, verifyEntraAccess } from "./entra-page.js";
import { TunnelError, words } from "./errors.js";
import { githubIdentity } from "./github-page.js";
import { checkOidcToken, discoverOidc, type OidcPage } from "./oidc-page.js";
import { readJson } from "./page-token.js";

/** What the broker's metadata document says of signing in. */
export interface Server {
  issuer: string;
  provider:
    | { kind: "cognito" }
    | { kind: "github"; jwks: string }
    | { kind: "oidc"; settings: OidcPage }
    | { kind: "entra"; settings: EntraPage };
  clientId: string;
  scope: string;
  authorization: URL;
  token: URL;
  revocation: URL | undefined;
  logout: URL | undefined;
}

/**
 * Reads the broker's metadata document and checks that the server it describes can be
 * used safely, as the Rust client does: every address is `https`, unless the broker is
 * on this machine; the endpoints are of one origin, as a user pool's are; and it takes
 * the code grant of a public client with the S256 challenge.
 */
export async function readServer(broker: URL): Promise<Server> {
  const url = `${broker.origin}/.well-known/zae-tunnel`;
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${url}: ${why}`);
  let document: {
    client_id?: unknown;
    scope?: unknown;
    authorization_server?: Record<string, unknown>;
    oidc?: unknown;
    github_app?: unknown;
    entra?: unknown;
    authentication?: unknown;
    page_redirect_uris?: unknown;
  };
  try {
    document = await readJson(new URL(url));
  } catch (error) {
    throw wrong(words((error as Error).message));
  }
  const modes = [
    document.authentication,
    document.github_app,
    document.oidc,
    document.entra,
  ].filter((value) => value !== undefined);
  if (modes.length > 1)
    throw wrong("conflicting broker authentication methods");
  if (document.authentication === "aws_iam") {
    throw new TunnelError(
      "sign-in needed",
      "AWS IAM brokers require the native CLI. Browser sign-in is unavailable.",
    );
  }
  if (
    "authentication" in document ||
    ("github_app" in document && document.github_app !== true) ||
    ("entra" in document && !document.entra) ||
    ("oidc" in document && !document.oidc)
  )
    throw wrong("unknown broker authentication method");

  const { client_id, scope } = document;
  const metadata = document.authorization_server ?? {};
  for (const [name, value] of [
    ["client_id", client_id],
    ["scope", scope],
  ] as const) {
    if (typeof value !== "string" || !/^\S+$/.test(value)) {
      throw wrong(`${name} is not one word`);
    }
  }
  if (
    !document.entra &&
    !document.oidc &&
    !(scope as string).startsWith(`${broker.origin}/`)
  )
    throw wrong("scope is not the scope of this broker address");
  if ("oidc" in document) {
    if ("authorization_server" in document)
      throw wrong("ambiguous authorization provider");
    const { oidc, ...endpoints } = await discoverOidc(broker, document.oidc);
    return {
      clientId: client_id as string,
      scope: scope as string,
      provider: { kind: "oidc", settings: oidc },
      ...endpoints,
    };
  }
  let provider: Server["provider"] = { kind: "cognito" };
  if (document.entra) {
    provider = {
      kind: "entra",
      settings: await entraPage(
        broker,
        document.entra,
        metadata,
        client_id,
        scope,
        document.page_redirect_uris,
      ),
    };
  }
  const address = (name: string): URL => {
    const text = metadata[name];
    let url: URL | undefined;
    try {
      url = typeof text === "string" ? new URL(text) : undefined;
    } catch {}
    const safe =
      url !== undefined &&
      (url.protocol === "https:" ||
        (isThisMachine(broker) && isThisMachine(url))) &&
      !url.username &&
      !url.password;
    if (!safe) throw wrong(`${name} is not an https URL`);
    return url as URL;
  };
  const authorization = address("authorization_endpoint");
  if (authorization.search !== "" || authorization.hash !== "") {
    throw wrong("authorization_endpoint has more than a path");
  }
  const token = address("token_endpoint");
  if (authorization.origin !== token.origin) {
    throw wrong(
      "authorization_endpoint and token_endpoint are not of one server",
    );
  }
  // A member that is null names nothing, as serde reads it for the Rust client
  // (crates/zae-tunnel-client/src/sign_in/server.rs).
  const revocation =
    metadata.revocation_endpoint == null
      ? undefined
      : address("revocation_endpoint");
  if (revocation !== undefined && revocation.origin !== token.origin) {
    throw wrong("revocation_endpoint and token_endpoint are not of one server");
  }
  const logout =
    metadata.logout_endpoint == null ? undefined : address("logout_endpoint");
  if (logout !== undefined && logout.origin !== token.origin) {
    throw wrong("logout_endpoint and token_endpoint are not of one server");
  }
  if (logout !== undefined && (logout.search !== "" || logout.hash !== "")) {
    throw wrong("logout_endpoint has more than a path");
  }
  for (const [name, needed] of [
    ["response_types_supported", "code"],
    ["token_endpoint_auth_methods_supported", "none"],
    ["code_challenge_methods_supported", "S256"],
  ]) {
    const supported = metadata[name];
    if (!Array.isArray(supported) || !supported.includes(needed)) {
      throw wrong(`${name} has no ${needed}`);
    }
  }
  if (document.github_app) {
    const issuer = address("issuer");
    const jwks = address("jwks_uri");
    if (
      metadata.issuer !== issuer.origin ||
      token.origin !== issuer.origin ||
      jwks.href !== `${issuer.origin}/.well-known/jwks.json` ||
      scope !== `${broker.origin}/broker` ||
      [authorization, token, revocation, logout].some(
        (endpoint) => !endpoint || endpoint.search || endpoint.hash,
      )
    ) {
      throw wrong("invalid GitHub App issuer endpoints or scope");
    }
    provider = { kind: "github", jwks: jwks.href };
  }
  return {
    provider,
    issuer: typeof metadata.issuer === "string" ? metadata.issuer : "",
    clientId: client_id as string,
    scope: scope as string,
    authorization,
    token,
    revocation,
    logout,
  };
}

export async function verifiedIdentity(
  server: Server,
  token: string,
  broker: string,
) {
  switch (server.provider.kind) {
    case "cognito":
      return undefined;
    case "github":
      return githubIdentity(
        token,
        { ...server, jwks: server.provider.jwks },
        broker,
      );
    case "oidc":
      return checkOidcToken(
        server.provider.settings,
        token,
        broker,
        server.clientId,
        server.scope,
      );
    case "entra":
      return verifyEntraAccess(server.provider.settings, token);
  }
}
