// A person's client of one broker (crates/zae-tunnel-client/src/lib.rs).

import { type AccessToken, Caller } from "./broker.js";
import { Backoff, badName, Core, now, readTunnels } from "./core.js";
import type { DriverStream } from "./driver.js";
import { isTunnelError, TunnelError, words } from "./errors.js";
import { tunnelFetch } from "./fetch.js";
import { type Listener, type ListenOptions, listen } from "./listen.js";
import { type Kept, Session, type Use } from "./session.js";
import {
  done,
  personOf,
  type Shared,
  share,
  sharedSession,
  turnOf,
  waitFor,
  whose,
} from "./shared.js";
import type { TunnelStream } from "./stream.js";
import { type TunnelWebSocket, webSocketClass } from "./websocket.js";

/** A service of a tunnel, by their names. */
export interface Target {
  tunnel: string;
  service: string;
}

/** A tunnel of the person's, as the broker lists it. */
export interface Tunnel {
  name: string;
  /** The seconds left to use its registration code, while no device has. */
  codeExpiresIn?: number;
  /** Its services, as its device last reported them. */
  services: { name: string; host: string; port: number }[];
}

/**
 * Stand-ins for `fetch` and `WebSocket` that reach the app a service leads to, in
 * plain HTTP/1.1. Each request and each WebSocket has a stream of its own, in the
 * client's session to the tunnel.
 */
export interface Service {
  readonly tunnel: string;
  readonly service: string;
  /**
   * As the global `fetch`, to the app on the device. A URL that names no host is taken
   * against `http://localhost/`; one that does names the `host` that the app is sent.
   * Errors of the tunnel are {@link TunnelError}s, by their names.
   *
   * It follows a redirect as the global `fetch` does, up to 20, with the Fetch
   * standard's rules for the method and the body, unless `init.redirect` says
   * otherwise: `"error"` rejects, and `"manual"` gives the redirect as the app sent it.
   * A redirect is followed only within the origin of the URL it was asked of, since the
   * service leads to one app; one that leaves it fails as a network error does, with a
   * `TypeError`.
   */
  fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response>;
  /**
   * As the global `WebSocket`, to the app on the device. A URL that names no host is taken
   * against `ws://localhost/`. Where one fails, its `error` event's `error` says why.
   */
  readonly WebSocket: typeof TunnelWebSocket;
}

/** How a client keeps its sessions. */
export interface ClientOptions {
  /**
   * How long, in milliseconds, a session to a tunnel is kept once the client's last
   * stream of it has closed; `null` keeps it until the client is closed. A session costs
   * its owner a fee each time one starts, and counts against their live sessions while
   * it lasts. Where other clients share the session, it goes on while they keep it.
   *
   * @default 30 minutes in a page, `null` elsewhere
   */
  idleLimit?: number | null;
  /**
   * The most bytes a second, a whole number, that the client sends in each of its
   * sessions, across all of a session's streams, or `null` for as many as it can. It is
   * for what goes to the device; what the device sends is under a cap of the device's own.
   * {@link Client.setRateCap} changes it while the sessions run. A session that several
   * clients share has the lowest of their caps.
   *
   * @default null
   */
  rateCap?: number | null;
}

/** How long a page keeps a session that holds no stream, by default. */
const PAGE_IDLE_LIMIT = 30 * 60_000;

/** Whether this runs in a page, whose tab may be left open and forgotten. */
const inPage = (): boolean =>
  typeof (globalThis as { document?: unknown }).document === "object";

/** A rate cap, as the core takes it: a whole number of bytes a second, or none. */
function rateCap(bytesPerSecond: number | null): number | null {
  if (
    bytesPerSecond !== null &&
    !(Number.isSafeInteger(bytesPerSecond) && bytesPerSecond > 0)
  ) {
    throw new TypeError("rateCap is a whole number of bytes a second, or null");
  }
  return bytesPerSecond;
}

/** A service, by its tunnel's name and its own, as names that can be. */
export async function target(tunnel: string, service: string): Promise<Target> {
  const why = await badName(tunnel, service);
  if (why !== undefined) throw new TunnelError("invalid name", why);
  return { tunnel, service };
}

