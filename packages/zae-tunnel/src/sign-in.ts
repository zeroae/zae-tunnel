// Our own sign-in for a page: OAuth's authorization code grant with PKCE (RFC 7636) and
// an ordinary redirect, at the user pool that the broker's metadata document names
// (crates/zae-tunnel-client/src/sign_in/server.rs). It is optional: a page whose app
// signs its people in to the same user pool gives the client a token function of its own.

import { brokerUrl, isThisMachine } from "./broker.js";
import { TunnelError, words } from "./errors.js";

/** How long one request to the sign-in's server may take. */
const PATIENCE = 30_000;

/** How long before it expires an access token is renewed. */
const EARLY = 60_000;

/** The parameters that the sign-in's answer brings back on the page's address. */
const ANSWER = ["code", "state", "error", "error_description", "iss"];

/** What the broker's metadata document says of signing in. */
interface Server {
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
  pending?: { state: string; verifier: string; redirect: string };
  /** A sign-in that holds, with where its refresh token came from. */
  signedIn?: {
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
   * The address that the person is sent back to, which the deployment lists among its
   * `pageRedirects` exactly.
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
 * The token is asked for the broker alone (RFC 8707's `resource`), and one that names
 * another audience or none, or that is no access token of the document's client, is
 * refused with `sign-in needed`. Its refresh token is sent only where the sign-in got it.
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
      pending: { state, verifier, redirect: this.redirect },
    });
    const address = new URL(server.authorization);
    address.search = new URLSearchParams({
      response_type: "code",
      client_id: server.clientId,
      redirect_uri: this.redirect,
      scope: server.scope,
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
      const { incomplete, ...kept } = this.#kept();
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
    for (const name of ANSWER) answer.delete(name);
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
    if (error !== null || code === null) {
      throw new TunnelError(
        "sign-in needed",
        words(error ?? "no code", description),
      );
    }
    const signOuts = this.#signOuts;
    const server = await this.#serverOf();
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
    const tokens = await this.#token(
      signOuts,
      new URL(signedIn.tokenEndpoint),
      server,
      {
        grant_type: "refresh_token",
        refresh_token: signedIn.refreshToken,
        client_id: signedIn.clientId,
      },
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
   * Signs out on this tab: forgets the tokens, revokes the refresh token where it came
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
    let page: URL;
    try {
      page = await this.#signOutPage(signedIn?.tokenEndpoint);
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
  async #signOutPage(signedInAt: string | undefined): Promise<URL> {
    const server = await this.#serverOf();
    if (signedInAt !== undefined && signedInAt !== server.token.href) {
      throw new Error("the broker's sign-in is another one now");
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
  ): Promise<{ accessToken: string; refreshToken: string | undefined }> {
    const asked = Date.now();
    let answer: Response;
    let body: Record<string, unknown>;
    try {
      answer = await fetch(endpoint, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams(form),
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
    const wrong = wrongClaims(token, server.clientId, this.broker);
    if (wrong !== undefined) {
      throw new TunnelError("sign-in needed", `the access token ${wrong}`);
    }
    if (signOuts !== this.#signOuts) {
      throw new TunnelError("sign-in needed", "the tab signed out meanwhile");
    }
    const lasts = (Number(body.expires_in) || 0) * 1000;
    this.#held = { token, renew: asked + lasts - EARLY };
    const refresh = body.refresh_token;
    return {
      accessToken: token,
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
 * Why the broker would not take an access token, by its claims, or `undefined` when it
 * would: one for our client, as an access token, that names this broker as its audience
 * (ADR 0005), as the Rust client checks (crates/zae-tunnel-client/src/sign_in/server.rs).
 * It does not check the user pool's signature on the token: the broker does.
 */
function wrongClaims(
  token: string,
  clientId: string,
  broker: string,
): string | undefined {
  let claims: Record<string, unknown>;
  try {
    const payload = token.split(".")[1] ?? "";
    const base64 = payload.replace(/-/g, "+").replace(/_/g, "/");
    const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
    claims = JSON.parse(
      new TextDecoder("utf-8", { fatal: true }).decode(bytes),
    );
  } catch {
    return "cannot be read";
  }
  if (typeof claims !== "object" || claims === null) return "cannot be read";
  const { aud, token_use, client_id } = claims;
  if (token_use !== "access") return "is not an access token";
  if (client_id !== clientId) return "is another client's";
  if (aud === undefined || aud === null) return "names no audience";
  // The one broker, alone or as a list of one: a list that also names another
  // audience names no one broker.
  const names = Array.isArray(aud)
    ? aud.length === 1 && aud[0] === broker
    : aud === broker;
  if (!names) return `names another audience than ${broker}`;
  return undefined;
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
  };
  try {
    const answer = await fetch(url, { signal: AbortSignal.timeout(PATIENCE) });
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

function base64url(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}
