import { page, shared } from "fake-tunnel";

(async () => {
  let p;
  try {
    p = await page();
  } catch (e) {
    p = "FAILED " + e.message;
  }
  window.result = `page: ${p} | ${await shared()}`;
})();
