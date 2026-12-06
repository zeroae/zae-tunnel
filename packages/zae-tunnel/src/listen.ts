// A port of this machine that leads to a service (crates/zae-tunnel-client/src/listen.rs).

import type { Server, Socket } from "node:net";
import type { Target } from "./client.js";
import { isTunnelError, TunnelError } from "./errors.js";
import type { TunnelStream } from "./stream.js";

/** How a listener listens. */
export interface ListenOptions {
  /** The port, in place of one that the system picks. */
  port?: number;
  /**
   * The address of the machine's to listen at, in place of `127.0.0.1`. At any but a
   * loopback address, whoever reaches the machine over the network can use the port.
   */
  host?: string;
  /**
   * Called with the error that ends a connection, which is then reset. What an app on
   * the device does to a connection of its own, such as break it off, is no error: it is
   * done to the connection here too.
   */
  onError?: (error: TunnelError) => void;
}

/** A port of this machine that leads to a service, until it is closed. */
export interface Listener {
  /** Where it listens. */
  readonly host: string;
  readonly port: number;
  /** Takes no more connections. What was connected before goes on. */
  close(): Promise<void>;
}

/** Listens for connections to a service, each of which gets a stream of its own. */
export async function listen(
  target: Target,
  options: ListenOptions,
  open: (target: Target) => Promise<TunnelStream>,
): Promise<Listener> {
  const { createServer } = await import("node:net");
  const host = options.host ?? "127.0.0.1";
  const port = options.port ?? 0;
  const onError = options.onError ?? (() => {});
  const server: Server = createServer({ allowHalfOpen: true }, (connection) =>
    serve(connection, () => open(target), onError),
  );
  await new Promise<void>((resolve, reject) => {
    const failed = (error: Error) => {
      const at = host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;
      reject(new TunnelError("port unavailable", `${at}: ${error.message}`));
    };
    server.once("error", failed);
    server.listen({ host, port, exclusive: true }, () => {
      server.off("error", failed);
      resolve();
    });
  });
  // A connection that could not be taken, as when the process is out of file
  // descriptors, is that connection's loss alone: the port stays.
  server.on("error", () => {});
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new TunnelError("port unavailable", `${host}: no address`);
  }
  let closing: Promise<void> | undefined;
  return {
    host: address.address,
    port: address.port,
    close() {
      closing ??= new Promise((resolve) => server.close(() => resolve()));
      return closing;
    },
  };
}

/** Carries a connection over a stream of its own, and closes it. */
async function serve(
  connection: Socket,
  open: () => Promise<TunnelStream>,
  onError: (error: TunnelError) => void,
): Promise<void> {
  // What it sends waits in it meanwhile.
  connection.pause();
  connection.on("error", () => {});
  let stream: TunnelStream;
  try {
    stream = await open();
  } catch (error) {
    // An app is not to take this for an answer.
    connection.resetAndDestroy();
    if (error instanceof TunnelError) onError(error);
    return;
  }
  if (connection.destroyed) {
    stream.destroy();
    return;
  }
  stream.on("error", (error) => {
    connection.resetAndDestroy();
    if (isTunnelError(error)) onError(error);
  });
  // What comes in for a connection that is gone is for nobody, whatever it sent.
  connection.on("close", () => stream.destroy());
  connection.pipe(stream);
  stream.pipe(connection);
}
