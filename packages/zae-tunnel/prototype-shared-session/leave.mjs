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
await run("browser's reload", (p) => p.reload());
await run("location.reload()", (p) => p.evaluate(() => location.reload()));
await run("link, same origin", (p) => p.click("#same"));
await run("link, another site", (p) => p.click("#other"));
await run("link, new tab", (p) => p.click("#blank"));
await run("form GET, same origin", (p) => p.click("button"));
await run("location.href = same origin", (p) =>
  p.evaluate(() => {
    location.href = "/two";
  }),
);
await run("address bar, same origin", (p) => p.goto(`${O}/two`));
await run("address bar, another site", (p) => p.goto(`${other}/x`));
await run("link to #hash", (p) => p.click("#hash"));
await run("download link", (p) => p.click("#dl"));
await run("tab closed", (p) => p.close({ runBeforeUnload: true }));
await b.close();
s1.closeAllConnections();
s1.close();
s2.closeAllConnections();
s2.close();
