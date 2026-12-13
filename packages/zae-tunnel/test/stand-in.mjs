// A stand-in for a deployment, on this machine: a broker that answers as a deployment's
// does, and the device at the other end of each session it starts. The device is an agent's
// core, driven by the package's own driver, joined directly to the client's WebSocket:
// there is no AWS, and nothing that acts as its session service.
import {
  createHash,
  createPrivateKey,
  createPublicKey,
  generateKeyPairSync,
  sign,
} from "node:crypto";
import { createServer } from "node:http";
import { createServer as createTcpServer, connect as tcp } from "node:net";
import { WebSocketServer } from "ws";
import { Core } from "../dist/core.js";
import { Driver } from "../dist/driver.js";
import { TunnelStream } from "../dist/stream.js";

/** The access token the stand-in takes, whose person is `owner-1`. */
export const TOKEN = "the-access-token";

/**
 * A token that says it is a person's, and whose the broker finds it to be: `nobody` has
 * none that holds.
 */
export function token(says, is) {
  return `e30.${base64url(JSON.stringify({ sub: says }))}.${is}`;
}

/** Whose the broker finds a token to be, if anybody's. */
function personOf(authorization) {
  if (authorization === `Bearer ${TOKEN}`) return "owner-1";
  const dot = authorization?.lastIndexOf(".") ?? -1;
  if (!authorization?.startsWith("Bearer ") || dot < 0) return undefined;
  const person = authorization.slice(dot + 1);
  return person === "nobody" ? undefined : person;
}

/** The tunnel's encryption key. */
const KEY = Buffer.alloc(32, 9);

/** Calls that the stand-in records, by their path. */
const PATHS = [
  "/check",
  "/sessions",
  "/grants",
  "/resume",
  "/terminate",
  "/tunnels",
];

const base64url = (bytes) => Buffer.from(bytes).toString("base64url");

/** The public half of the tunnel's key, as a JWK. */
function tunnelKey() {
  // PKCS #8's prefix of an X25519 key (RFC 8410).
  const der = Buffer.concat([
    Buffer.from("302e020100300506032b656e04220420", "hex"),
    KEY,
  ]);
  const key = createPrivateKey({ key: der, format: "der", type: "pkcs8" });
  const { kty, crv, x } = createPublicKey(key).export({ format: "jwk" });
  return { kty, crv, x };
}

