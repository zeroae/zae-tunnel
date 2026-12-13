// A page's sign-in (spec #360, decisions 46 to 52): OAuth's authorization code grant
// with PKCE and an ordinary redirect, at the one issuer that the broker's discovery
// document names, found from the broker's host alone. It is optional: a page whose app
// signs its people in at the same issuer gives the client a token function of its own.
//
// The OAuth calls are the official MCP TypeScript SDK's lower-level operations
// (mcp-oauth.ts): the discovery of both documents, the authorization request with its
// PKCE challenge, the exchange of the code with RFC 9207's check of `iss`, and the
// renewal. Its `auth()` is not called, since its defaults are not ours: it takes the
// first of several issuers, would register a client where the issuer offers it, reads
// no 0.1.x broker, never reads the token, and starts a new sign-in when a renewal fails
// (crates/zae-tunnel-issuer/PROTOTYPE.md at 59d1574, "An MCP client's own sign-in code").
// What decides which broker, issuer, client and token are taken is ours, here, as the
// command line has it (decision 47): one issuer or nothing, the token's `aud` and `iss`,
// a sign-in kept for one broker, the old path, no registration, and a renewal that can
// be tried again. The SDK has no revocation, so that stays ours too.

import { brokerUrl, isThisMachine } from "./broker.js";
import { TunnelError, words } from "./errors.js";
import {
  discoverAuthorizationServerMetadata,
  discoverOAuthProtectedResourceMetadata,
  exchangeAuthorization,
  IssuerMismatchError,
  OAuthError,
  refreshAuthorization,
  startAuthorization,
} from "./mcp-oauth.js";

/** How long one request to the broker or the issuer may take. */
const PATIENCE = 30_000;

/** How long before it expires an access token is renewed. */
const EARLY = 60_000;

/** The parameters that the sign-in's answer brings back on the page's address. */
const ANSWER = ["code", "state", "error", "error_description", "iss"];

/** What a sign-in says when the broker names another issuer or client than it had. */
const ANOTHER = "the broker's sign-in is another one now";

/** The issuer's metadata, as the SDK reads it. */
type Metadata = NonNullable<
  Awaited<ReturnType<typeof discoverAuthorizationServerMetadata>>
>;

/** What the broker and its issuer say of signing in. */
interface Server {
  /** The one issuer the broker names. */
  issuer: string;
  /** The issuer's metadata, as the SDK reads it, from the issuer itself. */
  metadata: Metadata;
  clientId: string;
  /** The scopes to ask for, as one parameter: every one the broker lists. */
  scope: string | undefined;
  token: URL;
  revocation: URL | undefined;
  /** Where the browser's sign-in at the issuer ends, where the issuer has one. */
  endSession: URL | undefined;
  /** Whether the broker lists addresses that a sign-out may come back to. */
  comesBack: boolean;
  /** The broker's addresses. */
  addresses: string[];
}

/** What a tab keeps of its sign-in, across the redirect and a reload. */
interface Kept {
  /**
   * A sign-in under way: what its answer must carry, its verifier, and the issuer and
   * client it was asked at and as.
   */
  pending?: {
    state: string;
    verifier: string;
    redirect: string;
    issuer: string;
    clientId: string;
  };
  /**
   * A sign-in that holds, at an issuer, with where its refresh token came from. One
   * that names no issuer is of 0.1.x, and is no sign-in (spec #360, decision 52).
   */
  signedIn?: {
    refreshToken: string;
    tokenEndpoint: string;
    revocationEndpoint?: string;
    clientId: string;
    issuer: string;
    addresses: string[];
  };
  /**
   * What a sign-out could not do before it sent the page to the issuer's sign-out
   * page, said when the page comes back.
   */
  incomplete?: string;
}

/** How a page signs in. */
export interface PageSignInOptions {
  /**
   * The address that the person is sent back to: one the issuer takes for the page's
   * client exactly. At the deployment's own user pool, one of its `pageRedirects`; for
   * a page with a client ID metadata document, one of its `redirect_uris`.
   *
   * @default the page's address, with no query and no fragment
   */
  redirect?: string;
  /**
   * The `https` URL of the page's own client ID metadata document, which is the page's
   * client id at an issuer that takes such documents, where the broker's document names
   * no client of its own. The document is published beside the page, and lists
   * {@link PageSignInOptions.redirect} among its `redirect_uris` exactly.
   */
  clientDocument?: string;
  /**
   * Where the tab keeps the sign-in under way and its refresh token.
   *
   * @default the tab's `sessionStorage`, which the tab alone reads and which ends with it
   */
  storage?: Storage;
}

