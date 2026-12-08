// Our own sign-in for a page: OAuth's authorization code grant with PKCE (RFC 7636) and
// an ordinary redirect, at the authority that the broker's metadata document names
// (crates/zae-tunnel-client/src/sign_in/server.rs). It is optional: a page whose app
// signs its people in to the same user pool gives the client a token function of its own.

import { brokerUrl, isThisMachine, pageTokenBrokers } from "./broker.js";
import {
  base64url,
  ENTRA_REPLY,
  type EntraPage,
  entraPage,
  entraRedirect,
  entraScopes,
  verifyEntraAccess,
} from "./entra-page.js";
import { TunnelError, words } from "./errors.js";

/** How long one request to the sign-in's server may take. */
const PATIENCE = 30_000;

/** How long before it expires an access token is renewed. */
const EARLY = 60_000;

/** The parameters that the sign-in's answer brings back on the page's address. */
const ANSWER = [
  "code",
  "state",
  "error",
  "error_description",
  "iss",
  "session_state",
];

/** What the broker's metadata document says of signing in. */
interface Server {
  clientId: string;
  scope: string;
  issuer: string;
  entra?: EntraPage;
  authorization: URL;
  token: URL;
  revocation: URL | undefined;
  logout: URL | undefined;
}

/** What a tab keeps of its sign-in, across the redirect and a reload. */
interface Kept {
  /** A sign-in under way: what its answer must carry, and its verifier. */
  pending?: {
    state: string;
    verifier: string;
    redirect: string;
    binding: string;
  };
  /** A sign-in that holds, with where its refresh token came from. */
  signedIn?: {
    binding?: string;
    redirect?: string;
    owner?: string;
    refreshToken: string;
    tokenEndpoint: string;
    revocationEndpoint?: string;
    clientId: string;
  };
  /**
   * What a sign-out could not do before it sent the page to the user pool's sign-out
   * page, said when the page comes back.
   */
  incomplete?: string;
}

/** How a page signs in. */
export interface PageSignInOptions {
  /**
   * The page address listed in the deployment’s `pageRedirects`. Entra adds a
   * broker-specific query parameter to the registered SPA reply.
   *
   * @default the page's address, with no query and no fragment
   */
  redirect?: string;
  /**
   * Where the tab keeps the sign-in under way and its refresh token.
   *
   * @default the tab's `sessionStorage`, which the tab alone reads and which ends with it
   */
  storage?: Storage;
}

/**
 * A person's sign-in to a broker, in a page: the authorization code grant with PKCE and
 * an ordinary redirect, so that the page never handles the person's password. Its
 * {@link PageSignIn.accessToken} is the function that a {@link Client} takes:
 *
 * ```js
 * const signIn = new PageSignIn(broker);
 * // On the page a sign-out came back to, this throws `sign-out incomplete` once when
 * // the sign-out could not do all it should.
 * if (!(await signIn.complete())) await signIn.signIn(); // the page goes away
 * const client = new Client(broker, signIn.accessToken);
 * ```
 *
 * The token is asked for the broker alone (Cognito's resource or Entra's origin-specific
 * delegated permission), and its refresh token
 * is sent only where the sign-in got it.
 *
 * A page that lets its person choose the broker, rather than naming its own, gives each
 * broker a redirect address of its own: where two share one, a broker that somebody
 * else runs can have the person sign in at a real user pool and take the code that it
 * sends back (OAuth's mix-up, RFC 9700, section 4.4).
 */
export class PageSignIn {
  /** The broker's URL. */
  readonly broker: string;
  /** Where the person comes back to. */
  readonly redirect: string;
  #storage: Storage;
  #key: string;
  #server: Promise<Server> | undefined;
  #held: { token: string; renew: number } | undefined;
  #renewing: Promise<string> | undefined;
  /** Counts the sign-outs: what was asked for before one is not kept after it. */
  #signOuts = 0;

  constructor(broker: string, options: PageSignInOptions = {}) {
    this.broker = brokerUrl(broker).origin;
    this.redirect =
      options.redirect ?? `${location.origin}${location.pathname}`;
    this.#storage = options.storage ?? sessionStorage;
    this.#key = `zae-tunnel sign-in ${this.broker}`;
    pageTokenBrokers.set(this.accessToken, this.broker);
  }

