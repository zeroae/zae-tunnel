// The access token of the sign-in that `zae-tunnel auth login <BROKER>` made, as an access
// token function: the package has no sign-in for Node, and a program asks the command
// line for a token.
//
// `zae-tunnel auth token <BROKER>` renews the sign-in at each call, keeps what the renewal
// replaced, and prints the token and a newline. So this holds no renewal of its own and
// reads no file of the command line's. Calls made while one runs share it.
import { execFile } from "node:child_process";
import { ERROR_NAMES, TunnelError } from "@zeroae/zae-tunnel";

/** A function that gives an access token for the broker, from the command line. */
export function commandLineToken(broker) {
  let asking;
  return () => {
    asking ??= ask(broker).finally(() => {
      asking = undefined;
    });
    return asking;
  };
}

function ask(broker) {
  return new Promise((resolve, reject) => {
    execFile(
      "zae-tunnel",
      ["auth", "token", broker],
      { timeout: 60_000 },
      (error, stdout, stderr) => {
        if (error === null) return resolve(stdout.trim());
        // What it says begins with the name of its error, as the package's do.
        const said = stderr.trim() || error.message;
        const name = ERROR_NAMES.find((name) => said.startsWith(`${name}: `));
        const reason = name ? said.slice(name.length + 2) : said;
        reject(new TunnelError(name ?? "sign-in needed", reason));
      },
    );
  });
}
