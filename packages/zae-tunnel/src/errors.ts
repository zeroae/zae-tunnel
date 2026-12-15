// The errors of every client, under the same names in every language
// (crates/zae-tunnel-client/src/error.rs).

import type { RefusalName } from "./core.js";

/** The names of the errors, as every client has them. */
export const ERROR_NAMES = [
  "sign-in needed",
  "broker unreachable",
  "sign-out incomplete",
  "name taken",
  "invalid name",
  "cap reached",
  "busy",
  "tunnel offline",
  "no such service",
  "refused",
  "port unavailable",
  "too many streams",
  "session lost",
] as const;

export type ErrorName = (typeof ERROR_NAMES)[number];

/** Why the agent refuses a client, or a stream of its. */
export type Refusal =
  | "grant expired"
  | "service unknown"
  | "service not allowed"
  | "protocol unsupported";

/** A refusal, in the words a person reads. */
export const refusal = (name: RefusalName): Refusal =>
  name.replaceAll("_", " ") as Refusal;

/**
 * An error of the client's, by its name, with its reason in words for a person. It
 * prints as Rust's does: `session lost: the session is gone`. None holds a token.
 *
 * Two of the broker's refusals to start a session are for a limit, and an app tells
 * them apart by name. Neither started a session, so neither is paid for:
 *
 * - `cap reached`: the person, or the deployment, has had as much as the deployment's
 *   owner allows: as many live sessions as a person may have at once, or as many
 *   starts as a person or the whole deployment may make in a day. The reason says
 *   which. {@link TunnelError.retryAfter | retryAfter} is how many seconds to wait
 *   before asking again; until then, asking gets the same answer, unless the cap is on
 *   live sessions and one of the person's sessions ended meanwhile. An app waits that
 *   long, or tells its person, who can end a session elsewhere when the cap is on live
 *   sessions. It is a limit that the deployment's owner set and can raise.
 * - `busy`: AWS starts no more sessions in the account for now: its published quota
 *   allows only a few to start each second in an account and region, whoever asks. It
 *   is not the deployment's cap, and it passes in seconds. An app asks again: the
 *   client waits before its next start to the tunnel, a second at first and longer
 *   each time up to a minute, so asking again at once does not loop.
 *
 * `broker unreachable` is neither: the broker could not be asked, or answered
 * something else.
 */
export class TunnelError extends Error {
  /** The error's name, the same in every language. */
  override readonly name: ErrorName;
  /** The agent's reason, of a `refused` error. */
  readonly refusal?: Refusal;
  /**
   * How many seconds to wait before asking again, as the broker said it, of a `cap
   * reached` error.
   */
  readonly retryAfter?: number;

  constructor(
    name: ErrorName,
    reason: string,
    more: { refusal?: Refusal; retryAfter?: number } = {},
  ) {
    super(reason);
    this.name = name;
    if (more.refusal !== undefined) this.refusal = more.refusal;
    if (more.retryAfter !== undefined) this.retryAfter = more.retryAfter;
  }

  /**
   * A `refused` error, with the agent's reason. One for want of a shared encryption
   * protocol says which end to update.
   */
  static refused(reason: Refusal): TunnelError {
    const words =
      reason === "protocol unsupported" ? `${reason}: ${UNSHARED}` : reason;
    return new TunnelError("refused", words, { refusal: reason });
  }
}

/**
 * Which end to update, where the client and the tunnel's agent share no encryption
 * protocol. A client offers each that it has, and has the first, which every agent has
 * spoken since the first release and stops speaking only where its tunnel requires
 * another (ADR-0003-001, decisions 9 and 11). So the tunnel requires one that the client
 * lacks, as the Rust client says (crates/zae-tunnel-client/src/error.rs).
 */
const UNSHARED =
  "the tunnel requires an encryption protocol that this client does not have: update this client";

/** Whether an error is the client's, of this name. */
export const isTunnelError = (
  error: unknown,
  name?: ErrorName,
): error is TunnelError =>
  error instanceof TunnelError && (name === undefined || error.name === name);

/**
 * The words of another server's error, for a person to read. What RFC 6749 does not
 * allow in them is left out.
 */
export function words(error: string, description?: string): string {
  const allowed = (text: string) =>
    [...text]
      .filter((c) => c >= " " && c <= "~" && c !== '"' && c !== "\\")
      .slice(0, 200)
      .join("");
  return description === undefined
    ? allowed(error)
    : `${allowed(error)}: ${allowed(description)}`;
}
