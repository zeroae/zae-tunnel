// Our own sign-in for a page: OAuth's authorization code grant with PKCE (RFC 7636) and
// an ordinary redirect, at the provider that the broker's metadata document names
// (crates/zae-tunnel-client/src/sign_in/server.rs). It is optional: a page whose app
// signs its people in to the same provider gives the client a token function of its own.

import { brokerUrl, isThisMachine } from "./broker.js";
import { TunnelError, words } from "./errors.js";
import { checkOidcToken, discoverOidc, type OidcPage } from "./oidc-page.js";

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
  issuer: string;
  oidc?: OidcPage;
  clientId: string;
  scope: string;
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
  logout?: { state: string; redirect: string };
  /** A sign-in that holds, with where its refresh token came from. */
  signedIn?: {
    binding?: string;
    subject?: string;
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
   * The exact return address registered with the provider for sign-in and sign-out.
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
 * The token is asked for the broker alone (RFC 8707's `resource`), and its refresh token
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
    const redirect = new URL(this.redirect);
    if (
      redirect.username ||
      redirect.password ||
      redirect.hash ||
      (globalThis.location?.origin && redirect.origin !== location.origin) ||
      ANSWER.some((name) => redirect.searchParams.has(name))
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the callback must be an address of this page’s origin without OAuth parameters or a fragment",
      );
    }
    this.#storage = options.storage ?? sessionStorage;
    this.#key = `zae-tunnel sign-in ${this.broker}`;
  }

  /** Whether the tab holds a sign-in. */
  get signedIn(): boolean {
    return this.#held !== undefined || this.#kept().signedIn !== undefined;
  }

  /**
   * Sends the person to sign in: the page goes to the provider's sign-in, which sends
   * them back to {@link PageSignIn.redirect}, where {@link PageSignIn.complete} takes
   * the answer.
   */
  async signIn(): Promise<void> {
    const server = await this.#serverOf();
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
        redirect: this.redirect,
        binding: this.#binding(server),
      },
    });
    const address = new URL(server.authorization);
    address.search = new URLSearchParams({
      response_type: "code",
      client_id: server.clientId,
      redirect_uri: this.redirect,
      scope: server.oidc ? `${server.scope} openid` : server.scope,
      state,
      code_challenge: challenge,
      code_challenge_method: "S256",
      resource: this.broker,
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
      const { incomplete, logout, ...kept } = this.#kept();
      if (logout) {
        this.#keep(kept);
        const state = answer.getAll("state");
        clearAnswer(here, ["state"]);
        if (
          state.length !== 1 ||
          state[0] !== logout.state ||
          here.href !== logout.redirect ||
          here.href !== this.redirect
        )
          throw new TunnelError(
            "sign-out incomplete",
            "the logout return does not match this tab's request",
          );
      }
      if (incomplete !== undefined) {
        this.#keep(kept);
        throw new TunnelError("sign-out incomplete", incomplete);
      }
      return this.signedIn;
    }
    const code = answer.get("code");
    const state = answer.get("state");
    const error = answer.get("error");
    const description = answer.get("error_description") ?? undefined;
    const issuer = answer.get("iss");
    const repeated = ANSWER.some((name) => answer.getAll(name).length > 1);
    clearAnswer(here, ANSWER);
    const kept = this.#kept();
    const pending = kept.pending;
    delete kept.pending;
    this.#keep(kept);
    if (
      repeated ||
      pending === undefined ||
      state === null ||
      pending.state !== state ||
      here.href !== pending.redirect ||
      this.redirect !== pending.redirect
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the answer is of no sign-in that this tab asked for",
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
      pending.binding !== this.#binding(server) ||
      (server.oidc ? issuer !== server.issuer : issuer !== null)
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the callback or provider differs from the sign-in this tab started",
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
          subject: tokens.subject,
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
      (server.oidc || signedIn.binding !== undefined) &&
      signedIn.binding !== this.#binding(server)
    )
      throw new TunnelError(
        "sign-in needed",
        "the provider has changed since sign-in",
      );
    const tokens = await this.#token(
      signOuts,
      new URL(signedIn.tokenEndpoint),
      server,
      {
        grant_type: "refresh_token",
        refresh_token: signedIn.refreshToken,
        client_id: signedIn.clientId,
      },
      signedIn.subject,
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
   * Clears this tab, revokes its refresh token at the original endpoint (RFC 7009)
   * and navigates to the provider's sign-out page when available. The provider
   * can ask for confirmation before returning to the registered redirect. Without
   * an external provider's end-session endpoint its browser SSO session stays active.
   * A revocation failure raises `sign-out incomplete`, on return through
   * {@link PageSignIn.complete} if the browser navigates.
   */
  async signOut(): Promise<void> {
    const signedIn = this.#kept().signedIn;
    this.#signOuts += 1;
    this.#renewing = undefined;
    this.#held = undefined;
    this.#keep({});
    const reasons: string[] = [];
    if (signedIn !== undefined) {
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
    let page: URL | undefined;
    try {
      page = await this.#signOutPage(signedIn);
    } catch (error) {
      reasons.push(
        `the browser's sign-in may still hold: ${(error as Error).message}`,
      );
      throw new TunnelError("sign-out incomplete", reasons.join("; "));
    }
    if (!page) {
      if (reasons.length)
        throw new TunnelError("sign-out incomplete", reasons.join("; "));
      return;
    }
    if (reasons.length > 0)
      this.#keep({ ...this.#kept(), incomplete: reasons.join("; ") });
    location.assign(page.href);
  }

  /**
   * The user pool's sign-out page, which sends the browser back to the page: that of
   * the user pool the tab signed in at, when it signed in at one.
   */
  async #signOutPage(signedIn: Kept["signedIn"]): Promise<URL | undefined> {
    const server = await this.#serverOf();
    if (
      signedIn &&
      (signedIn.tokenEndpoint !== server.token.href ||
        ((server.oidc || signedIn.binding !== undefined) &&
          signedIn.binding !== this.#binding(server)))
    ) {
      throw new Error("the broker's sign-in is another one now");
    }
    if (server.oidc) {
      if (!signedIn || !server.logout) return undefined;
      const page = new URL(server.logout);
      const state = base64url(random(16));
      page.search = new URLSearchParams({
        client_id: server.clientId,
        post_logout_redirect_uri: this.redirect,
        state,
      }).toString();
      this.#keep({ logout: { state, redirect: this.redirect } });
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
    expectedSubject?: string,
  ): Promise<{
    accessToken: string;
    refreshToken: string | undefined;
    subject?: string;
  }> {
    const asked = Date.now();
    let answer: Response;
    let body: Record<string, unknown>;
    try {
      answer = await fetch(endpoint, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams(form),
        redirect: "error",
        credentials: "omit",
        referrerPolicy: "no-referrer",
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
      (typeof body.scope === "string" && !scopes.includes(server.scope))
    ) {
      throw new TunnelError(
        "sign-in needed",
        `${endpoint} gave no access token that the broker takes`,
      );
    }
    const checked = server.oidc
      ? await checkOidcToken(
          server.oidc,
          token,
          this.broker,
          server.clientId,
          server.scope,
        )
      : undefined;
    if (
      checked &&
      ((form.grant_type === "refresh_token" &&
        checked.subject !== expectedSubject) ||
        (form.grant_type === "authorization_code" &&
          (typeof body.refresh_token !== "string" || !body.refresh_token)))
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the sign-in has no refresh token or the renewed subject has changed",
      );
    }
    if (signOuts !== this.#signOuts) {
      throw new TunnelError("sign-in needed", "the tab signed out meanwhile");
    }
    const lasts = (Number(body.expires_in) || 0) * 1000;
    this.#held = {
      token,
      renew: Math.min(asked + lasts, checked?.expires ?? Infinity) - EARLY,
    };
    const refresh = body.refresh_token;
    return {
      accessToken: token,
      subject: checked?.subject,
      refreshToken: typeof refresh === "string" ? refresh : undefined,
    };
  }

  #binding(server: Server): string {
    // Public settings only. A verifier or refresh token belongs to this transaction
    // even when the tab reloads and discovers a different provider at the broker.
    return JSON.stringify([
      this.broker,
      this.redirect,
      server.issuer,
      server.clientId,
      server.scope,
      server.authorization,
      server.token,
      server.revocation,
      server.logout,
      server.oidc,
    ]);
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
      kept.logout === undefined &&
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
    client_id?: unknown;
    scope?: unknown;
    authorization_server?: Record<string, unknown>;
    oidc?: unknown;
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
  for (const [name, value] of [
    ["client_id", client_id],
    ["scope", scope],
  ] as const) {
    if (typeof value !== "string" || !/^\S+$/.test(value)) {
      throw wrong(`${name} is not one word`);
    }
  }
  if ("oidc" in document) {
    if ("authorization_server" in document)
      throw wrong("ambiguous authorization provider");
    return {
      clientId: client_id as string,
      scope: scope as string,
      ...(await discoverOidc(broker, document.oidc)),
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
        (isThisMachine(broker) && isThisMachine(url)));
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
    issuer: address("issuer").href,
    clientId: client_id as string,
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

/** Remove protocol parameters without re-encoding any registered query string. */
function clearAnswer(here: URL, names: string[]) {
  here.search = here.search
    .slice(1)
    .split("&")
    .filter((part) => {
      const name = new URLSearchParams(part).keys().next().value;
      return name !== undefined && !names.includes(name);
    })
    .join("&");
  history.replaceState(history.state, "", here.href);
}

function random(length: number): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(length));
}

function base64url(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}
