// PROTOTYPE 478 for the owner to look at. node prototypes/478-document-host/serve.mjs
// One server for the app (a.localhost) and one for the document host (*.b.localhost) on loopback, fixed ports. Use Chromium or Chrome.
import { startLab } from "./lab.mjs";
const lab = await startLab({ appPort: 47478, docPort: 47479 });
console.log(`open  ${lab.A}/demo.html\n(the document host is http://<name>.b.localhost:${lab.PD}; Ctrl-C stops both)`);
process.on("SIGINT", async () => { await lab.close(); process.exit(0); });