  #redirect(server: Server): string {
    const url = new URL(this.redirect);
    if (
      url.searchParams.has(ENTRA_REPLY) ||
      ANSWER.some((name) => url.searchParams.has(name))
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the redirect contains a reserved response parameter",
      );
    }
    return server.entra ? entraRedirect(server.entra, url.href) : url.href;
  }

  /** Whether the tab holds a sign-in. */
  get signedIn(): boolean {
    return this.#held !== undefined || this.#kept().signedIn !== undefined;
  }

  /**
   * Sends the person to sign in: the page goes to the user pool's sign-in, which sends
   * them back to {@link PageSignIn.redirect}, where {@link PageSignIn.complete} takes
   * the answer.
   */
  async signIn(): Promise<void> {
    const server = await this.#serverOf();
    const redirect = this.#redirect(server);
    const verifier = base64url(random(32));
    const state = base64url(random(16));
    const challenge = base64url(
      new Uint8Array(
        await crypto.subtle.digest(
          "SHA-256",
          new TextEncoder().encode(verifier),
        ),
      ),
    );
    const { incomplete: _, ...kept } = this.#kept();
    this.#keep({
      ...kept,
      pending: {
        state,
        verifier,
        redirect,
        binding: binding(server, this.broker),
      },
    });
    const address = new URL(server.authorization);
    address.search = new URLSearchParams({
      response_type: "code",
      client_id: server.clientId,
      redirect_uri: redirect,
      scope: server.entra ? entraScopes(server.entra) : server.scope,
      state,
      code_challenge: challenge,
      code_challenge_method: "S256",
      ...(server.entra
        ? { response_mode: "query", prompt: "select_account" }
        : { resource: this.broker }),
    }).toString();
    location.assign(address.href);
  }

  /**
   * Takes the sign-in's answer on the page that the person came back to, and takes it
   * off the page's address. Whether the tab holds a sign-in now: where the address
   * carries no answer, whether it did already.
   *
   * An answer that this tab's own sign-in did not ask for is refused, as is a refusal
   * of the sign-in, with `sign-in needed`. On the page that a sign-out came back to,
   * what it could not do fails once with `sign-out incomplete`.
   */
  async complete(): Promise<boolean> {
    const here = new URL(location.href);
    const answer = here.searchParams;
    if (!answer.has("code") && !answer.has("error")) {
      if (answer.has(ENTRA_REPLY)) {
        answer.delete(ENTRA_REPLY);
        history.replaceState(history.state, "", here.href);
      }
      const { incomplete, ...kept } = this.#kept();
      if (incomplete !== undefined) {
        this.#keep(kept);
        throw new TunnelError("sign-out incomplete", incomplete);
      }
      return this.signedIn;
    }
    const issuer = answer.get("iss");
    const ambiguous = ANSWER.some((name) => answer.getAll(name).length > 1);
    const code = answer.get("code");
    const state = answer.get("state");
    const error = answer.get("error");
    const description = answer.get("error_description") ?? undefined;
    // Keep the original encoding of the registered query parameters. Mutating
    // URLSearchParams would rewrite %20 as + even for an unrelated parameter.
    here.search = here.search
      .slice(1)
      .split("&")
      .filter((pair) => {
        const [name] = new URLSearchParams(pair).keys();
        return !ANSWER.includes(name);
      })
      .join("&");
    const receivedAt = here.href;
    if (here.searchParams.has(ENTRA_REPLY))
      here.searchParams.delete(ENTRA_REPLY);
    history.replaceState(history.state, "", here.href);
    const kept = this.#kept();
    const pending = kept.pending;
    delete kept.pending;
    this.#keep(kept);
    if (pending === undefined || state === null || pending.state !== state) {
      throw new TunnelError(
        "sign-in needed",
        "the answer is of no sign-in that this tab asked for",
      );
    }
    if (ambiguous || receivedAt !== pending.redirect) {
      throw new TunnelError(
        "sign-in needed",
        "the answer did not return to the exact redirect",
      );
    }
    if (error !== null || code === null) {
      throw new TunnelError(
        "sign-in needed",
        words(error ?? "no code", description),
      );
    }
    const signOuts = this.#signOuts;
    const server = await this.#serverOf();
    if (
      pending.binding !== binding(server, this.broker) ||
      pending.redirect !== this.#redirect(server) ||
      (issuer !== null && issuer !== server.issuer)
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the answer belongs to another authorization server",
      );
    }
    const tokens = await this.#token(signOuts, server.token, server, {
      grant_type: "authorization_code",
      code,
      redirect_uri: pending.redirect,
      code_verifier: pending.verifier,
      client_id: server.clientId,
    });
    if (tokens.refreshToken !== undefined) {
      this.#keep({
        signedIn: {
          binding: pending.binding,
          redirect: pending.redirect,
          owner: tokens.owner,
          refreshToken: tokens.refreshToken,
          tokenEndpoint: server.token.href,
          revocationEndpoint: server.revocation?.href,
          clientId: server.clientId,
        },
      });
    }
    return true;
  }

  /**
   * A current access token: the one held, or a renewed one when that is about to
   * expire. Nobody is asked anything; with no sign-in it fails with `sign-in needed`.
   */
  readonly accessToken = (): string | Promise<string> => {
    const held = this.#held;
    if (held !== undefined && Date.now() < held.renew) return held.token;
    if (this.#renewing === undefined) {
      const renewing = this.#renew().finally(() => {
        if (this.#renewing === renewing) this.#renewing = undefined;
      });
      this.#renewing = renewing;
    }
    return this.#renewing;
  };

  async #renew(): Promise<string> {
    const signOuts = this.#signOuts;
    const signedIn = this.#kept().signedIn;
    if (signedIn === undefined) {
      this.#held = undefined;
      throw new TunnelError(
        "sign-in needed",
        "nobody is signed in on this tab",
      );
    }
    const server = await this.#serverOf();
    if (
      (signedIn.binding !== undefined || server.entra) &&
      signedIn.binding !== binding(server, this.broker)
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the broker’s sign-in has changed",
      );
    }
    if (server.entra && signedIn.redirect !== this.#redirect(server))
      throw new TunnelError("sign-in needed", "the page redirect changed");
    const tokens = await this.#token(
      signOuts,
      new URL(signedIn.tokenEndpoint),
      server,
      {
        grant_type: "refresh_token",
        refresh_token: signedIn.refreshToken,
        client_id: signedIn.clientId,
      },
      signedIn.owner,
    );
    if (tokens.refreshToken !== undefined) {
      this.#keep({
        ...this.#kept(),
        signedIn: { ...signedIn, refreshToken: tokens.refreshToken },
      });
    }
    return tokens.accessToken;
  }

  /**
   * Signs out on this tab. For Entra it forgets both tokens and navigates to the tenant
   * logout endpoint with the registered return address. Microsoft may show an account
   * picker and upstream SSO may still hold. For Cognito it revokes the refresh token where it came
   * from (RFC 7009), and then ends the user pool's own session in the browser, so that
   * the next sign-in there asks the person again: the page goes to the user pool's
   * sign-out page, which sends it back to {@link PageSignIn.redirect}. The deployment
   * lists that address among its `pageRedirects`. The person's sign-ins in other
   * browsers hold.
   *
   * The tokens are forgotten first, whatever becomes of the rest. A sign-out that
   * cannot send the page to the sign-out page fails with `sign-out incomplete`, and
   * one whose refresh token could not be revoked says so with `sign-out incomplete`
   * when the page comes back, from {@link PageSignIn.complete}.
   */
  async signOut(): Promise<void> {
    const signedIn = this.#kept().signedIn;
    this.#signOuts += 1;
    this.#renewing = undefined;
    this.#held = undefined;
    this.#keep({});
    const reasons: string[] = [];
    if (signedIn !== undefined && signedIn.owner === undefined) {
      const failed =
        signedIn.revocationEndpoint === undefined
          ? `${this.broker} names no revocation_endpoint`
          : await revoke(
              signedIn.revocationEndpoint,
              signedIn.refreshToken,
              signedIn.clientId,
            );
      if (failed !== undefined) reasons.push(failed);
    }
    let page: URL;
    try {
      page = await this.#signOutPage(signedIn);
    } catch (error) {
      reasons.push(
        `the browser's sign-in may still hold: ${(error as Error).message}`,
      );
      throw new TunnelError("sign-out incomplete", reasons.join("; "));
    }
    if (reasons.length > 0) this.#keep({ incomplete: reasons.join("; ") });
    location.assign(page.href);
  }

  /**
   * The user pool's sign-out page, which sends the browser back to the page: that of
   * the user pool the tab signed in at, when it signed in at one.
   */
  async #signOutPage(signedIn: Kept["signedIn"]): Promise<URL> {
    const server = await this.#serverOf();
    if (
      signedIn &&
      (signedIn.tokenEndpoint !== server.token.href ||
        ((signedIn.binding !== undefined || server.entra) &&
          signedIn.binding !== binding(server, this.broker)))
    ) {
      throw new Error("the broker's sign-in is another one now");
    }
    if (server.entra) {
      const redirect = this.#redirect(server);
      if (signedIn && signedIn.redirect !== redirect)
        throw new Error("the page redirect changed");
      const page = new URL(server.entra.logout);
      page.searchParams.set("post_logout_redirect_uri", redirect);

      return page;
    }
    if (server.logout === undefined) {
      throw new Error(`${this.broker} names no logout_endpoint`);
    }
    const page = new URL(server.logout);
    page.search = new URLSearchParams({
      client_id: server.clientId,
      logout_uri: this.redirect,
    }).toString();
    return page;
  }

  /**
   * Asks the token endpoint, and holds the access token it gives, unless the tab signed
   * out since `signOuts` were counted.
   */
  async #token(
    signOuts: number,
    endpoint: URL,
    server: Server,
    form: Record<string, string>,
    owner?: string,
  ): Promise<{
    accessToken: string;
    refreshToken: string | undefined;
    owner?: string;
  }> {
    const asked = Date.now();
    let answer: Response;
    let body: Record<string, unknown>;
    try {
      answer = await fetch(endpoint, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        redirect: "error",
        credentials: "omit",
        referrerPolicy: "no-referrer",
        body: new URLSearchParams(
          server.entra ? { ...form, scope: entraScopes(server.entra) } : form,
        ),
        signal: AbortSignal.timeout(PATIENCE),
      });
      body = (await answer.json().catch(() => ({}))) ?? {};
    } catch (error) {
      throw new TunnelError(
        "broker unreachable",
        `${endpoint}: ${words((error as Error).message)}`,
      );
    }
    if (!answer.ok) {
      const error = typeof body.error === "string" ? body.error : "";
      if (
        server.entra &&
        form.grant_type === "refresh_token" &&
        [
          "invalid_grant",
          "interaction_required",
          "login_required",
          "consent_required",
        ].includes(error)
      ) {
        const kept = this.#kept();
        if (
          kept.signedIn?.refreshToken === form.refresh_token &&
          signOuts === this.#signOuts
        ) {
          delete kept.signedIn;
          this.#held = undefined;
          this.#keep(kept);
        }
      }
      throw new TunnelError(
        "sign-in needed",
        words(error || `answered ${answer.status}`),
      );
    }
    const token = body.access_token;
    const type = typeof body.token_type === "string" ? body.token_type : "";
    // Left out, it is the scope asked for (RFC 6749, section 5.1).
    const scopes = typeof body.scope === "string" ? body.scope.split(" ") : [];
    if (
      typeof token !== "string" ||
      type.toLowerCase() !== "bearer" ||
      (typeof body.scope === "string" &&
        !scopes.includes(server.scope) &&
        !(server.entra && scopes.includes(server.entra.permission)))
    ) {
      throw new TunnelError(
        "sign-in needed",
        `${endpoint} gave no access token that the broker takes`,
      );
    }
    const verified = server.entra
      ? await verifyEntraAccess(server.entra, token, PATIENCE)
      : undefined;
    if (owner !== undefined && verified?.owner !== owner)
      throw new TunnelError(
        "sign-in needed",
        "the renewed token belongs to another person",
      );
    if (
      server.entra &&
      form.grant_type === "authorization_code" &&
      (typeof body.refresh_token !== "string" || !body.refresh_token)
    )
      throw new TunnelError("sign-in needed", "no refresh token");
    if (signOuts !== this.#signOuts) {
      throw new TunnelError("sign-in needed", "the tab signed out meanwhile");
    }
    const lasts = (Number(body.expires_in) || 0) * 1000;
    this.#held = {
      token,
      renew: Math.min(asked + lasts, verified?.expires ?? Infinity) - EARLY,
    };
    const refresh = body.refresh_token;
    return {
      accessToken: token,
      owner: verified?.owner,
      refreshToken: typeof refresh === "string" ? refresh : undefined,
    };
  }

  #serverOf(): Promise<Server> {
    this.#server ??= readServer(new URL(this.broker));
    // One that could not be read is asked for again next time.
    this.#server.catch(() => {
      this.#server = undefined;
    });
    return this.#server;
  }

  #kept(): Kept {
    try {
      return JSON.parse(this.#storage.getItem(this.#key) ?? "{}") as Kept;
    } catch {
      return {};
    }
  }

  #keep(kept: Kept): void {
    if (
      kept.pending === undefined &&
      kept.signedIn === undefined &&
      kept.incomplete === undefined
    ) {
      this.#storage.removeItem(this.#key);
    } else {
      this.#storage.setItem(this.#key, JSON.stringify(kept));
    }
  }
}

