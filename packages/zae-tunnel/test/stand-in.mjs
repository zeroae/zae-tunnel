// A stand-in for a deployment, on this machine: a broker that answers as a deployment's
// does, and the box at the other end of each session it starts. The box is an agent's
// core, driven by the package's own driver, joined directly to the client's WebSocket:
// there is no AWS, and nothing that acts as its session service.
import {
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

/** The access token the stand-in takes. */
export const TOKEN = "the-access-token";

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
  /** The tunnels it lists. */
  tunnels = [];
  /** How many seconds a grant holds. */
  grantHolds = 3600;
  /** What crossed the client's socket, both ways: `[byClient, bytes]`. */
  crossed = [];
  /** The box's mappings: where each leads. */
  mappings = new Map();
  /** The sessions an agent serves, and those that are over. */
  served = new Map();
  over = new Set();
  /** What the agent's driver told, as the sessions that ended. */
  ended = [];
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
      this.#sockets.handleUpgrade(request, socket, head, (ws) =>
        this.#connected(request.url, ws),
      ),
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

  /** A grant for a mapping, to whoever holds a key. */
  grant(mapping, clientKey) {
    const header = { alg: "ES256", kid: "key-1" };
    const claims = {
      aud: "tunnel-1",
      mapping,
      sub: "owner-1",
      cnf: { jwk: clientKey },
      protocol: "Noise_IK_25519_ChaChaPoly_SHA256",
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
    const answer = (status, body) => {
      response.writeHead(status, { "content-type": "application/json" });
      response.end(typeof body === "string" ? body : JSON.stringify(body));
    };
    if (!PATHS.includes(path)) return answer(404, { error: "not_found" });
    if (request.headers.authorization !== `Bearer ${TOKEN}`) {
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
    switch (path) {
      case "/check":
        return answer(200, body);
      case "/tunnels":
        return answer(200, { tunnels: this.tunnels });
      case "/sessions": {
        const session = `session-${this.asked["/sessions"].length}`;
        this.#clients.set(session, body.client_key);
        return answer(201, {
          session,
          stream_url: this.stream(session),
          token: `the-token-of-${session}`,
          grant: this.grant(body.mapping, body.client_key),
          tunnel_key: tunnelKey(),
        });
      }
      case "/grants": {
        const key = this.#clients.get(body.session);
        if (key === undefined) return noSuchSession();
        return answer(201, { grant: this.grant(body.mapping, key) });
      }
      case "/resume":
        if (!this.#clients.has(body.session) || this.over.has(body.session)) {
          return noSuchSession();
        }
        return answer(200, {
          stream_url: this.stream(body.session),
          token: `a-further-token-of-${body.session}`,
        });
      case "/terminate":
        if (!this.#clients.has(body.session) || this.over.has(body.session)) {
          return noSuchSession();
        }
        this.#end(body.session);
        return answer(200, { session: body.session });
      default:
        return answer(500, { error: "unexpected", message: path });
    }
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
      mappings: [...this.mappings.keys()],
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
          return this.#carry(happened.stream, happened.mapping);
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

  /** Connects a stream that a client opened to where its mapping leads. */
  #carry(stream, mapping) {
    const tunnelStream = new TunnelStream(stream);
    const port = this.mappings.get(mapping);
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

  /** Adds a mapping to the test app's echo, as a command at the box does. */
  async mapsToEcho(name) {
    const app = createTcpServer({ allowHalfOpen: true }, (socket) => {
      socket.on("error", () => {});
      socket.pipe(socket);
    });
    await new Promise((resolve) => app.listen(0, "127.0.0.1", resolve));
    this.#apps.push(app);
    this.mappings.set(name, app.address().port);
  }

  /** Adds a mapping to a port of this machine, as a command at the box does. */
  mapsTo(name, port) {
    this.mappings.set(name, port);
  }

  /** The connections of each session are lost, and it goes on. */
  dropConnections() {
    for (const served of this.served.values()) served.ws.terminate();
  }

  /** Each session ends, as one does that somebody ends in the account. */
  endSessions() {
    for (const session of [...this.served.keys()]) this.#end(session);
  }

  async stop() {
    this.endSessions();
    for (const ws of this.#sockets.clients) ws.terminate();
    for (const app of this.#apps) app.close();
    this.#server.closeAllConnections();
    await new Promise((resolve) => this.#server.close(resolve));
  }
}