/**
 * A person's sign-in to a broker, in a page: the authorization code grant with PKCE and
 * an ordinary redirect, at the issuer that the broker names, so that the page never
 * handles the person's password. Its {@link PageSignIn.accessToken} is the function that
 * a {@link Client} takes:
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
 * another audience or none, or another issuer, is refused with `sign-in needed`. Its
 * refresh token is sent only to the issuer that gave it, as the client it was given to.
 *
 * A page that lets its person choose the broker, rather than naming its own, gives each
 * broker a redirect address of its own: where two share one, a broker that somebody
 * else runs can have the person sign in at a real issuer and take the code that it
 * sends back (OAuth's mix-up, RFC 9700, section 4.4).
 */
export class PageSignIn {
  /** The broker's URL. */
  readonly broker: string;
  /** Where the person comes back to. */
  readonly redirect: string;
  #clientDocument: string | undefined;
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
    this.#clientDocument = options.clientDocument;
    if (this.#clientDocument !== undefined) {
      const url = safeUrl(new URL(this.broker), this.#clientDocument);
      if (url === undefined || url.hash !== "") {
        throw new TunnelError(
          "sign-in needed",
          `${JSON.stringify(this.#clientDocument)} is not the https URL of a client ID metadata document`,
        );
      }
    }
    this.#storage = options.storage ?? sessionStorage;
    this.#key = `zae-tunnel sign-in ${this.broker}`;
  }

  /** Whether the tab holds a sign-in. */
  get signedIn(): boolean {
    return this.#held !== undefined || this.#kept().signedIn !== undefined;
  }

