// PROTOTYPE, throwaway (#475): a PDF in a frame and in a tab, confined by the worker's header.
import http from "node:http";
import { chromium } from "playwright-core";

const stream = "BT /F1 48 Tf 40 120 Td (PDF from the device) Tj ET";
const o = [
  "1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n",
  "2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n",
  "3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 520 260]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n",
  `4 0 obj<</Length ${stream.length}>>stream\n${stream}\nendstream endobj\n`,
  "5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n",
];
let pdf = "%PDF-1.4\n";
const at = o.map((x) => {
  const n = pdf.length;
  pdf += x;
  return n;
});
const xr = pdf.length;
pdf += `xref\n0 6\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, "0")} 00000 n \n`).join("")}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${xr}\n%%EOF`;
const SW = `const PDF=${JSON.stringify(pdf)};addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;const h={"content-type":"application/pdf"};if(u.pathname.includes("/boxed/"))h["content-security-policy"]="sandbox allow-scripts";if(u.pathname.includes("/same/"))h["content-security-policy"]="sandbox allow-scripts allow-same-origin";e.respondWith(new Response(PDF,{headers:h}))});`;
const server = http.createServer((q, s) => {
  if (q.url === "/sw.js")
    return s.writeHead(200, { "content-type": "text/javascript" }).end(SW);
  if (q.url.startsWith("/_zaet/")) return s.writeHead(404).end("missed");
  s.writeHead(200, { "content-type": "text/html" }).end(
    "<title>app</title><style>iframe{width:560px;height:330px}</style>",
  );
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const O = `http://127.0.0.1:${server.address().port}`;
const b = await chromium.launch({ headless: false });
console.log("chromium", b.version());
const c = await b.newContext({ viewport: { width: 1180, height: 760 } });
const p = await c.newPage();
p.on("console", (m) => console.log("console:", m.text().slice(0, 200)));
await p.goto(O);
await p.evaluate(async () => {
  await navigator.serviceWorker.register("/sw.js");
  if (!navigator.serviceWorker.controller)
    await new Promise((ok) =>
      navigator.serviceWorker.addEventListener("controllerchange", ok, {
        once: true,
      }),
    );
  const add = (title, src, sandbox) => {
    const d = document.createElement("div");
    d.style = "display:inline-block;margin:4px;font:14px sans-serif";
    d.append(title, document.createElement("br"));
    const f = document.createElement("iframe");
    if (sandbox) f.setAttribute("sandbox", sandbox);
    f.src = src;
    d.append(f);
    document.body.append(d);
  };
  add("frame, no header", "/_zaet/open/a.pdf");
  add("frame, header: sandbox allow-scripts", "/_zaet/boxed/a.pdf");
  add(
    "frame, sandbox attribute allow-scripts allow-same-origin, no header",
    "/_zaet/open/b.pdf",
    "allow-scripts allow-same-origin",
  );
  add(
    "frame, header: sandbox allow-scripts allow-same-origin",
    "/_zaet/same/a.pdf",
  );
});
await new Promise((r) => setTimeout(r, 5000));
await p.screenshot({
  path: new URL("./pdf-frames.png", import.meta.url).pathname,
});
const q = await c.newPage();
await q
  .goto(`${O}/_zaet/boxed/a.pdf`)
  .catch((e) => console.log("tab:", e.message.split("\n")[0]));
await new Promise((r) => setTimeout(r, 3000));
await q.screenshot({
  path: new URL("./pdf-tab.png", import.meta.url).pathname,
});
await b.close();
server.closeAllConnections();
server.close();
