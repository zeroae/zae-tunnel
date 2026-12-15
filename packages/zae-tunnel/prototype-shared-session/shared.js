// PROTOTYPE. The SharedWorker that holds the one session. It imports the package's browser
// build by URL: a worker takes no import map.
import { Client } from "/dist/browser.js";
import { createHolder } from "/holder.js";

const params = new URL(location.href).searchParams;
const me = Math.random().toString(36).slice(2, 8);
const client = new Client(params.get("broker"), () => params.get("token"), {
  // There is no `document` here, so the package's default would be no idle limit.
  idleLimit: Number(params.get("idle") ?? 30 * 60_000),
});
const report = new WebSocket(`${location.origin.replace("http", "ws")}/report?from=shared&id=${me}`);
const queued = [];
const tell = (event, more = {}) => {
  const text = JSON.stringify({ event, ...more });
  if (report.readyState === 1) report.send(text);
  else queued.push(text);
};
report.onopen = () => queued.splice(0).forEach((t) => report.send(t));
tell("shared-start", { hasDocument: typeof document, defaultIdleLimit: new Client(params.get("broker"), () => "").idleLimit, idleLimit: client.idleLimit });

const holder = createHolder({ client, me, tell });

self.onconnect = ({ ports: [tab] }) => {
  tell("shared-connect");
  tab.onmessage = async ({ data, ports }) => {
    if (data.type === "sw-port") holder.swPort(ports[0]);
    else if (data.type === "state") tab.postMessage({ type: "state", ask: data.ask, state: await holder.state() });
    else if (data.type === "ping-ports") tab.postMessage({ type: "state", ask: data.ask, state: await holder.pingPorts() });
  };
  tab.start();
};
