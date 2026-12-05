// What moves the bytes between a stream of a session and the HTTP or the WebSocket
// that it carries, which do no I/O of their own (crates/zae-tunnel-http).

import type { DriverStream } from "./driver.js";

/** What a stream carries. */
export interface Carried {
  /** The bytes to write to the stream. */
  toSend(): Uint8Array;
  sent(count: number): void;
  /** Takes what fits of the bytes read from the stream, and says how many. */
  receive(bytes: Uint8Array): number;
  receiveEnd(): void;
}

/** What the carrier's owner does at each step. */
export interface Steps {
  /** Gives the carried more to send, where there is more. */
  fill(): void;
  /**
   * Takes what came in, and says whether it can take more: `false` holds what comes
   * in where it is, until the owner calls {@link Carrier.pump} again.
   */
  take(): boolean;
  /** The stream failed, or a step threw. Nothing is done after. */
  failed(error: unknown): void;
}

const EMPTY: Uint8Array = new Uint8Array(0);

/** Moves the bytes, whenever the stream or the owner has more. */
export class Carrier {
  readonly stream: DriverStream;
  #carried: Carried;
  #steps: Steps;
  /** What was read from the stream and not taken yet. */
  #unread: Uint8Array = EMPTY;
  #ended = false;
  #stopped = false;
  #pumping = false;
  #again = false;

  constructor(stream: DriverStream, carried: Carried, steps: Steps) {
    this.stream = stream;
    this.#carried = carried;
    this.#steps = steps;
    stream.onChange = () => this.pump();
  }

  /** Moves what can be moved now. */
  pump(): void {
    if (this.#stopped) return;
    // A step that calls back in asks for another round.
    if (this.#pumping) {
      this.#again = true;
      return;
    }
    this.#pumping = true;
    try {
      do {
        this.#again = false;
        this.#round();
      } while (this.#again && !this.#stopped);
    } catch (error) {
      this.stop();
      this.#steps.failed(error);
    } finally {
      this.#pumping = false;
    }
  }

  #round(): void {
    const carried = this.#carried;
    for (;;) {
      let moved = false;
      this.#steps.fill();
      for (let bytes = carried.toSend(); bytes.length > 0; ) {
        const count = this.stream.write(bytes);
        if (count === 0) break;
        carried.sent(count);
        moved = true;
        bytes = count < bytes.length ? bytes.subarray(count) : carried.toSend();
      }
      if (this.#stopped || !this.#steps.take() || this.#stopped) return;
      if (this.#unread.length === 0 && !this.#ended) {
        const read = this.stream.read();
        if (read === "ended") {
          this.#ended = true;
          carried.receiveEnd();
          moved = true;
        } else if (read !== "waiting") {
          this.#unread = read;
        }
      }
      if (this.#unread.length > 0) {
        const count = carried.receive(this.#unread);
        this.#unread = this.#unread.subarray(count);
        moved ||= count > 0;
      }
      if (!moved) return;
    }
  }

  /** Does nothing more. */
  stop(): void {
    this.#stopped = true;
    this.stream.onChange = () => {};
  }
}
