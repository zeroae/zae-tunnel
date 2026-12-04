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
  "no such mapping",
  "refused",
  "port unavailable",
  "too many streams",
  "session lost",
] as const;

export type ErrorName = (typeof ERROR_NAMES)[number];

/** Why the agent refuses a client, or a stream of its. */
export type Refusal =
  | "grant expired"
  | "mapping unknown"
  | "mapping not allowed"
  | "protocol unsupported";

/** A refusal, in the words a person reads. */
export const refusal = (name: RefusalName): Refusal =>
  name.replaceAll("_", " ") as Refusal;

/**
 * An error of the client's, by its name, with its reason in words for a person. It
 * prints as Rust's does: `session lost: the session is gone`. None holds a token.
 */
export class TunnelError extends Error {
  /** The error's name, the same in every language. */
  override readonly name: ErrorName;
  /** The agent's reason, of a `refused` error. */
  readonly refusal?: Refusal;
  /** How many seconds to wait before asking again, of a `cap reached` error. */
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

  /** A `refused` error, with the agent's reason. */
  static refused(reason: Refusal): TunnelError {
    return new TunnelError("refused", reason, { refusal: reason });
  }
}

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