/**
 * A person's client of one broker. It holds no AWS credentials, and takes nothing else
 * from a deployment than the broker's URL.
 *
 * It uses one session for each tunnel, which is paid for once, however many streams to
 * however many of the tunnel's services it has. It starts the session for the first of
 * them, and keeps it until it is {@link Client.close | closed}, or for as long as its
 * {@link ClientOptions.idleLimit | idle limit} says. After a session that could not
 * start or was short-lived, the next waits, longer each time up to a minute, as do
 * those of the person's other clients for the same tunnel.
 *
 * Clients that a program makes apart share their sessions too, if they are of one broker
 * and one person, in one process. Who the person is, the access token says: a user
 * pool's does, and one that cannot be read is nobody's, so that its client shares with
 * no other. A client uses a session that another started once the broker has told it
 * that the session is its person's, and starts one only when there is none. A session
 * lasts while a client keeps it, each by its own idle limit, or a stream of it is open.
 *
 * A stream is open by a grant of the broker's, which lives for an hour or less. While it
 * is open, a fresh one is asked for in time, with the token of the client that opened
 * the stream.
 */
export class Client {
  readonly #caller: Caller;
  #listeners = new Set<Listener>();
  /**
   * The session that it keeps to each tunnel, or its start, and the service it was
   * started for.
   */
  #sessions = new Map<string, { service: string; kept: Promise<Kept> }>();
  /** What it kept of each session that it has had, while that goes on. */
  #had = new Set<Kept>();
  /** What its sessions know of it. */
  #user: { caller: Caller; rateCap: number | null; closed: boolean };
  /** Resolves once it is closed. */
  #closing: Promise<void>;
  #close!: () => void;
  /** How long to wait before the next session to each tunnel, which outlives them. */
  #backoffs = new Map<string, Promise<Backoff>>();
  /** How long a session that holds no stream is kept, or `null` for as long as the client. */
  readonly idleLimit: number | null;

