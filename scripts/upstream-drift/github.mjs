// GitHub's API, through `gh`.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";

export const BOT = "github-actions[bot]";

const repository = process.env.GITHUB_REPOSITORY;
export const owner = repository?.split("/")[0];

/** Calls the API of this repository. What is sent goes as JSON, and through no shell. */
export function github(method, path, body) {
  const args = ["api", "--method", method];
  if (body) args.push("--input", "-");
  const answer = execFileSync("gh", [...args, `repos/${repository}/${path}`], {
    encoding: "utf8",
    input: body && JSON.stringify(body),
    maxBuffer: 2 ** 26,
  });
  return JSON.parse(answer);
}

/** Everything that a list of this repository holds, on all of its pages. */
export function every(path) {
  const list = ["api", "--paginate", "--slurp", `repos/${repository}/${path}`];
  const pages = execFileSync("gh", list, {
    encoding: "utf8",
    maxBuffer: 2 ** 26,
  });
  return JSON.parse(pages).flat();
}

/** Hands something to the next job of the workflow. */
export function output(name, value) {
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `${name}=${value}\n`);
  }
}
