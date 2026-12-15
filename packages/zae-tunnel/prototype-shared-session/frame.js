// PROTOTYPE. The script of the service's document in a frame: it opens the event stream and
// says in the document what the frame is and what it can reach.
const facts = {};
const panel = document.getElementById("panel");
let ticks = 0;
let stream = "CONNECTING";
const show = () => {
  panel.textContent = [...Object.entries(facts).map(([k, v]) => `${k}: ${v}`), `event stream: ${stream}, ${ticks} ticks`].join("\n");
};
const attempt = (name, f) => {
  try {
    facts[name] = String(f());
  } catch (error) {
    facts[name] = `${error.name}`;
  }
};
attempt("origin", () => self.origin);
attempt("location", () => location.href);
attempt("controlled by", () => (navigator.serviceWorker.controller ? new URL(navigator.serviceWorker.controller.scriptURL).pathname : "no worker"));
attempt("parent.document", () => `readable, title "${parent.document.title}"`);
attempt("sessionStorage", () => sessionStorage.getItem("marker") ?? "readable, no marker");
attempt("localStorage", () => localStorage.getItem("marker") ?? "readable, no marker");
try {
  const source = new EventSource("events?mode=tick&who=frame");
  source.onopen = () => ((stream = "OPEN"), show());
  source.onmessage = () => ((ticks += 1), show());
  source.onerror = () => ((stream = ["CONNECTING", "OPEN", "CLOSED"][source.readyState]), show());
} catch (error) {
  stream = error.name;
}
document.getElementById("pic").addEventListener("load", () => ((facts["<img>"] = "loaded"), show()));
document.getElementById("pic").addEventListener("error", () => ((facts["<img>"] = "error"), show()));

/** Asks the SharedWorker at `url` for its state. */
const askShared = (url) =>
  new Promise((resolve) => {
    try {
      const it = new SharedWorker(url, { type: "module" });
      it.onerror = () => resolve("failed to start");
      it.port.onmessage = ({ data }) => resolve(`connected: SharedWorker ${data.state.shared}, ${data.state.open.length} streams open`);
      it.port.postMessage({ type: "state", ask: 1 });
      setTimeout(() => resolve("no answer in 3 s"), 3000);
    } catch (error) {
      resolve(error.name);
    }
  });
(async () => {
  // The URL the page's own tabs use, which carries the broker and the token: read off the
  // parent where the parent can be read.
  let url;
  try {
    url = parent.p.workerUrl;
  } catch {}
  facts["SharedWorker at the page's URL"] = url ? await askShared(url) : "the URL cannot be read off the parent";
  facts["SharedWorker at /shared.js, no query"] = await askShared("/shared.js");
  try {
    const registration = await Promise.race([navigator.serviceWorker.getRegistration("/"), new Promise((r) => setTimeout(() => r("no answer in 3 s"), 3000))]);
    facts["SW registration"] = typeof registration === "string" ? registration : registration ? `readable, scope ${new URL(registration.scope).pathname}, unregister is a ${typeof registration.unregister}` : "none";
  } catch (error) {
    facts["SW registration"] = error.name;
  }
  show();
  window.factsDone = true;
})();
show();
window.facts = facts;
window.frameTicks = () => ticks;
