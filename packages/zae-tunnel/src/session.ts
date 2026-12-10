// The session to a tunnel, which all streams to its services share
// (crates/zae-tunnel-client/src/session.rs).

import { type Caller, isThisMachine } from "./broker.js";
import type { Target } from "./client.js";
import {
  CallError,
  Core,
  type CoreEvent,
  type Encryption,
  encryptionOf,
  protocols,
} from "./core.js";
import {
  Driver,
  type DriverStream,
  type FrameSocket,
  type Happened,
} from "./driver.js";
import { isTunnelError, refusal, TunnelError, words } from "./errors.js";

/** What the broker answers a call for a session. */
interface Started {
  session: string;
  stream_url: string;
  token: string;
  grant: string;
  tunnel_key: unknown;
}

/** What a session knows of a client that uses it. */
export interface User {
  readonly caller: Caller;
  /** Its rate cap, in bytes a second, or `null`. */
  readonly rateCap: number | null;
  readonly closed: boolean;
}

/**
 * One session, which is open. It lasts while a client keeps it, or one of its streams, or
 * whoever is about to keep it holds it.
 */
export class Session {
  readonly id: string;
  readonly #driver: Driver;
  /**
   * The clients of the person's that have held it, the latest last, and how much each
   * holds it now: once as it keeps it, and once for each stream.
   */
  #holders: { caller: Caller; holds: number }[];
  /** It is over. */
  #over: Promise<void>;
  #ended!: () => void;
  #closing: Promise<void> | undefined;
  /** The broker says that the person does not have it. */
  #gone = false;
  /** The services whose fresh grants are asked for. */
  #renewing = new Set<string>();
  /** The further grants under way, by who asked for them and service. */
  #granting = new Map<Caller, Map<string, Promise<void>>>();
  /** No other client is to have it from now on. */
  #unshared = false;
  /** How many hold it: clients that keep it, streams, and clients joining it. */
  #holds = 0;
  /** What each client kept of it, whose rate caps it has. */
  #kept = new Set<Kept>();
  /** The rate cap that it has. */
  #rateCap: number | null;
  /** What each of its streams uses it for. */
  #uses = new Map<number, Use>();

