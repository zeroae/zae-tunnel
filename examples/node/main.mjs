#!/usr/bin/env node
// `node main.mjs <BROKER> <TUNNEL> <SERVICE> <BYTES>`, where the service is an app
// that sends back what it gets, as the test app's `echo` does.
//
// It lists the tunnel's services, opens a port of this machine to the service with
// `Client.listen` and sends so many bytes of the test app's content through a
// connection to it, then opens a stream to the service with `Client.connect` and sends
// as many through that. Both are in one session to the tunnel. It prints what came back,
// and exits with 1 when that is not what it sent.
//
// It asks the command line for each access token, as `zae-tunnel auth token <BROKER>`, of
// the sign-in that `zae-tunnel auth login <BROKER>` made (token.mjs), so `zae-tunnel` is on
// the PATH. What fails is printed by the name of its error, and the program exits with 1.
import { createHash } from "node:crypto";
import { connect as tcp } from "node:net";
import { Client } from "@zeroae/zae-tunnel";
import { commandLineToken } from "./token.mjs";

const USAGE = "usage: node main.mjs <BROKER> <TUNNEL> <SERVICE> <BYTES>";

/** The test app's content: the numbers 0, 1, 2 and on, each as eight bytes. */
function content(count) {
  const bytes = Buffer.alloc(Math.ceil(count / 8) * 8);
  for (let n = 0; n < bytes.length / 8; n += 1) {
    bytes.writeBigUInt64LE(BigInt(n), n * 8);
  }
  return bytes.subarray(0, count);
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** Sends the bytes through a connection, ends it, and gives what came back. */
function echo(connection, bytes) {
  return new Promise((resolve, reject) => {
    const back = [];
    connection.on("data", (chunk) => back.push(chunk));
    connection.on("end", () => resolve(Buffer.concat(back)));
    connection.on("error", reject);
    connection.end(bytes);
  });
}

function shown(how, sent, back) {
  const same = back.length === sent.length && sha256(back) === sha256(sent);
  console.log(
    `${how}: ${back.length} bytes echoed, the same: ${same ? "yes" : "no"}`,
  );
  return same;
}

async function main([broker, tunnel, service, count, ...rest]) {
  const bytes = Number(count);
  if (
    rest.length > 0 ||
    !service ||
    !Number.isSafeInteger(bytes) ||
    bytes < 0
  ) {
    console.error(USAGE);
    return 2;
  }
  const payload = content(bytes);
  const client = new Client(broker, commandLineToken(broker));
  try {
    const listed = (await client.tunnels()).find(({ name }) => name === tunnel);
    const services = listed?.services.map(({ name }) => name) ?? [];
    console.log(`${tunnel}: ${services.join(", ")}`);

    // A port of this machine, for software that cannot open a stream itself.
    const listener = await client.listen(tunnel, service, {
      onError: (error) => connection.destroy(error),
    });
    console.log(`listening at ${listener.host}:${listener.port}`);
    const connection = tcp({
      host: listener.host,
      port: listener.port,
      allowHalfOpen: true,
    });
    let same = shown(
      "through the port",
      payload,
      await echo(connection, payload),
    );
    await listener.close();

    // A stream, in the same session.
    const stream = await client.connect(tunnel, service);
    same =
      shown("through a stream", payload, await echo(stream, payload)) && same;
    return same ? 0 : 1;
  } finally {
    await client.close();
  }
}

process.exitCode = await main(process.argv.slice(2)).catch((error) => {
  console.error(String(error));
  return 1;
});
