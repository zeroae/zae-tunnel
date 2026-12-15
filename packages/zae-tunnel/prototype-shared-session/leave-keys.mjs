// Which ways of leaving a page fire `navigate` before it goes, and does a page with a SharedWorker and a held Web Lock go into the back/forward cache?
import http from "node:http";
import { chromium } from "playwright-core";

let events = [];
const PAGE = `<!doctype html><title>p</title><body><a id=same href="/two">same</a><a id=other href="OTHER/x">other</a><a id=blank target=_blank href="/two">blank</a><a id=hash href="#h">h</a><a id=dl download href="/file">dl</a><form id=f action="/two"><button>go</button></form><script>
const say=(o)=>navigator.sendBeacon("/log",JSON.stringify(o));
if(new URL(location).searchParams.has("hold")){const w=new SharedWorker("/w.js");w.port.start();navigator.locks.request("t"+Math.random(),()=>new Promise(()=>{}))}
navigation.addEventListener("navigate",(e)=>say({navigate:e.navigationType,user:e.userInitiated,same:e.destination.sameDocument,dl:e.downloadRequest!==null,to:e.destination.url.replace(location.origin,"O")}));
addEventListener("pagehide",(e)=>say({pagehide:true,persisted:e.persisted}));
addEventListener("pageshow",(e)=>say({pageshow:true,persisted:e.persisted,why:performance.getEntriesByType("navigation")[0].notRestoredReasons?.reasons?.map(r=>r.reason)}));
</script>`;
const make = () =>
  new Promise((r) => {
    const s = http.createServer((q, a) => {
      let b = "";
      q.on("data", (d) => (b += d));
      q.on("end", () => {
        if (q.url === "/log") {
          events.push(JSON.parse(b));
          return a.end();
        }
        if (q.url === "/w.js")
          return a
            .writeHead(200, { "content-type": "text/javascript" })
            .end("onconnect=()=>{}");
        if (q.url === "/file")
          return a
            .writeHead(200, { "content-disposition": "attachment" })
            .end("x");
        a.writeHead(200, { "content-type": "text/html" }).end(
          PAGE.replace("OTHER", other),
        );
      });
    });
    s.listen(0, "127.0.0.1", () => r(s));
  });
let other = "";
const s2 = await make();
other = `http://127.0.0.1:${s2.address().port}`;
const s1 = await make();
const O = `http://127.0.0.1:${s1.address().port}`;
const b = await chromium.launch({
  headless: false,
  ignoreDefaultArgs: ["--disable-back-forward-cache"],
});
const ctx = await b.newContext();
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const run = async (name, act, hold = "") => {
  const p = await ctx.newPage();
  await p.goto(`${O}/one${hold}`);
  await wait(300);
  events = [];
  await act(p);
  await wait(900);
  console.log(
    name.padEnd(42),
    JSON.stringify(events.filter((e) => !e.pageshow)),
  );
  await p.close().catch(() => {});
  await wait(200);
};

const { execFileSync } = await import("node:child_process");
const key = (k) =>
  execFileSync("python3", [new URL("./key.py", import.meta.url).pathname, k]);
await run("F5, pressed", async (p) => {
  await p.bringToFront();
  await p.mouse.click(400, 400);
  await wait(300);
  key("F5");
});
await run("Ctrl+R, pressed", async (p) => {
  await p.bringToFront();
  await p.mouse.click(400, 400);
  await wait(300);
  key("Control_L+r");
});
await run("Ctrl+W, pressed", async (p) => {
  await p.bringToFront();
  await p.mouse.click(400, 400);
  await wait(300);
  key("Control_L+w");
});
for (const hold of ["", "?hold"]) {
  const p = await ctx.newPage();
  await p.goto(`${O}/one${hold}`);
  await wait(300);
  events = [];
  await p.click("#same");
  await wait(700);
  const q = await ctx.newPage();
  await q.goto(`${O}/q`);
  console.log(
    "locks while it is away:",
    await q.evaluate(async () =>
      (await navigator.locks.query()).held.map((l) => l.name),
    ),
  );
  await q.close();
  await p.evaluate(() => history.back()).catch(() => {});
  await wait(1000);
  console.log(`there and back${hold}`.padEnd(42), JSON.stringify(events));
  await p.close().catch(() => {});
}
await b.close();
s1.closeAllConnections();
s1.close();
s2.closeAllConnections();
s2.close();
