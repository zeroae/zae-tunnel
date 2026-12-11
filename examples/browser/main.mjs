// The page: it signs its person in with PKCE and an ordinary redirect, then reaches
// the test app's `http` service on a device through the `fetch` and `WebSocket` stand-ins.
//
// It holds a WebSocket to the app's `/websocket` from the start to the end, and
// meanwhile receives so many bytes of the test app's content from `GET /source/<count>`
// and sends as many to `POST /sink`, with their checksums compared and their rates
// recorded. The settings live in the tab's sessionStorage, as the sign-in does, since the
// sign-in sends the person away and back.
import { Client, PageSignIn } from "@zeroae/zae-tunnel";

const SETTINGS = "zae-tunnel example settings";
const form = document.getElementById("settings");
const log = document.getElementById("log");

const say = (line) => {
  log.textContent += `${line}\n`;
};

/** The test app's content: the numbers 0, 1, 2 and on, each as eight bytes. */
function content(count) {
  const bytes = new Uint8Array(Math.ceil(count / 8) * 8);
  const view = new DataView(bytes.buffer);
  for (let n = 0; n < bytes.length / 8; n += 1) {
    view.setBigUint64(n * 8, BigInt(n), true);
  }
  return bytes.subarray(0, count);
}

async function sha256(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** All of a body, read as it streams in. */
async function whole(body, count) {
  const bytes = new Uint8Array(count);
  let at = 0;
  for (const reader = body.getReader(); ; ) {
    const { value, done } = await reader.read();
    if (done) break;
    if (at + value.length > count)
      throw new Error("more came than was asked for");
    bytes.set(value, at);
    at += value.length;
  }
  return bytes.subarray(0, at);
}

const rate = (count, millis) => Math.round(count / (millis / 1000));

/** Sends a text message over the WebSocket, and says whether it came back. */
function echoes(socket, text) {
  return new Promise((resolve) => {
    socket.addEventListener(
      "message",
      (event) => resolve(event.data === text),
      {
        once: true,
      },
    );
    socket.send(text);
  });
}

/**
 * Runs the example and says what it found: whether all held, and the rates, in bytes a
 * second. A failure is printed by the name of its error.
 */
async function run({ broker, tunnel, service, bytes }, signIn) {
  const result = { ok: false };
  const client = new Client(broker, signIn.accessToken);
  try {
    const { fetch, WebSocket } = client.service(tunnel, service);

    // A WebSocket, held through what follows.
    const socket = new WebSocket("/websocket");
    await new Promise((resolve, reject) => {
      socket.addEventListener("open", resolve, { once: true });
      socket.addEventListener("error", (event) => reject(event.error), {
        once: true,
      });
    });
    const first = await echoes(socket, "hello from the page");
    say(`WebSocket open, echoed: ${first ? "yes" : "no"}`);

    const expected = content(bytes);
    const checksum = await sha256(expected);

    let began = performance.now();
    const response = await fetch(`/source/${bytes}`);
    const received = await whole(response.body, bytes);
    const receivedIn = performance.now() - began;
    const receivedSame =
      response.status === 200 &&
      received.length === bytes &&
      (await sha256(received)) === checksum;
    result.receivedBytesPerSecond = rate(received.length, receivedIn);
    say(
      `received ${received.length} bytes in ${(receivedIn / 1000).toFixed(2)} s: ${result.receivedBytesPerSecond} bytes a second, checksum matches: ${receivedSame ? "yes" : "no"}`,
    );

    began = performance.now();
    const sink = await fetch("/sink", { method: "POST", body: expected });
    const report = await sink.text();
    const sentIn = performance.now() - began;
    const sentSame = report === `${bytes} ${checksum}\n`;
    result.sentBytesPerSecond = rate(bytes, sentIn);
    say(
      `sent ${bytes} bytes in ${(sentIn / 1000).toFixed(2)} s: ${result.sentBytesPerSecond} bytes a second, checksum matches: ${sentSame ? "yes" : "no"}`,
    );

    const last = await echoes(socket, "hello again");
    const held = socket.readyState === WebSocket.OPEN && last;
    say(`the WebSocket was held through the transfers: ${held ? "yes" : "no"}`);
    const closed = new Promise((resolve) =>
      socket.addEventListener("close", resolve, { once: true }),
    );
    socket.close(1000, "done");
    await closed;

    result.ok = first && receivedSame && sentSame && held;
  } catch (error) {
    say(String(error));
    result.error = String(error);
  } finally {
    // Ends the session at once, rather than 30 minutes after its last stream.
    await client.close();
  }
  return result;
}

function settings() {
  const data = new FormData(form);
  return {
    broker: String(data.get("broker")),
    client: String(data.get("client")),
    tunnel: String(data.get("tunnel")),
    service: String(data.get("service")),
    bytes: Number(data.get("bytes")),
  };
}

/**
 * The page's sign-in at a broker. PROTOTYPE (issue #352): with the URL of the page's
 * own client ID metadata document, where the page was given one, which is its client id
 * at a broker whose issuer takes such documents and that names no client of its own.
 */
const signInAt = ({ broker, client }) =>
  new PageSignIn(broker, client ? { clientDocument: client } : {});

// Settings from the page's address, or kept from before the sign-in. The broker is
// never taken from the address, and nor is the page's client document: a link of
// somebody else's would have the person sign in through a broker of theirs, which then
// holds the code that the user pool sends back here (OAuth's mix-up, RFC 9700,
// section 4.4).
const here = new URL(location.href);
const kept = JSON.parse(sessionStorage.getItem(SETTINGS) ?? "{}");
for (const name of ["broker", "client", "tunnel", "service", "bytes"]) {
  const value =
    (name === "broker" || name === "client"
      ? null
      : here.searchParams.get(name)) ?? kept[name];
  if (value !== undefined && value !== null) form.elements[name].value = value;
}

let signIn;
try {
  if (form.elements.broker.value) {
    signIn = signInAt(settings());
    if (await signIn.complete()) say("signed in");
  }
} catch (error) {
  say(String(error));
}
document.getElementById("run").disabled = !signIn?.signedIn;
document.getElementById("sign-out").disabled = !signIn?.signedIn;

/** Sends the person to sign in. The page goes away, and comes back. */
window.signIn = async () => {
  sessionStorage.setItem(SETTINGS, JSON.stringify(settings()));
  signIn = signInAt(settings());
  await signIn.signIn();
};

/**
 * Signs the person out. At a 0.1.x broker the page goes to the user pool's sign-out
 * page and comes back; at a broker that names an issuer it stays.
 */
window.signOut = async () => {
  try {
    await signIn.signOut();
    say("signed out");
  } finally {
    document.getElementById("run").disabled = true;
    document.getElementById("sign-out").disabled = true;
  }
};

/** Runs the example, as the Run button does. */
window.runExample = () => run(settings(), signIn);

document.getElementById("sign-in").addEventListener("click", () => {
  window.signIn().catch((error) => say(String(error)));
});
document.getElementById("sign-out").addEventListener("click", () => {
  window.signOut().catch((error) => say(String(error)));
});
form.addEventListener("submit", (event) => {
  event.preventDefault();
  window.runExample();
});
window.exampleReady = true;