export class Deployment {
  /** The broker's URL. */
  url = "";
  /** Every call, by its path, as it was asked: its body. */
  asked = Object.fromEntries(PATHS.map((path) => [path, []]));
  /** Every call, of any path, as they came. */
  calls = [];
  /** When each session was asked for, in Unix milliseconds. */
  startsAt = [];
  /** What the next call of a path is answered in place of what it should be. */
  refusals = new Map();
  /** The tunnels it lists, each with its id, as a broker gives it. */
  tunnels = [];
  /** How many seconds a grant holds. */
  grantHolds = 3600;
  /** The service that its grants are for, if it is not the one that is asked for. */
  grants = null;
  /**
   * The encryption protocols that the tunnel's agent accepts, the one it prefers first: what
   * it reports, and what each session's core is told. An agent of this release lists the
   * second first.
   */
  protocols = [
    "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
    "Noise_IK_25519_ChaChaPoly_SHA256",
  ];
  /** The protocol that it grants, whatever the tunnel accepts, as a broker that someone else controls may. */
  grantsProtocol = null;
  /** The protocol of each session that it started, in order. */
  granted = [];
  /** What crossed the client's socket, both ways: `[byClient, bytes]`. */
  crossed = [];
  /** The device's services: where each leads. */
  services = new Map();
  /** The sessions an agent serves, and those that are over. */
  served = new Map();
  over = new Set();
  /** What the agent's driver told, as the sessions that ended. */
  ended = [];
  /** The origins whose pages may call it, as a deployment's `pageOrigins`. */
  pageOrigins = [];
  /** The headers of each request for a session's WebSocket, as they came. */
  upgrades = [];
  /** The sign-in's public client, as the metadata document names it. */
  clientId = "the-page-client";
  /** What each request to the authorization endpoint asked, and to the token endpoint. */
  authorized = [];
  tokenRequests = [];
  /** The paths of the documents it was asked for, under `/.well-known/`, as they came. */
  read = [];
  /** What each request to the user pool's sign-out page asked. */
  logouts = [];
  /**
   * Claims of the access tokens its sign-in gives in place of their own, as a user pool's
   * would hold them: one set to `undefined` is left out.
   */
  claims = {};
  /**
   * Members of the user pool's OpenID Connect metadata in place of its own, where a page
   * reads the endpoints: one set to `undefined` is left out.
   */
  metadata = {};
  /**
   * RFC 9728's document, as a broker of this release serves it at
   * `/.well-known/oauth-protected-resource`, or `null` for a 0.1.x broker, which answers
   * `401` there, as API Gateway does at a path it does not route. A function is given the
   * broker's URL; {@link Deployment.poolResource} is the one a broker at its own user
   * pool serves.
   */
  resource = null;
  /**
   * Whether it serves the 0.1.x document at `/.well-known/zae-tunnel`: a broker at an
   * issuer outside the deployment serves nothing there.
   */
  oldDocument = true;
  /** The `Cache-Control` of what it answers, where a test gives one. */
  cacheControl = undefined;
  /** The codes it gave, with what they were given for. */
  #codes = new Map();
  #server;
  #sockets = new WebSocketServer({ noServer: true });
  #apps = [];
  #signing = generateKeyPairSync("ec", { namedCurve: "P-256" }).privateKey;
  #clients = new Map();

  static async start() {
    const deployment = new Deployment();
    await deployment.#listen();
    return deployment;
  }

