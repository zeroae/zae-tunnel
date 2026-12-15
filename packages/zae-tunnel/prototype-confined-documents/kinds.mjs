// PROTOTYPE, throwaway: a PDF, an image and a text opened under the prefix with and without the header; and the header beside a service's own policy.
import http from "node:http";
import { chromium } from "playwright-core";
const o = ["1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n", "2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n", "3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj\n", "4 0 obj<</Length 44>>stream\nBT /F 36 Tf 20 90 Td (PDF from device) Tj ET \nendstream endobj\n", "5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n"];
let pdf = "%PDF-1.4\n"; const at = o.map((x) => { const n = pdf.length; pdf += x; return n; }); const xr = pdf.length;
pdf += `xref\n0 6\n0000000000 65535 f \n${at.map((n) => String(n).padStart(10, "0") + " 00000 n \n").join("")}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${xr}\n%%EOF`;
const SW = `const PDF=${JSON.stringify(pdf)};addEventListener("install",()=>skipWaiting());addEventListener("activate",(e)=>e.waitUntil(clients.claim()));
addEventListener("fetch",(e)=>{const u=new URL(e.request.url);if(!u.pathname.startsWith("/_zaet/"))return;const h=new Headers();
 if(u.pathname.includes("/own/"))h.append("content-security-policy","default-src 'none'; script-src 'unsafe-inline'; sandbox allow-scripts allow-same-origin allow-forms");
 if(!u.pathname.includes("/open/"))h.append("content-security-policy","sandbox allow-scripts");
 if(u.pathname.endsWith(".pdf")){h.set("content-type","application/pdf");return e.respondWith(new Response(PDF,{headers:h}))}
 if(u.pathname.endsWith(".svg")){h.set("content-type","image/svg+xml");return e.respondWith(new Response('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9" fill="green"><rect width="9" height="9"/></svg>',{headers:h}))}
 h.set("content-type","text/html");e.respondWith(new Response("<title>x</title><img src='data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA='><script>document.title='origin '+self.origin</script>",{headers:h}))});`;
const s = http.createServer((q, r) => q.url === "/sw.js" ? r.writeHead(200, { "content-type": "text/javascript" }).end(SW) : r.writeHead(200, { "content-type": "text/html" }).end(`<script>navigator.serviceWorker.register("/sw.js")</script>`));
await new Promise((r) => s.listen(0, "127.0.0.1", r)); const O = `http://127.0.0.1:${s.address().port}`;
const b = await chromium.launch({ channel: "chromium", headless: true }); const c = await b.newContext({ viewport: { width: 420, height: 300 } }); const p = await c.newPage();
await p.goto(O); await p.waitForFunction(() => navigator.serviceWorker.controller);
for (const k of ["open", "boxed"]) { const q = await c.newPage(); await q.goto(`${O}/_zaet/${k}/a.pdf`).catch((e) => console.log(k, "goto:", e.message.split("\n")[0])); await new Promise((r) => setTimeout(r, 2500)); await q.screenshot({ path: new URL(`pdf-${k}.png`, import.meta.url).pathname }); await q.goto(`${O}/_zaet/${k}/a.svg`); await q.close(); }
const q = await c.newPage(); await q.goto(`${O}/_zaet/own/a.html`); console.log("service's own policy and ours:", await q.title()); 
await b.close(); s.closeAllConnections(); s.close();
