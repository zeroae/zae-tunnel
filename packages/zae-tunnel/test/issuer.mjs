// A stand-in for an issuer outside the deployment, on this machine, as spec #360 has
// one (decisions 15 to 17): RFC 8414's metadata with `client_id_metadata_document_supported`
// and `iss` on the redirect, an authorization endpoint that signs the person in at once
// or refuses them as GitHub's admission would, and token and revocation endpoints that a
// page of any origin may call. It is the proof's own, from
// `packages/zae-tunnel/test/issuer.mjs` at 59d1574 (#352), with what this package's
// tests need of it added: OpenID Connect's metadata where a test puts it, a preflight,
// a registration endpoint that counts, and a token endpoint that can fail.
import { createHash } from "node:crypto";
import { createServer } from "node:http";

const base64url = (text) => Buffer.from(text).toString("base64url");

export class Issuer {
  /** The issuer: its origin, unless a test gives it a path too. */
  url = "";
  /** Members of its metadata in place of its own: one set to `undefined` is left out. */
  metadata = {};
  /** Where it serves its metadata: RFC 8414's place alone, unless a test says otherwise. */
  places = ["/.well-known/oauth-authorization-server"];
  /** Claims of its access tokens in place of their own. */
  claims = {};
  /** The `iss` its answer on the redirect carries: its own, another, or `null` for none. */
  answersAs = undefined;
  /** What it refuses the next person with, as its `error_description`. */
  refuses = null;
  /** The `expires_in` of its token endpoint's answers: `undefined` leaves it out. */
  lasts = 3600;
  /** What its token endpoint answers next, in place of what it should. */
  tokenRefusals = [];
  /** Whether it answers a request for its metadata with a redirect, within its origin. */
  redirects = false;
  /** Whether it answers each request with no CORS headers, as a page cannot read. */
  closed = false;
  /** What each request asked: the metadata's paths, and each endpoint's parameters. */
  read = [];
  authorized = [];
  tokenRequests = [];
  revoked = [];
  registered = [];
  /** The codes and refresh tokens it gave, with what was asked for them. */
  #codes = new Map();
  #refresh = new Map();
  #server;