  /**
   * A client of the broker at `broker`, an `https` URL with no path. `accessToken` is
   * called each time a token is needed, so it returns the one it holds while that is
   * current. An error it throws is the error of the call that needed the token, under
   * its name if it is a {@link TunnelError}, and as `sign-in needed` if not. Nothing is
   * sent before a call needs it.
   */
  constructor(
    broker: string,
    accessToken: AccessToken,
    options: ClientOptions = {},
  ) {
    this.#caller = new Caller(broker, accessToken);
    this.#user = { caller: this.#caller, rateCap: null, closed: false };
    const idleLimit = options.idleLimit;
    if (
      idleLimit !== undefined &&
      idleLimit !== null &&
      !(Number.isFinite(idleLimit) && idleLimit >= 0)
    ) {
      throw new TypeError("idleLimit is a number of milliseconds, or null");
    }
    this.idleLimit =
      idleLimit === undefined ? (inPage() ? PAGE_IDLE_LIMIT : null) : idleLimit;
    this.#user.rateCap = rateCap(options.rateCap ?? null);
    this.#closing = new Promise((resolve) => {
      this.#close = resolve;
    });
  }

  /** The broker's URL. */
  get broker(): string {
    return this.#caller.origin;
  }

  /**
   * The person's tunnels, by name, each with its services as its device last reported them.
   * A service that this release cannot read is left out, and hides nothing beside it.
   */
  async tunnels(): Promise<Tunnel[]> {
    const listed = await this.#caller.call<unknown>("GET", "/tunnels");
    const read = await readTunnels(
      new TextEncoder().encode(JSON.stringify(listed)),
    );
    if (typeof read === "string") {
      throw new TunnelError(
        "broker unreachable",
        `${this.broker}/tunnels: ${words(read)}`,
      );
    }
    return read.map(({ name, code_expires_in, services }) => ({
      name,
      ...(code_expires_in === undefined
        ? {}
        : { codeExpiresIn: code_expires_in }),
      services: services.map(({ name, host, port }) => ({ name, host, port })),
    }));
  }

  /**
   * Opens a port of this machine that leads to a service of a tunnel, by their names,
   * for software that cannot open a stream itself. By default it is at `127.0.0.1`, on
   * a port that the system picks.
   *
   * **Any program on the machine can use the port**, whoever runs it, and reaches the
   * app on the device as this client's person.
   *
   * The broker is asked whether the person has the service, and what they do not have
   * fails at once. That starts no session.
   */
  async listen(
    tunnel: string,
    service: string,
    options: ListenOptions = {},
  ): Promise<Listener> {
    const named = await target(tunnel, service);
    await this.#check(named);
    const listener = await listen(named, options, (it) => this.#open(it));
    this.#listeners.add(listener);
    return listener;
  }

  /**
   * Opens a stream to a service of a tunnel, by their names, in the client's session to
   * the tunnel. If there is none, one is started, and none before this is called.
   *
   * The stream is open once the agent has let the client in, and has the broker's grant
   * for the service. Whether the agent knows the service shows on the stream, which can
   * be written to at once.
   */
  async connect(tunnel: string, service: string): Promise<TunnelStream> {
    return this.#open(await target(tunnel, service));
  }

  /**
   * The `fetch` and `WebSocket` stand-ins of a service of a tunnel, by their names. A
   * page uses them in place of the browser's, and a program in Node can too. Nothing is
   * asked of the broker before one is used.
   */
  service(tunnel: string, service: string): Service {
    const stream = async () => this.#stream(await target(tunnel, service));
    return {
      tunnel,
      service,
      fetch: (input, init) => tunnelFetch(stream, input, init),
      WebSocket: webSocketClass(stream),
    };
  }

  /** The most bytes a second that it sends in each of its sessions, or `null`. */
  get rateCap(): number | null {
    return this.#user.rateCap;
  }

  /**
   * Sends no more than this many bytes a second in each of its sessions from now on, or
   * as many as it can with `null`, as {@link ClientOptions.rateCap} says. The sessions
   * that run take it at once, with their streams.
   *
   * Where several clients share a session, it has the lowest of their caps. A client's
   * counts until the client is closed, and its last stream of the session.
   */
  setRateCap(bytesPerSecond: number | null): void {
    this.#user.rateCap = rateCap(bytesPerSecond);
    // One that is starting takes it once it is kept.
    for (const kept of this.#had) kept.session.cap();
  }

  /** Opens a stream to a service, as Node's duplex stream. */
  async #open(named: Target): Promise<TunnelStream> {
    // Node's alone, which a page does not load.
    const { TunnelStream } = await import("./stream.js");
    return new TunnelStream(await this.#stream(named));
  }

  /**
   * PROTOTYPE PATCH (#472): the stream that the stand-ins open, public, so that a
   * SharedWorker can open it for a page. Nothing else changes.
   */
  async openStream(tunnel: string, service: string): Promise<DriverStream> {
    return this.#stream(await target(tunnel, service));
  }

  /** Opens a stream to a service. */
  async #stream(named: Target): Promise<DriverStream> {
    const use = await this.#session(named);
    try {
      await use.session.granted(this.#caller, named.service);
      return use.session.open(use, named.service);
    } catch (error) {
      use.release();
      throw error;
    }
  }

  /**
   * A use of the session to a service's tunnel. If the client keeps none, it joins that
   * of another client of the person's, or starts one.
   */
  async #session(named: Target): Promise<Use> {
    for (;;) {
      this.#isClosed();
      let known = this.#sessions.get(named.tunnel);
      if (known === undefined) {
        const started = { service: named.service, kept: this.#join(named) };
        this.#sessions.set(named.tunnel, started);
        // The next starts anew.
        started.kept.catch(() => this.#forget(named.tunnel, started));
        known = started;
      }
      try {
        const kept = await known.kept;
        const use = kept.using();
        if (use !== undefined) return use;
        this.#forget(named.tunnel, known);
      } catch (error) {
        // It is true of the service that somebody else wanted.
        const another =
          isTunnelError(error, "no such service") &&
          known.service !== named.service;
        if (!another) throw error;
      }
    }
  }

  #forget(tunnel: string, known: { kept: Promise<Kept> }): void {
    if (this.#sessions.get(tunnel) === known) this.#sessions.delete(tunnel);
  }

  /** Keeps a session, unless the client was closed meanwhile. */
  #keep(session: Session): Kept {
    this.#isClosed();
    const kept = session.keep(this.#user, this.idleLimit);
    for (const had of this.#had) {
      const before = had.session === session && had.isLetGo;
      if (before || had.session.isOver) this.#had.delete(had);
    }
    this.#had.add(kept);
    return kept;
  }

  /**
   * The session that another client of the person's has to a service's tunnel, once the
   * broker has given this one a grant for it, or else one that this client starts.
   */
  async #join(named: Target): Promise<Kept> {
    for (;;) {
      this.#isClosed();
      const token = await this.#caller.accessToken();
      const person = personOf(token);
      if (person === undefined) {
        const session = await this.#start(
          named,
          token,
          this.#turn(named.tunnel),
        );
        if (this.#user.closed) await session.close();
        return this.#keep(session);
      }
      const key = whose(this.broker, person, named.tunnel);
      const known = sharedSession(key);
      if (known === undefined) {
        const turn = turnOf(key);
        const started = this.#start(named, token, turn.backoff, turn.release);
        const shared = share(key, started);
        let session: Session | undefined;
        try {
          session = await started;
          return this.#keep(session);
        } finally {
          done(shared);
          // Where nobody waited for it, it ends, before a client that closed is done.
          await session?.closing;
        }
      }
      const there = await this.#wait(known);
      if (there === undefined) continue;
      try {
        // The one before may have run out while this client waited.
        const current = await this.#caller.accessToken();
        if (personOf(current) !== person) continue;
        await there.session.ask(this.#caller, current, named.service);
        return this.#keep(there.session);
      } catch (error) {
        // It ended meanwhile, or the broker does not know it as the person's.
        if (isTunnelError(error, "session lost")) {
          there.session.shareNoMore();
        } else if (isTunnelError(error, "no such service")) {
          // It may be to the tunnel that had the name before.
          await this.#check(named);
          there.session.shareNoMore();
        } else {
          throw error;
        }
      } finally {
        there.release();
      }
    }
  }

  /** The session that another's start has, if it goes on, held while it is asked about. */
  async #wait(
    known: Shared,
  ): Promise<{ session: Session; release: () => void } | undefined> {
    waitFor(known);
    let there: Session | undefined;
    try {
      there = await Promise.race([
        known.start,
        this.#closing.then(() => undefined),
      ]);
      this.#isClosed();
      if (there === undefined || !there.isShared) return undefined;
      return { session: there, release: there.hold() };
    } finally {
      done(known);
    }
  }

  /** The wait before this client's next session to a tunnel, where no token says whose. */
  #turn(tunnel: string): Promise<Backoff> {
    let backoff = this.#backoffs.get(tunnel);
    if (backoff === undefined) {
      backoff = Backoff.make();
      this.#backoffs.set(tunnel, backoff);
    }
    return backoff;
  }

  /**
   * Starts a session as the person of a token when its turn has come. After one that
   * could not start, or a session that was short-lived, the next waits, longer each time
   * up to a minute.
   */
  async #start(
    named: Target,
    token: string,
    backoff: Promise<Backoff>,
    release: () => void = () => {},
  ): Promise<Session> {
    let session: Session | undefined;
    try {
      session = await this.#started(named, token, backoff);
      return session;
    } finally {
      // The turn is held by the start, and then by its session.
      if (session === undefined) release();
      else session.over.then(release);
    }
  }

  /** The start itself, once the turn has come. */
  async #started(
    named: Target,
    token: string,
    backoff: Promise<Backoff>,
  ): Promise<Session> {
    // A clock that is refused waits for no turn, and leaves the turn as it was.
    await Core.clock();
    const turn = await backoff;
    let waited = false;
    for (let next = turn.next(); next !== undefined; next = turn.next()) {
      waited = true;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const until = new Promise<void>((resolve) => {
        timer = setTimeout(resolve, Math.max(0, next - now()));
      });
      await Promise.race([until, this.#closing]);
      clearTimeout(timer);
      this.#isClosed();
    }
    try {
      if (waited) {
        // The one before may have run out, and somebody else signed in.
        const current = await this.#caller.accessToken();
        if (personOf(current) !== personOf(token)) {
          throw new TunnelError("sign-in needed", "another person signed in");
        }
        token = current;
      }
      const session = await Session.start(
        this.#caller,
        named,
        token,
        this.#user.rateCap,
      );
      turn.opened();
      session.over.then(() => turn.ended());
      return session;
    } catch (error) {
      // Nothing was started, for a reason that is not the tunnel's.
      const notTheTunnels =
        isTunnelError(error, "sign-in needed") ||
        isTunnelError(error, "no such service");
      if (!notTheTunnels) turn.ended();
      throw error;
    }
  }

  /** Asks whether the person has a service, which starts no session. */
  async #check(named: Target): Promise<void> {
    await this.#caller.call("POST", "/check", named);
  }

  /**
   * Closes the client: its listeners take no more connections, and each session that it
   * has and no other client of the person's keeps ends, with its streams. Each agent is
   * told, and the broker asked to end the session. A session that another client keeps
   * goes on, with this client's streams of it.
   *
   * In Node a session's WebSocket keeps the process running, so a program that is done
   * closes its client; one that exits without doing so leaves its sessions to the
   * agents, which end each one after its own limit with no client.
   */
  async close(): Promise<void> {
    this.#user.closed = true;
    this.#close();
    const listeners = [...this.#listeners];
    this.#listeners.clear();
    const starts = [...this.#sessions.values()];
    this.#sessions.clear();
    const closed = Promise.all(listeners.map((listener) => listener.close()));
    // What is under way stops by itself, and keeps nothing.
    await Promise.all(starts.map(({ kept }) => kept.catch(() => {})));
    const had = [...this.#had];
    this.#had.clear();
    for (const kept of had) kept.letGo();
    const sessions = new Set(had.map((kept) => kept.session));
    await Promise.all([
      closed,
      ...[...sessions].map((session) =>
        session.heldByNoOpenClient ? session.close() : session.cap(),
      ),
    ]);
  }

  #isClosed(): void {
    if (this.#user.closed) {
      throw new TunnelError("session lost", "the client is closed");
    }
  }
}
