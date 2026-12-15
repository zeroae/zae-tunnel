// Takes the screenshots of serve.mjs's page. node shots.mjs
import { launch, startLab, wait } from "./lab.mjs";
const lab = await startLab({ appPort: 47478, docPort: 47479 }); const b = await launch();
const ctx = await b.newContext({ viewport: { width: 1500, height: 960 } }); const page = await ctx.newPage();
page.on("pageerror", (e) => console.log("pageerror", e.message));
await page.goto(`${lab.A}/demo.html`); await wait(3500);
await page.screenshot({ path: new URL("./screenshot-demo.png", import.meta.url).pathname });
const [tab] = await Promise.all([ctx.waitForEvent("page"), page.click(".col:nth-of-type(3) a.btn")]); await tab.setViewportSize({ width: 1000, height: 700 }); await wait(2500);
await tab.screenshot({ path: new URL("./screenshot-tab.png", import.meta.url).pathname });
await tab.close();
await page.click('[data-m=refuse]'); await page.click('[data-r=f3]'); await wait(2500);
await page.screenshot({ path: new URL("./screenshot-demo-host-off.png", import.meta.url).pathname });
await b.close(); await lab.close();
