// The issuer that ships, with the stand-in for GitHub and brokers at it, on this machine:
// the program `crates/zae-tunnel/examples/issuer.rs`, which runs the issuer of
// `crates/zae-tunnel-issuer` on AWS's emulator, with no AWS (spec #360, "The joined
// world"). It runs on Linux alone, and builds with Cargo on its first start.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));

/** Why the program cannot run here, or `undefined` where it can. */
export const cannotRun =
  process.platform === "linux"
    ? undefined
    : "the issuer's joined world runs on Linux alone, where AWS's emulator does";

export class ProductionIssuer {
  /** The issuer's address, as its tokens name it. */
  issuer = "";
  /** The stand-in for GitHub's address. */
  github = "";
  /** Each person's id at GitHub, by their login, and each team's id, by its name. */
  people = {};
  teams = {};
  #program;
  #lines;

  static async start() {
    const world = new ProductionIssuer();
    world.#program = spawn(
      "cargo",
      ["run", "--quiet", "--locked", "-p", "zae-tunnel", "--example", "issuer"],
      { cwd: ROOT, stdio: ["pipe", "pipe", "inherit"] },
    );
    const exited = new Promise((_, reject) =>
      world.#program.once("exit", (code) =>
        reject(new Error(`the issuer's program exited with ${code}`)),
      ),
    );
    exited.catch(() => {});
    // A write to a program that ended fails as its next line does; not as an uncaught error.
    world.#program.stdin.on("error", () => {});
    world.#lines = createInterface({ input: world.#program.stdout })[
      Symbol.asyncIterator
    ]();
    const started = JSON.parse(await Promise.race([world.#line(), exited]));
    Object.assign(world, started);
    return world;
  }

  async #line() {
    const { value, done } = await this.#lines.next();
    if (done) throw new Error("the issuer's program said nothing more");
    return value;
  }

  /** Sends one command, and gives its answer: `ok`, or what its JSON says. */
  async #send(command) {
    this.#program.stdin.write(`${command}\n`);
    const answer = await this.#line();
    if (answer.startsWith("error: ")) throw new Error(answer);
    return answer === "ok" ? answer : JSON.parse(answer);
  }

  /** A broker at the issuer, which admits the members of `team`: its address. */
  async broker(team) {
    return (await this.#send(`broker ${team}`)).broker;
  }

  /** A page's client document at `address`, whose one redirect is `redirect`, listed. */
  document(address, redirect) {
    return this.#send(`document ${address} ${redirect}`);
  }

  /** A page at `origin` may call the issuer and every broker. */
  pageOrigin(origin) {
    return this.#send(`page ${origin}`);
  }

  /** The owner of `subject` has a tunnel `name` at `broker`. */
  tunnel(broker, subject, name) {
    return this.#send(`tunnel ${broker} ${subject} ${name}`);
  }

  /** Takes a person, by login, off a team, by name, at GitHub. */
  takeOff(team, login) {
    return this.#send(`off ${this.teams[team]} ${this.people[login]}`);
  }

  /** Puts a person, by login, on a team, by name, at GitHub. */
  putOn(team, login) {
    return this.#send(`on ${this.teams[team]} ${this.people[login]}`);
  }

  /** How the routes the issuer calls at GitHub answer: `as-github` or `silent`. */
  githubAnswers(answering) {
    return this.#send(`github ${answering}`);
  }

  /** Each request the issuer was handed: its method, path, form and status. */
  heard() {
    return this.#send("heard");
  }

  /** Each call that came to `broker` with a token: its claims, or why it was refused. */
  calls(broker) {
    return this.#send(`calls ${broker}`);
  }

  /** The cookie that signs a browser in at GitHub's stand-in as `login`. */
  signedInAtGitHub(login) {
    return {
      name: "github_session",
      value: String(this.people[login]),
      url: this.github,
    };
  }

  async stop() {
    // A program killed by a signal has no exit code, and its exit has been heard.
    const program = this.#program;
    if (program.exitCode !== null || program.signalCode !== null) return;
    const exited = new Promise((resolve) => program.once("exit", resolve));
    program.stdin.end();
    await exited;
  }
}