  /**
   * Sends the person to sign in: the page goes to the issuer's sign-in, which sends
   * them back to {@link PageSignIn.redirect}, where {@link PageSignIn.complete} takes
   * the answer. A broker or an issuer that cannot be signed in at safely is refused
   * before the page goes anywhere.
   */
  async signIn(): Promise<void> {
    const server = await this.#serverOf();
    const state = base64url(random(16));
    let started: Awaited<ReturnType<typeof startAuthorization>>;
    try {
      started = await startAuthorization(server.issuer, {
        metadata: server.metadata,
        clientInformation: { client_id: server.clientId },
        redirectUrl: this.redirect,
        scope: server.scope,
        state,
        // The broker's address as it is written, with no slash added.
        resource: this.broker,
      });
    } catch (error) {
      throw new TunnelError(
        "broker unreachable",
        `${server.issuer}: ${words((error as Error).message)}`,
      );
    }
    const { incomplete: _, ...kept } = this.#kept();
    this.#keep({
      ...kept,
      pending: {
        state,
        verifier: started.codeVerifier,
        redirect: this.redirect,
        issuer: server.issuer,
        clientId: server.clientId,
      },
    });
    location.assign(started.authorizationUrl.href);
  }

  /**
   * Takes the sign-in's answer on the page that the person came back to, and takes it
   * off the page's address. Whether the tab holds a sign-in now: where the address
   * carries no answer, whether it did already.
   *
   * An answer that this tab's own sign-in did not ask for is refused, as is one of
   * another issuer and a refusal of the sign-in, with `sign-in needed`. On the page that
   * a sign-out came back to, what it could not do fails once with `sign-out incomplete`.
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
    const iss = answer.get("iss");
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
    // The code is exchanged at the issuer and as the client it was asked at and as.
    if (
      pending.issuer !== server.issuer ||
      pending.clientId !== server.clientId
    ) {
      throw new TunnelError("sign-in needed", ANOTHER);
    }
    let tokens: Tokens;
    try {
      // RFC 9207: the SDK takes an answer's `iss` only where it is the issuer's, and an
      // answer with none only from an issuer whose metadata does not say it sends one.
      tokens = await exchangeAuthorization(server.issuer, {
        metadata: server.metadata,
        clientInformation: { client_id: server.clientId },
        authorizationCode: code,
        iss: iss ?? undefined,
        codeVerifier: pending.verifier,
        redirectUri: pending.redirect,
        resource: this.broker,
        fetchFn: fetchFollowingNoRedirect(),
      });
    } catch (error) {
      if (error instanceof IssuerMismatchError) {
        throw new TunnelError(
          "sign-in needed",
          iss === null
            ? `the answer does not say that it is of ${server.issuer}, which says that it would`
            : `the answer is of another issuer than ${server.issuer}`,
        );
      }
      throw tokenEndpointError(error, server, false);
    }
    const refreshToken = this.#accept(signOuts, server, tokens);
    if (refreshToken !== undefined) {
      this.#keep({
        signedIn: {
          refreshToken,
          tokenEndpoint: server.token.href,
          ...(server.revocation && {
            revocationEndpoint: server.revocation.href,
          }),
          clientId: server.clientId,
          issuer: server.issuer,
          addresses: server.addresses,
        },
      });
    }
    return true;
  }

  /**
   * A current access token: the one held, or a renewed one when that is about to
   * expire. Nobody is asked anything; with no sign-in it fails with `sign-in needed`.
   * A renewal first reads what the broker and its issuer say again, and fails with
   * `sign-in needed`, sending nothing, where the issuer or the client is another one
   * than the sign-in was made with. A renewal that could not read them, or that the
   * issuer could not answer, fails with `broker unreachable` and keeps the sign-in, so
   * that it can be tried again; only one the issuer refuses as `invalid_grant` ends the
   * sign-in, with `sign-in needed`.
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
    // With no sign-in, nothing is read.
    this.#signInToRenew();
    // Read anew, since a page that stays open may have read it long ago. A read that
    // fails leaves what the page had read.
    const server = await readServer(new URL(this.broker), this.#clientDocument);
    this.#server = Promise.resolve(server);
    // Taken after that read: a sign-out meanwhile has forgotten it, and nothing is sent.
    const signedIn = this.#signInToRenew();
    // The client id is worked out again, and is the one the refresh token was given to,
    // at the issuer that gave it, or nothing is sent.
    if (
      signedIn.issuer !== server.issuer ||
      signedIn.clientId !== server.clientId
    ) {
      throw new TunnelError("sign-in needed", ANOTHER);
    }
    let tokens: Tokens;
    try {
      tokens = await refreshAuthorization(server.issuer, {
        metadata: server.metadata,
        clientInformation: { client_id: signedIn.clientId },
        refreshToken: signedIn.refreshToken,
        resource: this.broker,
        fetchFn: fetchFollowingNoRedirect(),
      });
    } catch (error) {
      const refused = tokenEndpointError(error, server, true);
      // The page uses signedIn to offer sign-in again. Forget both tokens together
      // unless the tab has a newer sign-in.
      if (
        refused.name === "sign-in needed" &&
        this.#kept().signedIn?.refreshToken === signedIn.refreshToken
      ) {
        const { signedIn: _, ...rest } = this.#kept();
        this.#held = undefined;
        this.#keep(rest);
      }
      throw refused;
    }
    const refreshToken = this.#accept(signOuts, server, tokens);
    if (refreshToken !== undefined && refreshToken !== signedIn.refreshToken) {
      this.#keep({
        ...this.#kept(),
        signedIn: { ...signedIn, refreshToken },
      });
    }
    return tokens.access_token;
  }

  /** The sign-in that the tab keeps now, to renew from, or `sign-in needed`. */
  #signInToRenew(): NonNullable<Kept["signedIn"]> {
    const signedIn = this.#kept().signedIn;
    if (signedIn === undefined) {
      this.#held = undefined;
      throw new TunnelError(
        "sign-in needed",
        "nobody is signed in on this tab",
      );
    }
    return signedIn;
  }

  /**
   * Signs out on this tab: forgets the tokens, revokes the refresh token at the issuer
   * where its metadata lists a `revocation_endpoint` (RFC 7009), and, where the broker
   * lists addresses that a sign-out may come back to, ends the issuer's own sign-in in
   * the browser, so that the next sign-in there asks the person again: the page goes to
   * the issuer's `end_session_endpoint`, which sends it back to
   * {@link PageSignIn.redirect}. The person's sign-ins in other browsers hold.
   *
   * The tokens are forgotten first, whatever becomes of the rest. A refresh token that
   * could not be revoked, as where the page's origin may not call the issuer, and a
   * sign-in in the browser that could not be ended, fail with `sign-out incomplete`,
   * which says what was left: at once where the page stays, and from
   * {@link PageSignIn.complete} when the page comes back from the issuer.
   */
  async signOut(): Promise<void> {
    const signedIn = this.#kept().signedIn;
    this.#signOuts += 1;
    this.#renewing = undefined;
    this.#held = undefined;
    this.#keep({});
    const reasons: string[] = [];
    if (signedIn?.revocationEndpoint !== undefined) {
      const notRevoked = await revoke(
        signedIn.revocationEndpoint,
        signedIn.refreshToken,
        signedIn.clientId,
      );
      if (notRevoked !== undefined) reasons.push(notRevoked);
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
    if (page === undefined) {
      if (reasons.length > 0) {
        throw new TunnelError("sign-out incomplete", reasons.join("; "));
      }
      return;
    }
    if (reasons.length > 0) this.#keep({ incomplete: reasons.join("; ") });
    location.assign(page.href);
  }

  /**
   * The issuer's sign-out page, which sends the browser back to the page, where the
   * broker lists addresses to come back to, or nothing where it lists none: that of the
   * issuer the tab signed in at, as the client it signed in as, when it signed in (spec
   * #360, decision 10).
   */
  async #signOutPage(signedIn: Kept["signedIn"]): Promise<URL | undefined> {
    const server = await this.#serverOf();
    if (!server.comesBack) return undefined;
    if (
      signedIn !== undefined &&
      (signedIn.issuer !== server.issuer ||
        signedIn.clientId !== server.clientId)
    ) {
      throw new Error(ANOTHER);
    }
    if (server.endSession === undefined) {
      throw new Error(`${server.issuer} names no end_session_endpoint`);
    }
    const page = new URL(server.endSession);
    for (const [name, value] of [
      ["client_id", server.clientId],
      ["state", base64url(random(16))],
      // OpenID's name, and Cognito's own (docs/research/2026-12-05-ending-a-cognito-browser-session.md).
      ["post_logout_redirect_uri", this.redirect],
      ["logout_uri", this.redirect],
    ]) {
      page.searchParams.set(name, value);
    }
    return page;
  }

  /**
   * Takes an access token that the issuer gave, and holds it, unless the tab signed out
   * since `signOuts` were counted: the token's refresh token, if it came with one.
   */
  #accept(
    signOuts: number,
    server: Server,
    tokens: Tokens,
  ): string | undefined {
    const asked = Date.now();
    if (tokens.token_type.toLowerCase() !== "bearer") {
      throw new TunnelError(
        "sign-in needed",
        `${server.token} gave no access token that the broker takes`,
      );
    }
    const token = tokens.access_token;
    const claims = claimsOf(token);
    const wrong =
      claims === undefined
        ? "cannot be read"
        : (wrongAudience(claims.aud, this.broker) ??
          (claims.iss === server.issuer
            ? undefined
            : `is of another issuer than ${server.issuer}`));
    if (wrong !== undefined) {
      throw new TunnelError("sign-in needed", `the access token ${wrong}`);
    }
    if (signOuts !== this.#signOuts) {
      throw new TunnelError("sign-in needed", "the tab signed out meanwhile");
    }
    // The answer's `expires_in`, and the token's `exp` where it has none.
    const exp = Number(claims?.exp);
    const lasts =
      tokens.expires_in !== undefined
        ? tokens.expires_in * 1000
        : Number.isFinite(exp)
          ? exp * 1000 - asked
          : 0;
    this.#held = { token, renew: asked + lasts - EARLY };
    return tokens.refresh_token;
  }

  #serverOf(): Promise<Server> {
    this.#server ??= readServer(new URL(this.broker), this.#clientDocument);
    // One that could not be read is asked for again next time.
    this.#server.catch(() => {
      this.#server = undefined;
    });
    return this.#server;
  }

  #kept(): Kept {
    let kept: Kept;
    try {
      kept = JSON.parse(this.#storage.getItem(this.#key) ?? "{}") as Kept;
    } catch {
      return {};
    }
    // A sign-in kept by 0.1.x names no issuer, and is none.
    if (typeof kept.signedIn?.issuer !== "string") delete kept.signedIn;
    if (
      typeof kept.pending?.issuer !== "string" ||
      typeof kept.pending.clientId !== "string"
    ) {
      delete kept.pending;
    }
    return kept;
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

/** What the issuer's token endpoint answers, as the SDK reads it. */
type Tokens = Awaited<ReturnType<typeof exchangeAuthorization>>;

/**
 * What a failed request to the token endpoint is (spec #360, decisions 9 and 55): a
 * refusal by the issuer is `sign-in needed`, in its words. At a renewal only
 * `invalid_grant` is a refusal, and anything else, such as a `503` or a `500`, is an
 * issuer that could not answer, `broker unreachable`, which leaves the sign-in to be
 * tried again.
 */
function tokenEndpointError(
  error: unknown,
  server: Server,
  renewal: boolean,
): TunnelError {
  if (error instanceof TunnelError) return error;
  // The SDK's message is the issuer's `error_description`, or its `error` where it has
  // none.
  const said = (error: OAuthError) =>
    words(
      error.code,
      error.message && error.message !== error.code ? error.message : undefined,
    );
  if (
    error instanceof OAuthError &&
    (!renewal || error.code === "invalid_grant")
  ) {
    return new TunnelError("sign-in needed", said(error));
  }
  const why =
    error instanceof OAuthError ? said(error) : words((error as Error).message);
  return new TunnelError(
    "broker unreachable",
    `${server.issuer} could not be asked at ${server.token}: ${why}`,
  );
}

/** The claims of an access token, unverified, or nothing when it cannot be read. */
function claimsOf(token: string): Record<string, unknown> | undefined {
  let claims: unknown;
  try {
    const payload = token.split(".")[1] ?? "";
    const base64 = payload.replace(/-/g, "+").replace(/_/g, "/");
    const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
    claims = JSON.parse(
      new TextDecoder("utf-8", { fatal: true }).decode(bytes),
    );
  } catch {
    return undefined;
  }
  return isObject(claims) ? claims : undefined;
}

/**
 * Why a token's `aud` is not this broker's, or `undefined` when it is: the broker's
 * address and nothing else, a string or a list of that one string (spec #360,
 * decision 4). Neither the token's client nor its `token_use` is asked (decision 5),
 * and its signature is checked by the broker's side, not here.
 */
function wrongAudience(aud: unknown, broker: string): string | undefined {
  if (aud === undefined || aud === null) return "names no audience";
  // The one broker, alone or as a list of one: a list that also names another
  // audience names no one broker.
  const names = Array.isArray(aud)
    ? aud.length === 1 && aud[0] === broker
    : aud === broker;
  if (!names) return `names another audience than ${broker}`;
  return undefined;
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** A URL that is `https`, or of this machine where the broker is. */
function safeUrl(broker: URL, text: unknown): URL | undefined {
  let url: URL;
  try {
    if (typeof text !== "string") return undefined;
    url = new URL(text);
  } catch {
    return undefined;
  }
  return url.protocol === "https:" ||
    (isThisMachine(broker) && isThisMachine(url))
    ? url
    : undefined;
}

/**
 * The `fetch` that the SDK is given: no credentials, nothing answered from the
 * browser's cache, so that what is read again is what is served now, a limit in time,
 * and no redirect followed, not even within one origin, which the SDK would follow
 * (spec #360, decision 49, point 2). `seen` is told the JSON of each answer of `200`.
 */
function fetchFollowingNoRedirect(seen?: (body: unknown) => void) {
  return async (url: string | URL, init?: RequestInit): Promise<Response> => {
    const answer = await fetch(url, {
      ...init,
      redirect: "manual",
      credentials: "omit",
      cache: "no-store",
      signal: AbortSignal.timeout(PATIENCE),
    });
    if (
      answer.type === "opaqueredirect" ||
      (answer.status >= 300 && answer.status < 400)
    ) {
      throw new Error(`${url} answered with a redirect, which is not followed`);
    }
    if (seen !== undefined && answer.status === 200) {
      seen(
        await answer
          .clone()
          .json()
          .catch(() => undefined),
      );
    }
    return answer;
  };
}

/** What a broker's document says of signing in, before the issuer is asked. */
interface BrokerSays {
  issuer: string;
  clientId: string | undefined;
  scopes: string[];
  addresses: string[];
  comesBack: boolean;
}

/**
 * Reads what the broker and its issuer say of signing in, as every client of ours does
 * (spec #360, decisions 49 and 50): RFC 9728's document, or a 0.1.x broker's own; then
 * the issuer's metadata, from the issuer itself; then the client id.
 */
async function readServer(
  broker: URL,
  clientDocument: string | undefined,
): Promise<Server> {
  const named = (await readResource(broker)) ?? (await readOld(broker));
  const { issuer } = named;

  // 3. The issuer's metadata, in MCP's order, and only a document of the issuer named.
  let raw: unknown;
  let metadata: Metadata | undefined;
  try {
    metadata = await discoverAuthorizationServerMetadata(issuer, {
      fetchFn: fetchFollowingNoRedirect((body) => {
        raw = body;
      }),
    });
  } catch (error) {
    throw new TunnelError(
      "broker unreachable",
      `${issuer} has no metadata that can be read: ${words((error as Error).message)}`,
    );
  }
  // The SDK takes an `issuer` with no slash at the end for one named with it.
  if (metadata === undefined || metadata.issuer !== issuer || !isObject(raw)) {
    throw new TunnelError(
      "broker unreachable",
      `${issuer} has no metadata that names it`,
    );
  }
  const says = (why: string) =>
    new TunnelError("broker unreachable", `${issuer}'s metadata: ${why}`);
  const document = raw;
  // The SDK reads OpenID Connect's metadata by a schema that drops the members it does
  // not name, the revocation and the sign-out pages among them: those two are read
  // from the same document as it came.
  const address = (name: string, text: unknown): URL => {
    const url = safeUrl(broker, text);
    if (url === undefined) throw says(`${name} is not an https URL`);
    if (url.hash !== "") throw says(`${name} has a fragment`);
    return url;
  };
  address("authorization_endpoint", metadata.authorization_endpoint);
  const token = address("token_endpoint", metadata.token_endpoint);
  const optional = (name: string) =>
    document[name] == null ? undefined : address(name, document[name]);
  const revocation = optional("revocation_endpoint");
  const endSession = optional("end_session_endpoint");
  if (!metadata.response_types_supported.includes("code")) {
    throw says("response_types_supported has no code");
  }
  // 5. Only an issuer that says which challenges it takes, and not S256, is refused.
  const methods = metadata.code_challenge_methods_supported;
  if (methods !== undefined && !methods.includes("S256")) {
    throw says("code_challenge_methods_supported has no S256");
  }

  // 4. The client id: the operator's registration, or the page's own document where the
  // issuer takes one. The page never registers itself.
  let clientId: string;
  if (named.clientId !== undefined) {
    clientId = named.clientId;
  } else if (
    metadata.client_id_metadata_document_supported === true &&
    clientDocument !== undefined
  ) {
    clientId = clientDocument;
  } else {
    const lacks =
      clientDocument === undefined
        ? "the page gave no client ID metadata document"
        : `${issuer} does not say client_id_metadata_document_supported`;
    throw new TunnelError(
      "sign-in needed",
      `${broker.origin} names no client_id, and ${lacks}: either the broker's operator registers a client at the issuer and names it as zae_tunnel.client_id in ${broker.origin}/.well-known/oauth-protected-resource, or the page gives PageSignIn the URL of its client ID metadata document (clientDocument) and the issuer takes such documents`,
    );
  }
  return {
    issuer,
    metadata,
    clientId,
    scope: named.scopes.length > 0 ? named.scopes.join(" ") : undefined,
    token,
    revocation,
    endSession,
    comesBack: named.comesBack,
    addresses: named.addresses,
  };
}

/** A scope, as RFC 6749, section 3.3, writes one. */
const SCOPE = /^[\x21\x23-\x5b\x5d-\x7e]+$/;

/** The members of `zae_tunnel` that a page reads, checked. */
function zaeTunnelMembers(
  broker: URL,
  members: Record<string, unknown>,
  wrong: (why: string) => TunnelError,
): Pick<BrokerSays, "addresses" | "comesBack"> {
  const { addresses, post_logout_redirect_uris: returns } = members;
  if (
    addresses != null &&
    !(
      Array.isArray(addresses) &&
      addresses.every((address) => safeUrl(broker, address) !== undefined)
    )
  ) {
    throw wrong("addresses holds what is no https URL");
  }
  if (returns != null && !Array.isArray(returns)) {
    throw wrong("post_logout_redirect_uris is no list");
  }
  return {
    addresses: Array.isArray(addresses) ? addresses : [broker.origin],
    comesBack: Array.isArray(returns) && returns.length > 0,
  };
}

/**
 * Reads RFC 9728's document at the broker, by the SDK, and checks it (spec #360,
 * decision 49, points 1 and 2), or nothing where the broker serves none. An answer of
 * `200` with a JSON object that holds `resource` is the document; any other, and none at
 * all, as a page gets where the answer has no CORS headers, is a 0.1.x broker's.
 */
async function readResource(broker: URL): Promise<BrokerSays | undefined> {
  const url = `${broker.origin}/.well-known/oauth-protected-resource`;
  let shown: unknown;
  let document:
    | Awaited<ReturnType<typeof discoverOAuthProtectedResourceMetadata>>
    | undefined;
  try {
    document = await discoverOAuthProtectedResourceMetadata(
      broker.origin,
      undefined,
      fetchFollowingNoRedirect((body) => {
        shown = body;
      }),
    );
  } catch {}
  if (!(isObject(shown) && "resource" in shown)) return undefined;
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${url}: ${why}`);
  // A broker that serves the document is never read at the old path, so one that the
  // SDK could not read is wrong.
  if (document === undefined) {
    throw wrong("it is no protected resource's metadata that can be read");
  }
  if (document.resource !== broker.origin) {
    throw wrong(`resource is not ${broker.origin}`);
  }
  const servers = document.authorization_servers;
  if (!Array.isArray(servers) || servers.length !== 1) {
    throw wrong("authorization_servers does not hold exactly one issuer");
  }
  const issuer = servers[0] as string;
  const issuerUrl = safeUrl(broker, issuer);
  if (
    issuerUrl === undefined ||
    issuerUrl.search !== "" ||
    issuerUrl.hash !== ""
  ) {
    throw wrong("authorization_servers holds no https URL of an issuer");
  }
  const scopes = document.scopes_supported ?? [];
  if (!scopes.every((scope) => SCOPE.test(scope))) {
    throw wrong("scopes_supported holds what is no scope");
  }
  const members = isObject(document.zae_tunnel) ? document.zae_tunnel : {};
  const clientId = members.client_id;
  if (clientId != null && (typeof clientId !== "string" || clientId === "")) {
    throw wrong("zae_tunnel.client_id is no client id");
  }
  return {
    issuer,
    clientId: clientId ?? undefined,
    scopes,
    ...zaeTunnelMembers(broker, members, (why) => wrong(`zae_tunnel.${why}`)),
  };
}

/**
 * Reads a 0.1.x broker's own document, at `/.well-known/zae-tunnel` (spec #360,
 * decision 50): only the issuer, the client id, the scope, the addresses and the
 * addresses a sign-out comes back to. The endpoints are read from the issuer itself.
 */
async function readOld(broker: URL): Promise<BrokerSays> {
  const url = `${broker.origin}/.well-known/zae-tunnel`;
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${url}: ${why}`);
  let document: unknown;
  try {
    const answer = await fetchFollowingNoRedirect()(url);
    if (!answer.ok) throw new Error(`answered ${answer.status}`);
    document = await answer.json();
  } catch (error) {
    throw wrong(words((error as Error).message));
  }
  if (!isObject(document)) throw wrong("it is no JSON object");
  const { client_id, scope, authorization_server } = document;
  for (const [name, value] of [
    ["client_id", client_id],
    ["scope", scope],
  ] as const) {
    if (typeof value !== "string" || !/^\S+$/.test(value)) {
      throw wrong(`${name} is not one word`);
    }
  }
  const issuer = isObject(authorization_server)
    ? authorization_server.issuer
    : undefined;
  const issuerUrl = safeUrl(broker, issuer);
  if (
    issuerUrl === undefined ||
    issuerUrl.search !== "" ||
    issuerUrl.hash !== ""
  ) {
    throw wrong("authorization_server.issuer is no https URL of an issuer");
  }
  return {
    issuer: issuer as string,
    clientId: client_id as string,
    scopes: [scope as string],
    ...zaeTunnelMembers(broker, document, wrong),
  };
}

/**
 * Revokes a refresh token at the issuer (RFC 7009): why that failed, or nothing when it
 * did not. The SDK has no revocation of its own.
 */
async function revoke(
  endpoint: string,
  token: string,
  clientId: string,
): Promise<string | undefined> {
  let answer: Response;
  try {
    answer = await fetchFollowingNoRedirect()(endpoint, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ token, client_id: clientId }),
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
