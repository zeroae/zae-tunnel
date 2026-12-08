// Browser sign-in uses the authorization code grant with PKCE. Each broker publishes
// its provider at the same discovery address as the native CLI (sign_in/server.rs).

import { brokerUrl, pageTokenBrokers } from "./broker.js";
import { ENTRA_REPLY, entraRedirect, entraScopes } from "./entra-page.js";
import { TunnelError, words } from "./errors.js";
import { githubState } from "./github-page.js";
import { readServer, type Server, verifiedIdentity } from "./page-provider.js";
import { base64url } from "./page-token.js";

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
    provider?: Server["provider"]["kind"];
    issuer?: string;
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
 * The request names this broker using an OAuth resource or an Entra delegated permission.
 * Its refresh token is sent only to the authorization server that issued it.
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
      redirect.searchParams.has(ENTRA_REPLY) ||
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
    pageTokenBrokers.set(this.accessToken, this.broker);
  }

  /** Whether the tab holds a sign-in. */
  get signedIn(): boolean {
    return this.#held !== undefined || this.#kept().signedIn !== undefined;
  }

  /**
   * Sends the person to the broker’s configured sign-in page, which directs
   * them back to {@link PageSignIn.redirect}, where {@link PageSignIn.complete} takes
   * the answer.
   */
  async signIn(): Promise<void> {
    const server = await readServer(new URL(this.broker));
    const verifier = base64url(random(32));
    const nonce = base64url(random(16));
    const state =
      server.provider.kind === "github"
        ? githubState(this.broker, nonce)
        : nonce;
    const redirect = this.#redirect(server);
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
      pending: { state, verifier, redirect, binding: this.#binding(server) },
    });
    const address = new URL(server.authorization);
    address.search = new URLSearchParams({
      response_type: "code",
      client_id: server.clientId,
      redirect_uri: redirect,
      scope: server.scope,
      state,
      code_challenge: challenge,
      code_challenge_method: "S256",
    }).toString();
    if (server.provider.kind === "entra") {
      address.searchParams.set("scope", entraScopes(server.provider.settings));
      address.searchParams.set("response_mode", "query");
      address.searchParams.set("prompt", "select_account");
    } else {
      address.searchParams.set("resource", this.broker);
      if (server.provider.kind === "oidc")
        address.searchParams.set("scope", `${server.scope} openid`);
    }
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
      if (answer.has(ENTRA_REPLY)) clearAnswer(here, [ENTRA_REPLY]);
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
    const receivedAt = here.href;
    if (here.searchParams.has(ENTRA_REPLY)) clearAnswer(here, [ENTRA_REPLY]);
    const kept = this.#kept();
    const pending = kept.pending;
    delete kept.pending;
    this.#keep(kept);
    if (
      repeated ||
      pending === undefined ||
      state === null ||
      pending.state !== state ||
      receivedAt !== pending.redirect ||
      (code !== null && error !== null)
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
    const server = await readServer(new URL(this.broker));
    const requiresIssuer =
      server.provider.kind === "oidc" || server.provider.kind === "github";
    if (
      pending.binding !== this.#binding(server) ||
      pending.redirect !== this.#redirect(server) ||
      ((requiresIssuer || issuer !== null) && issuer !== server.issuer)
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the answer belongs to another authorization server or page",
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
          provider: server.provider.kind,
          issuer: server.issuer,
          subject: tokens.subject,
          refreshToken: tokens.refreshToken,
          tokenEndpoint: server.token.href,
          revocationEndpoint: server.revocation?.href,
          clientId: server.clientId,
        },
      });
    } else {
      // A memory-only sign-in replaces any previous account saved in this tab.
      this.#keep({});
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
    const server = await readServer(new URL(this.broker));
    if (
      (server.provider.kind !== "cognito" || signedIn.binding !== undefined) &&
      (signedIn.binding !== this.#binding(server) ||
        signedIn.tokenEndpoint !== server.token.href ||
        signedIn.clientId !== server.clientId)
    )
      throw new TunnelError(
        "sign-in needed",
        server.provider.kind === "oidc"
          ? "the OpenID provider has changed since sign-in"
          : "the broker’s sign-in has changed",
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
   * Clears this tab’s credentials, revokes the refresh token when supported and
   * sends the browser to the provider’s logout endpoint when available.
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
    let page: URL | undefined;
    try {
      const server = await readServer(new URL(this.broker));
      if (
        signedIn &&
        server.provider.kind !== "entra" &&
        ((signedIn.provider === server.provider.kind &&
          signedIn.issuer === server.issuer) ||
          (signedIn.provider === undefined &&
            server.provider.kind === "cognito"))
      ) {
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
      if (
        signedIn &&
        (server.provider.kind !== "cognito" ||
          signedIn.binding !== undefined) &&
        (signedIn.binding !== this.#binding(server) ||
          signedIn.tokenEndpoint !== server.token.href ||
          signedIn.revocationEndpoint !== server.revocation?.href ||
          signedIn.clientId !== server.clientId)
      ) {
        throw new Error("the broker's sign-in is another one now");
      }
      if (signedIn && signedIn.tokenEndpoint !== server.token.href) {
        throw new Error("the broker's sign-in is another one now");
      }
      page = this.#signOutPage(server, signedIn);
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
  #signOutPage(server: Server, signedIn: Kept["signedIn"]): URL | undefined {
    if (server.provider.kind === "entra") {
      const page = new URL(server.provider.settings.logout);
      page.searchParams.set("post_logout_redirect_uri", this.#redirect(server));
      page.searchParams.set("client_id", server.clientId);
      return page;
    }
    if (server.provider.kind === "oidc") {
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
        body: new URLSearchParams(
          server.provider.kind === "entra"
            ? { ...form, scope: entraScopes(server.provider.settings) }
            : form,
        ),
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
      if (
        server.provider.kind === "entra" &&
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
        !(
          server.provider.kind === "entra" &&
          scopes.includes(server.provider.settings.permission)
        ))
    ) {
      throw new TunnelError(
        "sign-in needed",
        `${endpoint} gave no access token that the broker takes`,
      );
    }
    const checked = await verifiedIdentity(server, token, this.broker);
    if (
      checked &&
      form.grant_type === "refresh_token" &&
      checked.subject !== expectedSubject
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the renewed token belongs to another person",
      );
    }
    if (
      checked &&
      form.grant_type === "authorization_code" &&
      (typeof body.refresh_token !== "string" || !body.refresh_token)
    ) {
      throw new TunnelError(
        "sign-in needed",
        "the sign-in has no refresh token",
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

  #redirect(server: Server): string {
    return server.provider.kind === "entra"
      ? entraRedirect(server.provider.settings, this.redirect)
      : this.redirect;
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
      server.provider,
    ]);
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