  private constructor(
    caller: Caller,
    id: string,
    driver: Driver,
    rateCap: number | null,
  ) {
    this.#holders = [{ caller, holds: 0 }];
    this.id = id;
    this.#driver = driver;
    this.#rateCap = rateCap;
    driver.onForget = (stream) => {
      const its = this.#uses.get(stream);
      this.#uses.delete(stream);
      its?.release();
    };
    this.#over = new Promise((resolve) => {
      this.#ended = resolve;
    });
    // No idle limit lets go of what is over.
    this.#over.then(() => {
      for (const kept of this.#kept) kept.stop();
    });
  }

  /**
   * Starts a session, with a grant for a service, as the person of a token. It is there
   * once the agent has let the client in.
   */
  static async start(
    caller: Caller,
    target: Target,
    token: string,
    rateCap: number | null = null,
  ): Promise<Session> {
    const core = await Core.client();
    if (rateCap !== null) core.rateCap(rateCap);
    let started: Started;
    let encryption: Encryption | undefined;
    try {
      started = await caller.callWith<Started>(token, "POST", "/sessions", {
        tunnel: target.tunnel,
        service: target.service,
        client_key: core.clientKey(),
        protocols: await protocols(),
      });
      if (!isStarted(started)) {
        throw new TunnelError(
          "broker unreachable",
          `${caller.origin} answered no session`,
        );
      }
      core.grant(started.grant, started.tunnel_key);
      // The core built its handshake for the protocol that the grant names, as it read it.
      encryption = await encryptionOf(started.grant);
      if (encryption === undefined) throw unusable();
    } catch (error) {
      core.free();
      if (error instanceof TunnelError) throw error;
      throw unusable();
    }
    let session: Session | undefined;
    let letIn!: { resolve(): void; reject(error: Error): void };
    const opened = new Promise<void>((resolve, reject) => {
      letIn = { resolve, reject };
    });
    let open = false;
    /** What happened once the agent let the client in, before there was a session. */
    const early: Happened[] = [];
    const driver = new Driver(
      core,
      (happened) => {
        if (session !== undefined) return session.#happened(happened);
        if (open) return early.push(happened);
        // Before the agent let the client in.
        switch (happened.type) {
          case "event":
            if (happened.event.type === "open") {
              open = true;
              letIn.resolve();
            }
            return;
          case "reconnect":
            return letIn.reject(
              new TunnelError(
                "session lost",
                "the connection closed before the agent answered",
              ),
            );
          case "ended":
            return letIn.reject(ended(happened.event));
          case "opened":
            return happened.stream.reset();
        }
      },
      encryption,
    );
    try {
      const socket = await openStream(caller, started.stream_url);
      driver.connect(socket, started.token);
      await opened;
    } catch (error) {
      driver.free();
      await terminate(caller, started.session);
      throw error;
    }
    const it = new Session(caller, started.session, driver, rateCap);
    session = it;
    for (const happened of early) it.#happened(happened);
    return it;
  }

  /**
   * Holds it until what this returns is called, after which it ends if nobody holds it.
   * A client that holds it, as the broker said it may, calls the broker for it.
   */
  hold(caller?: Caller): () => void {
    this.#holds += 1;
    if (caller !== undefined) this.#heldBy(caller, 1);
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      this.#holds -= 1;
      if (caller !== undefined) this.#heldBy(caller, -1);
      // Whoever closes the client hears of a close that failed.
      if (this.#holds === 0) this.close().catch(() => {});
    };
  }

  /**
   * Whether nothing holds it but the streams of clients that are closed: no client that
   * is open keeps it, uses it, or is joining it.
   */
  get heldByNoOpenClient(): boolean {
    let uses = 0;
    for (const kept of this.#kept) if (kept.user.closed) uses += kept.uses;
    return this.#holds === uses;
  }

  /** A client keeps it, and lets go once nobody used it for so many milliseconds. */
  keep(user: User, idleLimit: number | null): Kept {
    const kept = new Kept(this, user, idleLimit, this.hold(user.caller));
    // What the client kept before and let go of, the new one stands for.
    for (const before of this.#kept) {
      if (before.user === user && before.isLetGo) this.#kept.delete(before);
    }
    this.#kept.add(kept);
    this.cap();
    return kept;
  }

  /** A client let go of it. */
  letGo(kept: Kept): void {
    if (kept.uses === 0 && kept.user.closed) this.#kept.delete(kept);
  }

  /**
   * Sends at the lowest of the rate caps of the clients that use it: a client's counts
   * until it is closed, and its last stream of it.
   */
  cap(): void {
    let lowest: number | null = null;
    for (const kept of this.#kept) {
      if (kept.user.closed && kept.uses === 0) {
        this.#kept.delete(kept);
        continue;
      }
      const cap = kept.user.rateCap;
      if (cap !== null && (lowest === null || cap < lowest)) lowest = cap;
    }
    if (lowest === this.#rateCap) return;
    this.#rateCap = lowest;
    this.#driver.rateCap(lowest);
  }

  /** Whether it has ended. */
  get isOver(): boolean {
    return this.#driver.ended !== undefined;
  }

  /** Whether it goes on, for other clients of the person's too. */
  get isShared(): boolean {
    return !this.isOver && !this.#unshared;
  }

  /** Whoever has it keeps it, and the next client starts another. */
  shareNoMore(): void {
    this.#unshared = true;
  }

  /** Resolves once it is over. */
  get over(): Promise<void> {
    return this.#over;
  }

  #heldBy(caller: Caller, change: number): void {
    const at = this.#holders.findIndex((it) => it.caller === caller);
    const [held] = at === -1 ? [] : this.#holders.splice(at, 1);
    const holds = held?.holds ?? 0;
    this.#holders.push({ caller, holds: Math.max(0, holds + change) });
  }

  /**
   * Those who call the broker for it, each in turn until one is answered: the clients
   * that hold it now, and then those that held it, the latest first. The one that
   * started it may be closed, or signed out, while another goes on with it.
   */
  #inTurn(): Caller[] {
    const latest = [...this.#holders].reverse();
    const now = latest.filter((it) => it.holds > 0);
    const before = latest.filter((it) => it.holds === 0);
    return [...now, ...before].map((it) => it.caller);
  }

  #happened(happened: Happened): void {
    switch (happened.type) {
      case "ended":
        this.#driver.letGo();
        this.#ended();
        return;
      case "opened":
        // Only an agent's driver is opened a stream.
        happened.stream.reset();
        return;
      case "reconnect":
        this.#resume();
        return;
      case "event":
        if (happened.event.type === "grant_needed") {
          this.#renew(happened.event.service);
        }
        return;
    }
  }

  /**
   * Gives the agent a fresh grant for a service that a stream is open to. Where the
   * broker gives none, the core asks again. The stream moves nothing once the grant
   * ran out, and the device closes it a minute after it hears the client.
   */
  async #renew(service: string): Promise<void> {
    if (this.#renewing.has(service)) return;
    this.#renewing.add(service);
    try {
      for (const caller of this.#callers(service)) {
        let grant: string;
        try {
          grant = await this.#fetch(service, caller);
        } catch {
          continue;
        }
        // Its answer is the core's to act on.
        await this.#driver.furtherGrant(grant).catch(() => {});
        return;
      }
      // Where none gets one, the core asks again.
    } finally {
      this.#renewing.delete(service);
    }
  }

  /**
   * Opens another connection of the session. Where there is none now, the core says
   * when to ask again; where the session is gone, its streams end.
   */
  async #resume(): Promise<void> {
    const driver = this.#driver;
    if (driver.core.isAway()) return driver.lost();
    let resumed: { stream_url?: unknown; token?: unknown } | undefined;
    let caller: Caller | undefined;
    let gone = false;
    for (const each of this.#inTurn()) {
      try {
        resumed = await each.call("POST", "/resume", { session: this.id });
        caller = each;
        break;
      } catch (error) {
        // The broker does not have it, as the person's of this client's token.
        if (isTunnelError(error, "session lost")) gone = true;
        // What else the broker answers it would answer each; the agent keeps the
        // session. Another client's token may hold where this one's does not now, and
        // this one may hold later.
        else if (!isTunnelError(error, "sign-in needed")) {
          return driver.disconnected();
        }
      }
    }
    if (resumed === undefined || caller === undefined) {
      if (!gone) return driver.disconnected();
      this.#gone = true;
      return driver.lost();
    }
    if (driver.freed) return;
    const { stream_url, token } = resumed;
    if (typeof stream_url !== "string" || typeof token !== "string") {
      return driver.disconnected();
    }
    try {
      const socket = await openStream(caller, stream_url);
      if (driver.freed) return socket.close();
      driver.connect(socket, token);
    } catch {
      driver.disconnected();
    }
  }

  /** Resolves once it was ended on purpose, where it is being ended. */
  get closing(): Promise<void> | undefined {
    return this.#closing;
  }

  /**
   * Ends it on purpose: tells the agent, waits a little for it to know, and has the
   * broker end it.
   */
  async close(): Promise<void> {
    if (this.#closing === undefined) {
      let goodbye!: (said: Promise<void>) => void;
      // Closing the driver ends its streams, and the last of them may let go of the
      // session, which closes it again: by then it is closing.
      this.#closing = new Promise((resolve) => {
        goodbye = resolve;
      });
      try {
        this.#driver.close();
        goodbye(this.#goodbye());
      } catch (error) {
        // It is ended all the same; whoever waits for it learns why it was not cleanly.
        goodbye(
          this.#goodbye().then(() => {
            throw error;
          }),
        );
      }
    }
    return this.#closing;
  }

  /** Waits a little for the agent to know, lets go of the core and has the broker end it. */
  async #goodbye(): Promise<void> {
    await Promise.race([this.#over, sleep(GOODBYE)]);
    this.#driver.free();
    this.#ended();
    if (this.#gone) return;
    // Where no client can have it ended, its agent, where it holds the session's channel,
    // ends it once no client is heard for its `away`, and tells AWS
    // (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 1): AWS does not end one
    // that nothing crosses (fact 8).
    for (const caller of this.#inTurn()) {
      if (!(await terminate(caller, this.id))) return;
    }
  }

  /**
   * Has the agent hold a grant for a service, which a client asks for unless it holds
   * one. Another client asks for its own.
   */
  async granted(caller: Caller, service: string): Promise<void> {
    if (this.#driver.ended !== undefined) {
      throw new TunnelError("session lost", words(this.#driver.ended));
    }
    if (this.#driver.core.holdsGrant(service)) return;
    let asked = this.#granting.get(caller);
    if (asked === undefined) {
      asked = new Map();
      this.#granting.set(caller, asked);
    }
    let granting = asked.get(service);
    if (granting === undefined) {
      const ask = async () =>
        this.ask(caller, await caller.accessToken(), service);
      granting = ask().finally(() => {
        asked.delete(service);
        if (asked.size === 0) this.#granting.delete(caller);
      });
      asked.set(service, granting);
    }
    return granting;
  }

  /**
   * Asks the broker for a further grant as the person of a token, and gives it to the
   * agent, unless that holds one for the service.
   */
  async ask(caller: Caller, token: string, service: string): Promise<void> {
    const grant = await this.#fetch(service, caller, token);
    if (this.#driver.ended !== undefined) {
      throw new TunnelError("session lost", words(this.#driver.ended));
    }
    if (this.#driver.core.holdsGrant(service)) return;
    try {
      await this.#driver.furtherGrant(grant);
    } catch (error) {
      throw notTaken(error);
    }
  }

  /** A further grant for a service, as the person of a token, or of the caller's. */
  async #fetch(
    service: string,
    caller: Caller,
    token?: string,
  ): Promise<string> {
    const { grant } = await caller.callWith<{ grant: unknown }>(
      token ?? (await caller.accessToken()),
      "POST",
      "/grants",
      { session: this.id, service },
    );
    if (typeof grant !== "string") throw unusable();
    return grant;
  }

  /** Opens a stream of a use to a service that the agent holds a grant for. */
  open(use: Use, service: string): DriverStream {
    let stream: DriverStream;
    try {
      stream = this.#driver.open(service);
    } catch (error) {
      throw notTaken(error);
    }
    use.service = service;
    this.#uses.set(stream.id, use);
    return stream;
  }

  /** Those who have a stream to a service, each once. */
  #callers(service: string): Caller[] {
    const callers = new Set<Caller>();
    for (const use of this.#uses.values()) {
      if (use.service === service) callers.add(use.kept.user.caller);
    }
    return [...callers];
  }
}

/** A session that a client keeps, until it was used by nobody for too long. */
export class Kept {
  readonly session: Session;
  readonly user: User;
  readonly #idleLimit: number | null;
  /** Lets go of its hold, while it has one. */
  #release: (() => void) | undefined;
  /** How many of the client's streams there are, and how many there ever were. */
  uses = 0;
  #used = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    session: Session,
    user: User,
    idleLimit: number | null,
    release: () => void,
  ) {
    this.session = session;
    this.user = user;
    this.#idleLimit = idleLimit;
    this.#release = release;
    this.#unused();
  }

  /** Whether it was let go of, after which no stream uses it. */
  get isLetGo(): boolean {
    return this.#release === undefined;
  }

  /** Its session is over: its idle limit lets go of nothing. */
  stop(): void {
    clearTimeout(this.#timer);
  }

  /** Whether it can be used again. */
  get goesOn(): boolean {
    return this.#release !== undefined && !this.session.isOver;
  }

  /** Uses it for a stream, unless it was let go. */
  using(): Use | undefined {
    if (!this.goesOn) return undefined;
    this.uses += 1;
    this.#used += 1;
    clearTimeout(this.#timer);
    return new Use(this, this.session.hold(this.user.caller));
  }

  /** A use of it ended. */
  unused(): void {
    this.uses -= 1;
    if (this.uses > 0) return;
    if (this.user.closed) this.session.cap();
    this.#unused();
  }

  /** Lets it go, so that it ends when nobody else has it. */
  letGo(): void {
    const release = this.#release;
    if (release === undefined) return;
    this.#release = undefined;
    clearTimeout(this.#timer);
    this.session.letGo(this);
    release();
  }

  /** Lets it go once nobody has used it for too long. */
  #unused(): void {
    const limit = this.#idleLimit;
    if (limit === null || this.#release === undefined) return;
    const used = this.#used;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      if (this.uses === 0 && this.#used === used) this.letGo();
    }, limit);
    this.#timer.unref?.();
  }
}

/** The use of a session, as of one of its streams. */
export class Use {
  readonly kept: Kept;
  /** The service of its stream, once it has one. */
  service: string | undefined;
  #release: (() => void) | undefined;

  constructor(kept: Kept, release: () => void) {
    this.kept = kept;
    this.#release = release;
  }

  get session(): Session {
    return this.kept.session;
  }

  /** It ends. */
  release(): void {
    const release = this.#release;
    if (release === undefined) return;
    this.#release = undefined;
    this.kept.unused();
    release();
  }
}

function isStarted(started: unknown): started is Started {
  const it = started as Partial<Started> | null;
  return (
    typeof it === "object" &&
    it !== null &&
    typeof it.session === "string" &&
    typeof it.stream_url === "string" &&
    typeof it.token === "string" &&
    typeof it.grant === "string" &&
    typeof it.tunnel_key === "object" &&
    it.tunnel_key !== null
  );
}

/** How long a WebSocket to a session may take to open. */
const OPENING = 15_000;

/** How long a client that ends its session waits, at most, for the agent to know. */
const GOODBYE = 2_000;

const sleep = (millis: number) =>
  new Promise<void>((resolve) => setTimeout(resolve, millis).unref?.());

/** How long the broker may take to end a session. */
const TERMINATING = 5_000;

/** Opens the WebSocket at a session's stream address. */
async function openStream(
  caller: Caller,
  address: string,
): Promise<FrameSocket> {
  const wrong = (why: string) =>
    new TunnelError("broker unreachable", `${caller.origin} answered ${why}`);
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    throw wrong("no address of a session's stream");
  }
  // It is reached with TLS, unless it is on this machine, as its broker is.
  const here =
    url.protocol === "ws:" &&
    isThisMachine(caller.broker) &&
    isThisMachine(new URL(`http://${url.host}`));
  if (url.protocol !== "wss:" && !here) {
    throw wrong(
      url.protocol === "ws:"
        ? "an address of a session's stream that has no TLS"
        : "no address of a session's stream",
    );
  }
  const socket = new WebSocket(url);
  socket.binaryType = "arraybuffer";
  await new Promise<void>((resolve, reject) => {
    const failed = (why: string) => {
      clearTimeout(timer);
      try {
        socket.close();
      } catch {}
      reject(new TunnelError("session lost", `its stream ${why}`));
    };
    const timer = setTimeout(() => failed("did not open in time"), OPENING);
    socket.addEventListener("open", () => {
      clearTimeout(timer);
      resolve();
    });
    socket.addEventListener("error", () => failed("cannot be reached"));
  });
  return socket as unknown as FrameSocket;
}

/**
 * Has the broker end a session, as far as that can be done, and says whether the
 * client's sign-in did not hold, where another client's may.
 */
export async function terminate(
  caller: Caller,
  session: string,
): Promise<boolean> {
  try {
    await Promise.race([
      caller.call("POST", "/terminate", { session }),
      sleep(TERMINATING),
    ]);
    return false;
  } catch (error) {
    // What else the broker answers it would answer each, and one that ended is ended.
    return isTunnelError(error, "sign-in needed");
  }
}

/** Why the agent did not let the client in. */
function ended(event: Extract<CoreEvent, { type: "ended" }>): TunnelError {
  switch (event.name) {
    case "refused":
      return TunnelError.refused(refusal(event.reason ?? "service_unknown"));
    case "tunnel offline":
      return new TunnelError("tunnel offline", "its agent does not answer");
    case "broker unreachable":
      return unusable();
    default:
      return new TunnelError("session lost", words(event.why));
  }
}

/** Why the core did not take a call. */
function notTaken(error: unknown): Error {
  if (!(error instanceof CallError)) return error as Error;
  switch (error.kind) {
    // As the agent would say of a grant.
    case "unsupported":
      return TunnelError.refused("protocol unsupported");
    case "unusable_grant":
      return unusable();
    case "too_many_streams":
      return new TunnelError(
        "too many streams",
        "the session to the tunnel can have no more at once",
      );
    default:
      return new TunnelError("session lost", error.message);
  }
}

function unusable(): TunnelError {
  return new TunnelError(
    "broker unreachable",
    "the broker gave a grant that cannot be used",
  );
}