/**
 * Reads the broker's metadata document and checks that the server it describes can be
 * used safely, as the Rust client does: every address is `https`, unless the broker is
 * on this machine; the endpoints are of one origin, as a user pool's are; and it takes
 * the code grant of a public client with the S256 challenge.
 */
async function readServer(broker: URL): Promise<Server> {
  const url = `${broker.origin}/.well-known/zae-tunnel`;
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${url}: ${why}`);
  let document: {
    entra?: unknown;
    page_redirect_uris?: unknown;
    client_id?: unknown;
    scope?: unknown;
    authorization_server?: Record<string, unknown>;
  };
  try {
    const answer = await fetch(url, {
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(PATIENCE),
    });
    if (!answer.ok) throw new Error(`answered ${answer.status}`);
    document = await answer.json();
  } catch (error) {
    throw wrong(words((error as Error).message));
  }
  const { client_id, scope } = document;
  const metadata = document.authorization_server ?? {};
  const entra =
    document.entra == null
      ? undefined
      : await entraPage(
          broker,
          document.entra,
          metadata,
          client_id,
          scope,
          document.page_redirect_uris,
        );
  for (const [name, value] of [
    ["client_id", client_id],
    ["scope", scope],
  ] as const) {
    if (typeof value !== "string" || !/^\S+$/.test(value)) {
      throw wrong(`${name} is not one word`);
    }
  }
  if (!entra && !(scope as string).startsWith(`${broker.origin}/`)) {
    throw wrong("scope is not the scope of this broker address");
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
        (isThisMachine(broker) &&
          isThisMachine(new URL(`http://${url.host}`))));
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
  return {
    clientId: client_id as string,
    issuer: address("issuer").href,
    entra,
    scope: scope as string,
    authorization,
    token,
    revocation,
    logout,
  };
}

/**
 * Revokes a refresh token where it came from (RFC 7009): why that failed, or nothing
 * when it did not.
 */
async function revoke(
  endpoint: string,
  token: string,
  clientId: string,
): Promise<string | undefined> {
  let answer: Response;
  try {
    answer = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ token, client_id: clientId }),
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
      signal: AbortSignal.timeout(PATIENCE),
    });
  } catch (error) {
    return `${endpoint}: ${words((error as Error).message)}`;
  }
  return answer.ok ? undefined : `${endpoint} answered ${answer.status}`;
}

function random(length: number): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(length));
}

/** Pins the selected authorization server across page navigation and reload. */
function binding(server: Server, broker: string): string {
  return JSON.stringify([
    broker,
    server.entra ? "entra" : "cognito",
    server.issuer,
    server.clientId,
    server.scope,
    server.authorization.href,
    server.token.href,
  ]);
}
