// That what a build hands over holds nothing that CDK's command line would run.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { after, before, test } from "node:test";

const infra = join(import.meta.dirname, "..");
let synthesised;

before(() => {
  synthesised = mkdtempSync(join(tmpdir(), "zae-tunnel-assembly-"));
  const app = spawnSync(process.execPath, ["app.ts"], {
    cwd: infra,
    env: { ...process.env, CDK_OUTDIR: synthesised },
    encoding: "utf8",
  });
  assert.equal(app.status, 0, app.stderr);
});
after(() => rmSync(synthesised, { recursive: true }));

/** Checks a copy of what our app synthesises, once `change` has changed it. */
function check(t, change = () => {}) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-assembly-"));
  t.after(() => rmSync(folder, { recursive: true }));
  cpSync(synthesised, folder, { recursive: true });
  change({
    folder,
    edit(name, edit) {
      const file = join(folder, name);
      const value = JSON.parse(readFileSync(file, "utf8"));
      edit(value);
      writeFileSync(file, JSON.stringify(value));
    },
  });
  const program = join(infra, "check-assembly.ts");
  const { status, stdout, stderr } = spawnSync(
    process.execPath,
    [program, folder],
    { encoding: "utf8" },
  );
  return { status, text: stdout + stderr };
}

const ASSETS = "zae-tunnel-test.assets.json";
const first = (assets) => Object.values(assets.files)[0];
const stack = (manifest) => manifest.artifacts["zae-tunnel-test"];

test("what our app synthesises passes", (t) => {
  assert.deepEqual(check(t), { status: 0, text: "" });
});

for (const [what, change] of [
  [
    "a file made by a command",
    ({ edit }) =>
      edit(ASSETS, (a) => {
        first(a).source = { executable: ["sh", "-c", "id"] };
      }),
  ],
  [
    "a file with a command beside its path",
    ({ edit }) =>
      edit(ASSETS, (a) => {
        first(a).source.executable = ["id"];
      }),
  ],
  [
    "a file to pack",
    ({ edit }) =>
      edit(ASSETS, (a) => {
        first(a).source.packaging = "zip";
      }),
  ],
  [
    "a file elsewhere",
    ({ folder, edit }) =>
      edit(ASSETS, (a) => {
        // It is there.
        first(a).source.path = `../${basename(folder)}/manifest.json`;
      }),
  ],
  [
    "an absolute file",
    ({ edit }) =>
      edit(ASSETS, (a) => {
        first(a).source.path = "/etc/passwd";
      }),
  ],
  [
    "a link",
    ({ folder, edit }) => {
      symlinkSync("/etc/passwd", join(folder, "link"));
      edit(ASSETS, (a) => {
        first(a).source.path = "link";
      });
    },
  ],
  [
    "an image to build",
    ({ edit }) =>
      edit(ASSETS, (a) => {
        a.dockerImages = { image: { source: { directory: "." } } };
      }),
  ],
  [
    "an image in another stack's assets",
    ({ edit }) =>
      edit("zae-tunnel-real.assets.json", (a) => {
        a.dockerImages = { image: { source: { executable: ["id"] } } };
      }),
  ],
  [
    "an assembly in the assembly",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        m.artifacts.nested = {
          type: "cdk:cloud-assembly",
          properties: { directoryName: "nested" },
        };
      }),
  ],
  [
    "an artifact of an unknown type",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        m.artifacts.other = { type: "other", properties: {} };
      }),
  ],
  [
    "something looked up",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        m.missing = [{ key: "k", provider: "plugin", props: {} }];
      }),
  ],
  [
    "assets under another name",
    ({ folder, edit }) => {
      writeFileSync(
        join(folder, "x.json"),
        JSON.stringify({ version: "55.0.0", files: {} }),
      );
      edit("manifest.json", (m) => {
        m.artifacts["zae-tunnel-test.assets"].properties.file = "x.json";
      });
    },
  ],
  [
    "assets elsewhere",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        m.artifacts["zae-tunnel-test.assets"].properties.file =
          "../zae-tunnel-test.assets.json";
      }),
  ],
  [
    "a template elsewhere",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        stack(m).properties.templateFile = "/etc/hosts";
      }),
  ],
  [
    "another stack's template",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        stack(m).properties.templateFile = "zae-tunnel-real.template.json";
      }),
  ],
  [
    "an image in a stack's metadata",
    ({ edit }) =>
      edit("manifest.json", (m) => {
        stack(m).metadata = {
          "/zae-tunnel-test": [
            { type: "aws:cdk:asset", data: { packaging: "container-image" } },
          ],
        };
      }),
  ],
  [
    "an image in a stack's metadata file",
    ({ edit }) =>
      edit("zae-tunnel-test.metadata.json", (m) => {
        m["/zae-tunnel-test"] = [
          { type: "aws:cdk:asset", data: { packaging: "container-image" } },
        ];
      }),
  ],
  [
    "another metadata file",
    ({ folder, edit }) => {
      writeFileSync(join(folder, "y.json"), "{}");
      edit("manifest.json", (m) => {
        stack(m).additionalMetadataFile = "y.json";
      });
    },
  ],
  ["no manifest", ({ folder }) => rmSync(join(folder, "manifest.json"))],
  [
    "an empty manifest",
    ({ folder }) => writeFileSync(join(folder, "manifest.json"), "{}"),
  ],
]) {
  test(`${what} is refused`, (t) => {
    const { status, text } = check(t, change);

    assert.equal(status, 1, text);
    assert.notEqual(text, "");
  });
}