  async #listen() {
    this.#server = createServer((request, response) =>
      this.#answer(request, response),
    );
    this.#server.on("upgrade", (request, socket, head) =>
      this.#sockets.handleUpgrade(request, socket, head, (ws) => {
        this.upgrades.push(request.headers);
        this.#connected(request.url, ws);
      }),
    );
    await new Promise((resolve) =>
      this.#server.listen(0, "127.0.0.1", resolve),
    );
    this.url = `http://127.0.0.1:${this.#server.address().port}`;
  }

  /** The broker's keys, as a JWK set. */
  get keys() {
    const { kty, crv, x, y } = createPublicKey(this.#signing).export({
      format: "jwk",
    });
    return {
      keys: [{ kty, crv, x, y, kid: "key-1", use: "sig", alg: "ES256" }],
    };
  }

  /** A grant for a service, to whoever holds a key, for an encryption protocol. */
  grant(service, clientKey, protocol = "Noise_IK_25519_ChaChaPoly_SHA256") {
    const header = { alg: "ES256", kid: "key-1" };
    const claims = {
      aud: "tunnel-1",
      service: this.grants ?? service,
      sub: "owner-1",
      cnf: { jwk: clientKey },
      protocol,
      exp: Math.floor(Date.now() / 1000) + this.grantHolds,
    };
    const input = `${base64url(JSON.stringify(header))}.${base64url(JSON.stringify(claims))}`;
    const signature = sign("sha256", Buffer.from(input), {
      key: this.#signing,
      dsaEncoding: "ieee-p1363",
    });
    return `${input}.${base64url(signature)}`;
  }

  /** Where a session of the stand-in has its stream. */
  stream(session) {
    return `${this.url.replace("http://", "ws://")}/v1/data-channel/${session}?role=publish_subscribe`;
  }

  async #answer(request, response) {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const text = Buffer.concat(chunks).toString();
    const path = request.url;
    // As API Gateway answers a page of a listed origin, and no other.
    const origin = request.headers.origin;
    const cors = this.pageOrigins.includes(origin)
      ? { "access-control-allow-origin": origin, vary: "origin" }
      : {};
    if (request.method === "OPTIONS") {
      response.writeHead(204, {
        ...cors,
        ...(cors["access-control-allow-origin"]
          ? {
              "access-control-allow-methods": "GET,POST,DELETE",
              "access-control-allow-headers": "authorization,content-type",
            }
          : {}),
      });
      return response.end();
    }
    const answer = (status, body) => {
      response.writeHead(status, {
        ...cors,
        "content-type": "application/json",
        ...(this.cacheControl && { "cache-control": this.cacheControl }),
      });
      response.end(typeof body === "string" ? body : JSON.stringify(body));
    };
    if (this.#signIn(request, text, response, answer)) return;
    if (!PATHS.includes(path)) return answer(404, { error: "not_found" });
    const person = personOf(request.headers.authorization);
    if (person === undefined) {
      return answer(401, { message: "Unauthorized" });
    }
    const body = text === "" ? null : JSON.parse(text);
    this.asked[path].push(body);
    this.calls.push(path);
    if (path === "/sessions") this.startsAt.push(Date.now());
    const refusal = this.refusals.get(path);
    if (refusal) {
      this.refusals.delete(path);
      return answer(refusal.status, refusal.body);
    }
    const noSuchSession = () =>
      answer(404, { error: "no_such_session", message: "why" });
    // The session that a call is about, if it is the caller's.
    const known = () => this.#clients.get(body.session)?.person === person;
    switch (path) {
      case "/check":
        return answer(200, body);
      case "/tunnels":
        return answer(200, { tunnels: this.tunnels });
      case "/sessions": {
        // The first that the tunnel accepts of those that the client offers, as a broker
        // takes it (`start` in crates/zae-tunnel-broker/src/sessions.rs).
        const offered = body.protocols ?? [];
        const protocol =
          this.grantsProtocol ??
          this.protocols.find((each) => offered.includes(each));
        if (protocol === undefined) {
          return answer(409, { error: "protocol_unsupported", message: "why" });
        }
        this.granted.push(protocol);
        const session = `session-${this.asked["/sessions"].length}`;
        this.#clients.set(session, { person, key: body.client_key, protocol });
        return answer(201, {
          session,
          stream_url: this.stream(session),
          token: `the-token-of-${session}`,
          grant: this.grant(body.service, body.client_key, protocol),
          tunnel_key: tunnelKey(),
        });
      }
      case "/grants": {
        if (!known()) return noSuchSession();
        const { key, protocol } = this.#clients.get(body.session);
        return answer(201, { grant: this.grant(body.service, key, protocol) });
      }
      case "/resume":
        if (!known() || this.over.has(body.session)) {
          return noSuchSession();
        }
        return answer(200, {
          stream_url: this.stream(body.session),
          token: `a-further-token-of-${body.session}`,
        });
      case "/terminate":
        if (!known() || this.over.has(body.session)) {
          return noSuchSession();
        }
        this.#end(body.session);
        return answer(200, { session: body.session });
      default:
        return answer(500, { error: "unexpected", message: path });
    }
  }

  /** The broker's scope, as a token for it carries. */
  get scope() {
    return `${this.url}/broker`;
  }

  /**
   * An access token its sign-in gives, whose person is `owner-1`: the claims of one that
   * a user pool signs for this broker, with {@link Deployment.claims} in place of them.
   * The stand-in signs nothing, and a page checks no signature.
   */
  accessToken() {
    const claims = {
      sub: "owner-1",
      iss: this.issuer,
      token_use: "access",
      client_id: this.clientId,
      scope: this.scope,
      aud: this.url,
      ...this.claims,
    };
    // Its header is `{}`, and its signature what the broker reads as its person.
    return `e30.${base64url(JSON.stringify(claims))}.owner-1`;
  }

  /** The user pool, as the issuer of its tokens. */
  get issuer() {
    return `${this.url}/us-east-1_Pool`;
  }

  /** The addresses a sign-out of the command line comes back to, as the app client lists them. */
  static SIGNED_OUT = ["http://127.0.0.1:21894/signed-out"];

  /** RFC 9728's document, as a broker at its own user pool serves it. */
  poolResource = (broker) => ({
    resource: broker,
    authorization_servers: [this.issuer],
    scopes_supported: [this.scope],
    bearer_methods_supported: ["header"],
    zae_tunnel: {
      build: "the-build",
      addresses: [broker],
      client_id: this.clientId,
      post_logout_redirect_uris: Deployment.SIGNED_OUT,
    },
  });

  /**
   * Answers what a user pool's sign-in answers, at the broker's own address as the
   * Rust client's stand-in does: the metadata document, the authorization endpoint,
   * which signs the person in at once and sends them back with a code, the token and
   * revocation endpoints, and the sign-out page. A refusal of an `/oauth2/` path is
   * answered in place of it. Whether it answered.
   */
  #signIn(request, text, response, answer) {
    const url = new URL(request.url, this.url);
    const refusal = this.refusals.get(url.pathname);
    if (refusal && url.pathname.startsWith("/oauth2/")) {
      this.refusals.delete(url.pathname);
      answer(refusal.status, refusal.body);
      return true;
    }
    if (url.pathname.includes("/.well-known/")) this.read.push(url.pathname);
    switch (url.pathname) {
      case "/.well-known/oauth-protected-resource":
        if (this.resource === null) {
          answer(401, { message: "Unauthorized" });
        } else {
          answer(
            200,
            typeof this.resource === "function"
              ? this.resource(this.url)
              : this.resource,
          );
        }
        return true;
      case "/.well-known/zae-tunnel":
        if (!this.oldDocument) return false;
        answer(200, {
          client_id: this.clientId,
          scope: this.scope,
          post_logout_redirect_uris: Deployment.SIGNED_OUT,
          authorization_server: {
            issuer: this.issuer,
            authorization_endpoint: `${this.url}/oauth2/authorize`,
            token_endpoint: `${this.url}/oauth2/token`,
            revocation_endpoint: `${this.url}/oauth2/revoke`,
            logout_endpoint: `${this.url}/logout`,
            jwks_uri: `${this.issuer}/.well-known/jwks.json`,
            response_types_supported: ["code"],
            grant_types_supported: ["authorization_code", "refresh_token"],
            token_endpoint_auth_methods_supported: ["none"],
            code_challenge_methods_supported: ["S256"],
          },
        });
        return true;
      // The user pool's OpenID Connect metadata, as Cognito answers it: at the issuer's
      // path alone, with any page allowed to read it, and `400` at RFC 8414's places
      // (measured at the test deployment's pool, 2026-12-12:
      // docs/research/2026-12-12-the-page-signs-in-through-the-mcp-sdk.md, section 5).
      case "/us-east-1_Pool/.well-known/openid-configuration":
        response.setHeader("access-control-allow-origin", "*");
        answer(200, this.#poolMetadata());
        return true;
      case "/.well-known/oauth-authorization-server/us-east-1_Pool":
      case "/.well-known/openid-configuration/us-east-1_Pool":
        response.setHeader("access-control-allow-origin", "*");
        answer(400, { message: "the user pool has no such document" });
        return true;
      case "/oauth2/authorize": {
        const asked = Object.fromEntries(url.searchParams);
        this.authorized.push(asked);
        const code = `code-${this.authorized.length}`;
        this.#codes.set(code, asked);
        const back = new URL(asked.redirect_uri);
        back.searchParams.set("code", code);
        back.searchParams.set("state", asked.state);
        response.writeHead(302, { location: back.href });
        response.end();
        return true;
      }
      case "/oauth2/token": {
        const form = Object.fromEntries(new URLSearchParams(text));
        this.tokenRequests.push(form);
        const tokens = {
          access_token: this.accessToken(),
          refresh_token: "the-refresh-token",
          token_type: "Bearer",
          expires_in: 3600,
        };
        const asked = this.#codes.get(form.code);
        this.#codes.delete(form.code);
        const challenge =
          form.code_verifier &&
          createHash("sha256").update(form.code_verifier).digest("base64url");
        const codeHolds =
          form.grant_type === "authorization_code" &&
          asked !== undefined &&
          form.client_id === asked.client_id &&
          form.redirect_uri === asked.redirect_uri &&
          asked.code_challenge_method === "S256" &&
          challenge === asked.code_challenge;
        const refreshHolds =
          form.grant_type === "refresh_token" &&
          form.refresh_token === "the-refresh-token" &&
          form.client_id === this.clientId;
        if (codeHolds) answer(200, tokens);
        else if (refreshHolds)
          answer(200, { ...tokens, refresh_token: undefined });
        else answer(400, { error: "invalid_grant" });
        return true;
      }
      case "/oauth2/revoke":
        this.tokenRequests.push(Object.fromEntries(new URLSearchParams(text)));
        answer(200, {});
        return true;
      // As the user pool's sign-out page answers: it ends the session in the browser and
      // sends it to `logout_uri`, which it takes only for its own client
      // (docs/research/2026-12-05-ending-a-cognito-browser-session.md).
      case "/logout": {
        const asked = Object.fromEntries(url.searchParams);
        this.logouts.push(asked);
        if (asked.client_id !== this.clientId || !asked.logout_uri) {
          answer(400, "Invalid request");
        } else {
          response.writeHead(302, { location: asked.logout_uri });
          response.end();
        }
        return true;
      }
      default:
        return false;
    }
  }

  /** The user pool's metadata, with {@link Deployment.metadata} in place of its own. */
  #poolMetadata() {
    const metadata = {
      issuer: this.issuer,
      authorization_endpoint: `${this.url}/oauth2/authorize`,
      token_endpoint: `${this.url}/oauth2/token`,
      revocation_endpoint: `${this.url}/oauth2/revoke`,
      end_session_endpoint: `${this.url}/logout`,
      userinfo_endpoint: `${this.url}/oauth2/userInfo`,
      jwks_uri: `${this.issuer}/.well-known/jwks.json`,
      response_types_supported: ["code", "token"],
      grant_types_supported: [
        "authorization_code",
        "refresh_token",
        "client_credentials",
      ],
      // Cognito lists only a confidential client's ways, and a public one sends its id.
      token_endpoint_auth_methods_supported: [
        "client_secret_basic",
        "client_secret_post",
      ],
      code_challenge_methods_supported: ["S256"],
      scopes_supported: ["openid", "email", "phone", "profile"],
      subject_types_supported: ["public"],
      id_token_signing_alg_values_supported: ["RS256"],
      ...this.metadata,
    };
    for (const [name, value] of Object.entries(metadata)) {
      if (value === undefined) delete metadata[name];
    }
    return metadata;
  }

  /** What it answers the next call of a path, in place of what it should. */
  refuse(path, status, body) {
    this.refusals.set(path, { status, body });
  }

  /** Gives an agent a session's first connection, or a further one. */
  async #connected(url, ws) {
    const session = new URL(url, this.url).pathname.split("/").pop();
    this.#tap(ws);
    const served = this.served.get(session);
    if (served !== undefined) return served.next(ws);
    if (this.over.has(session) || !this.#clients.has(session)) {
      return ws.terminate();
    }
    const core = await Core.agent({
      version: "3.3.5828.0",
      instance_id: "mi-0123456789abcdef0",
      session_id: session,
      tunnel: "tunnel-1",
      key: base64url(KEY),
      grant_keys: this.keys,
      services: [...this.services.keys()],
      protocols: this.protocols,
    });
    const waiting = [];
    let wanted = false;
    const entry = {
      ws,
      driver: undefined,
      /** A further connection of the session's. */
      next: (socket) => {
        entry.ws = socket;
        if (wanted) {
          wanted = false;
          entry.driver.connect(socket, "the-agents-token");
        } else {
          waiting.push(socket);
        }
      },
    };
    entry.driver = new Driver(core, (happened) => {
      switch (happened.type) {
        case "opened":
          return this.#carry(happened.stream, happened.service);
        case "event":
          if (happened.event.type === "grant_keys_needed") {
            core.grantKeys(this.keys);
          }
          return;
        case "reconnect": {
          const socket = waiting.shift();
          if (socket === undefined) wanted = true;
          else entry.driver.connect(socket, "the-agents-token");
          return;
        }
        case "ended":
          this.ended.push(session);
          // The agent's last message has AWS end it.
          this.#end(session);
          return;
      }
    });
    this.served.set(session, entry);
    entry.driver.connect(ws, "the-agents-token");
  }

  /** Connects a stream that a client opened to where its service leads. */
  #carry(stream, service) {
    const tunnelStream = new TunnelStream(stream);
    const port = this.services.get(service);
    const socket = tcp({ host: "127.0.0.1", port, allowHalfOpen: true });
    socket.on("error", () => tunnelStream.destroy());
    tunnelStream.on("error", () => socket.resetAndDestroy());
    socket.pipe(tunnelStream);
    tunnelStream.pipe(socket);
  }

  #end(session) {
    const served = this.served.get(session);
    this.served.delete(session);
    this.over.add(session);
    if (served !== undefined) {
      served.driver.free();
      served.ws.terminate();
    }
  }

  /** Keeps what crosses the client's socket. */
  #tap(ws) {
    ws.on("message", (data) => this.crossed.push([true, Buffer.from(data)]));
    const send = ws.send.bind(ws);
    ws.send = (data, ...rest) => {
      this.crossed.push([false, Buffer.from(data)]);
      return send(data, ...rest);
    };
  }

  /** Adds a service at the test app's echo, as a command at the device does. */
  async mapsToEcho(name) {
    const app = createTcpServer({ allowHalfOpen: true }, (socket) => {
      socket.on("error", () => {});
      socket.pipe(socket);
    });
    await new Promise((resolve) => app.listen(0, "127.0.0.1", resolve));
    this.#apps.push(app);
    this.services.set(name, app.address().port);
  }

  /** Adds a service to a port of this machine, as a command at the device does. */
  mapsTo(name, port) {
    this.services.set(name, port);
  }

  /** The connections of each session are lost, and it goes on. */
  dropConnections() {
    for (const served of this.served.values()) served.ws.terminate();
  }

  /** Each session ends, as one does that somebody ends in the account. */
  endSessions() {
    for (const session of [...this.served.keys()]) this.#end(session);
  }

  /**
   * Each session is terminated, as the broker terminates each of a tunnel that it removes,
   * and AWS tells its client so.
   */
  terminateSessions() {
    for (const [session, served] of [...this.served]) {
      served.ws.send(terminated(session), () => this.#end(session));
    }
  }

  async stop() {
    this.endSessions();
    for (const ws of this.#sockets.clients) ws.terminate();
    for (const app of this.#apps) app.close();
    this.#server.closeAllConnections();
    await new Promise((resolve) => this.#server.close(resolve));
  }
}

/**
 * What AWS's service sends a session's client as the session is terminated: a
 * `channel_closed` with no words (`docs/research/2026-12-04-aws-session-behaviour.md`,
 * fact 10), shaped as `terminated` in `crates/zae-tunnel/tests/joined/main.rs` is. Nobody
 * checks the digest.
 */
function terminated(session) {
  const payload = Buffer.from(
    JSON.stringify({
      MessageType: "channel_closed",
      SchemaVersion: 1,
      SessionId: session,
      Output: "",
    }),
  );
  const header = Buffer.alloc(120);
  header.writeUInt32BE(116, 0);
  header.write("channel_closed".padEnd(32), 4, "ascii");
  header.writeUInt32BE(1, 36);
  header.writeBigUInt64BE(BigInt(Date.now()), 40);
  // Its sequence number and its flags are 0, its id is 7s, and its digest and the type
  // of its payload are 0.
  header.fill(7, 64, 80);
  header.writeUInt32BE(payload.length, 116);
  return Buffer.concat([header, payload]);
}