  static async start() {
    const issuer = new Issuer();
    issuer.#server = createServer((request, response) =>
      issuer.#answer(request, response),
    );
    await new Promise((resolve) =>
      issuer.#server.listen(0, "127.0.0.1", resolve),
    );
    issuer.url = `http://127.0.0.1:${issuer.#server.address().port}`;
    return issuer;
  }

  async stop() {
    this.#server.closeAllConnections();
    await new Promise((resolve) => this.#server.close(resolve));
  }

  /** RFC 9728's document of a broker whose issuer this is. */
  resource = (broker) => ({
    resource: broker,
    authorization_servers: [this.url],
    scopes_supported: ["tunnels"],
    bearer_methods_supported: ["header"],
    zae_tunnel: { build: "the-build", addresses: [broker] },
  });

  /** An access token of its, for a broker, to a client. */
  accessToken(resource, clientId) {
    const claims = {
      iss: this.url,
      aud: resource,
      sub: "github:1",
      preferred_username: "octocat",
      client_id: clientId,
      scope: "tunnels",
      exp: Math.floor(Date.now() / 1000) + 300,
      ...this.claims,
    };
    // Its signature is what the stand-in for a broker reads as its person.
    return `${base64url('{"typ":"at+jwt"}')}.${base64url(JSON.stringify(claims))}.owner-1`;
  }

  /** Its metadata, as each of its places serves it. */
  #metadata() {
    const metadata = {
      issuer: this.url,
      authorization_endpoint: `${this.url}/authorize`,
      token_endpoint: `${this.url}/token`,
      revocation_endpoint: `${this.url}/revoke`,
      jwks_uri: `${this.url}/jwks`,
      response_types_supported: ["code"],
      grant_types_supported: ["authorization_code", "refresh_token"],
      token_endpoint_auth_methods_supported: ["none"],
      code_challenge_methods_supported: ["S256"],
      authorization_response_iss_parameter_supported: true,
      client_id_metadata_document_supported: true,
      // What OpenID Connect's metadata must have besides.
      subject_types_supported: ["public"],
      id_token_signing_alg_values_supported: ["RS256"],
      ...this.metadata,
    };
    for (const [name, value] of Object.entries(metadata)) {
      if (value === undefined) delete metadata[name];
    }
    return metadata;
  }

  async #answer(request, response) {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const form = Object.fromEntries(
      new URLSearchParams(Buffer.concat(chunks).toString()),
    );
    const url = new URL(request.url, this.url);
    // Any page may ask, as an issuer's setting of page origins allows one, with the
    // header that the SDK sends (spec #360, decision 32), and none sends credentials.
    const cors = this.closed ? {} : { "access-control-allow-origin": "*" };
    if (request.method === "OPTIONS") {
      response.writeHead(204, {
        ...cors,
        ...(this.closed
          ? {}
          : {
              "access-control-allow-methods": "GET,POST",
              "access-control-allow-headers":
                "content-type,accept,mcp-protocol-version",
            }),
      });
      return response.end();
    }
    const answer = (status, body) => {
      response.writeHead(status, {
        ...cors,
        "content-type": "application/json",
      });
      response.end(typeof body === "string" ? body : JSON.stringify(body));
    };
    if (url.pathname === "/moved/metadata")
      return answer(200, this.#metadata());
    if (url.pathname.includes("/.well-known/")) {
      this.read.push(url.pathname);
      if (this.redirects) {
        response.writeHead(302, { ...cors, location: "/moved/metadata" });
        return response.end();
      }
      if (!this.places.includes(url.pathname)) return answer(404, {});
      return answer(200, this.#metadata());
    }
    // An issuer with a path has its endpoints below it.
    switch (url.pathname.slice(new URL(this.url).pathname.length - 1)) {
      case "/authorize": {
        const asked = Object.fromEntries(url.searchParams);
        this.authorized.push(asked);
        const back = new URL(asked.redirect_uri);
        if (this.refuses !== null) {
          back.searchParams.set("error", "access_denied");
          back.searchParams.set("error_description", this.refuses);
          this.refuses = null;
        } else {
          const code = `code-${this.authorized.length}`;
          this.#codes.set(code, asked);
          back.searchParams.set("code", code);
        }
        back.searchParams.set("state", asked.state);
        const iss = this.answersAs === undefined ? this.url : this.answersAs;
        if (iss !== null) back.searchParams.set("iss", iss);
        response.writeHead(302, { location: back.href });
        return response.end();
      }
      case "/token": {
        this.tokenRequests.push(form);
        const refusal = this.tokenRefusals.shift();
        if (refusal !== undefined) {
          return answer(refusal.status, refusal.body);
        }
        const asked =
          form.grant_type === "authorization_code"
            ? this.#codes.get(form.code)
            : form.grant_type === "refresh_token"
              ? this.#refresh.get(form.refresh_token)
              : undefined;
        this.#codes.delete(form.code);
        const holds =
          asked !== undefined &&
          form.client_id === asked.client_id &&
          // RFC 8707: the token is for the resource the sign-in was for.
          form.resource === asked.resource &&
          (form.grant_type === "refresh_token" ||
            (form.redirect_uri === asked.redirect_uri &&
              asked.code_challenge_method === "S256" &&
              createHash("sha256")
                .update(form.code_verifier ?? "")
                .digest("base64url") === asked.code_challenge));
        if (!holds) return answer(400, { error: "invalid_grant" });
        // Each refresh token is spent by its use, and another is given.
        this.#refresh.delete(form.refresh_token);
        const refresh = `refresh-${this.tokenRequests.length}`;
        this.#refresh.set(refresh, asked);
        return answer(200, {
          access_token: this.accessToken(asked.resource, asked.client_id),
          refresh_token: refresh,
          token_type: "Bearer",
          expires_in: this.lasts,
          scope: asked.scope,
        });
      }
      case "/revoke":
        this.revoked.push(form);
        this.#refresh.delete(form.token);
        return answer(200, {});
      case "/register":
        this.registered.push(form);
        return answer(201, { client_id: "a-registered-client" });
      default:
        return answer(404, { error: "not_found" });
    }
  }
}
