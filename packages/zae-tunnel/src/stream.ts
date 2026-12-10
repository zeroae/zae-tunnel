// A stream to a service of a tunnel, as Node's duplex stream
// (crates/zae-tunnel-client/src/connect.rs).

import { Duplex } from "node:stream";
import type { Encryption } from "./core.js";
import type { DriverStream } from "./driver.js";

/**
 * One stream of bytes to an app on a device, which a program reads and writes as a
 * connection of its own. What crosses the network is encrypted, and only the device can
 * read it.
 *
 * Its two ways end apart, as a socket's do with `allowHalfOpen`: `end()` says that this
 * end sends no more, and the app's answer can still be read to its end. It is destroyed
 * with a {@link TunnelError} where there is a name for what happened: `refused` where the
 * agent refuses the service or closes the stream as its grant ran out, and `session
 * lost`. Destroyed by the program, what it wrote still goes out.
 */
export class TunnelStream extends Duplex {
  #stream: DriverStream;
  #reading = false;
  #pending:
    | { bytes: Uint8Array; done: (error?: Error | null) => void }
    | undefined;

  constructor(stream: DriverStream) {
    super({ allowHalfOpen: true });
    this.#stream = stream;
    stream.onChange = () => this.#changed();
  }

  #changed(): void {
    this.#pull();
    this.#flush();
    const over = this.#stream.isOver;
    if (over !== undefined && !this.destroyed) {
      // What came in before is read first, where it can be.
      if (this.#pending !== undefined) {
        const { done } = this.#pending;
        this.#pending = undefined;
        done(over);
      }
    }
  }

  /**
   * How its session is encrypted: the encryption protocol's name, and whether it has a
   * hybrid key exchange. A client has no setting that requires one, so a program that
   * needs it reads this before it writes anything.
   */
  get encryption(): Encryption {
    return this.#stream.encryption as Encryption;
  }

  override _read(): void {
    this.#reading = true;
    this.#pull();
  }

  #pull(): void {
    while (this.#reading && !this.destroyed) {
      let read: Uint8Array | "waiting" | "ended";
      try {
        read = this.#stream.read();
      } catch (error) {
        this.#reading = false;
        this.destroy(error as Error);
        return;
      }
      if (read === "waiting") return;
      if (read === "ended") {
        this.#reading = false;
        this.push(null);
        return;
      }
      this.#reading = this.push(read);
    }
  }

  override _write(
    chunk: Uint8Array,
    _encoding: BufferEncoding,
    done: (error?: Error | null) => void,
  ): void {
    this.#pending = { bytes: chunk, done };
    this.#flush();
  }

  #flush(): void {
    while (this.#pending !== undefined) {
      const { bytes, done } = this.#pending;
      let taken: number;
      try {
        taken = this.#stream.write(bytes);
      } catch (error) {
        this.#pending = undefined;
        done(error as Error);
        return;
      }
      if (taken === 0) return;
      if (taken === bytes.length) {
        this.#pending = undefined;
        done();
        return;
      }
      this.#pending = { bytes: bytes.subarray(taken), done };
    }
  }

  override _final(done: (error?: Error | null) => void): void {
    try {
      this.#stream.finish();
      done();
    } catch (error) {
      done(error as Error);
    }
  }

  override _destroy(
    error: Error | null,
    done: (error?: Error | null) => void,
  ): void {
    this.#pending?.done(error ?? new Error("the stream was destroyed"));
    this.#pending = undefined;
    this.#stream.release();
    done(error);
  }
}
