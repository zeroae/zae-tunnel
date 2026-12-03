// Checks that a cloud assembly holds only what our CDK app synthesises: templates and
// ready files to upload. CDK's command line also runs what an assembly tells it to, such
// as a command that makes a file or an image to build, and it runs with the credentials
// of who deploys:
//
//   node check-assembly.ts <the assembly's folder>
import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";

const folder = process.argv[2];

interface Artifact {
  type: string;
  properties: Record<string, unknown>;
  additionalMetadataFile?: string;
}

interface Manifest {
  artifacts: Record<string, Artifact>;
}

interface Assets {
  files: Record<string, { source: { path: string; packaging: string } }>;
  dockerImages?: object;
}

type Metadata = Record<string, { type: string }[]>;

function refuse(what: string): never {
  console.error(`the assembly holds ${what}`);
  process.exit(1);
}

const read = <T>(name: string): T =>
  JSON.parse(readFileSync(join(folder, name), "utf8"));

/** That `value` holds these members and no other, so that what is new is refused. */
function only(what: string, value: object, members: string[]): void {
  for (const member of Object.keys(value)) {
    if (!members.includes(member)) refuse(`${what} with \`${member}\``);
  }
}

/** That `name` is of a plain file in the assembly's own folder. */
function plainFile(what: string, name: unknown): string {
  if (typeof name !== "string" || !/^\w[\w.-]*$/.test(name)) {
    refuse(`${what} at ${JSON.stringify(name)}`);
  }
  if (!lstatSync(join(folder, name)).isFile()) refuse(`${what}, ${name}`);
  return name;
}

function checkMetadata(id: string, metadata: Metadata): void {
  for (const { type } of Object.values(metadata).flat()) {
    if (
      ![
        "aws:cdk:creationStack",
        "aws:cdk:hasPhysicalName",
        "aws:cdk:logicalId",
        "aws:cdk:templateFile",
      ].includes(type)
    ) {
      refuse(`metadata of the type ${type} in ${id}`);
    }
  }
}

function checkStack(id: string, artifact: Artifact): void {
  only(`the stack ${id}`, artifact, [
    "additionalMetadataFile",
    "dependencies",
    "displayName",
    "environment",
    "properties",
    "type",
  ]);
  only(`the stack ${id}`, artifact.properties, [
    "additionalDependencies",
    "assumeRoleArn",
    "bootstrapStackVersionSsmParameter",
    "cloudFormationExecutionRoleArn",
    "lookupRole",
    "requiresBootstrapStackVersion",
    "stackTemplateAssetObjectUrl",
    "templateFile",
    "terminationProtection",
    "validateOnSynth",
  ]);
  if (artifact.properties.templateFile !== `${id}.template.json`) {
    refuse(`the stack ${id} with another template`);
  }
  plainFile("a template", artifact.properties.templateFile);
  if (artifact.additionalMetadataFile !== `${id}.metadata.json`) {
    refuse(`the stack ${id} with other metadata`);
  }
  checkMetadata(
    id,
    read(plainFile("metadata", artifact.additionalMetadataFile)),
  );
}

function checkAssets(id: string, artifact: Artifact): void {
  only(`the assets ${id}`, artifact, ["properties", "type"]);
  if (artifact.properties.file !== `${id}.json`) {
    refuse(`the assets ${id} in another file`);
  }
  const assets = read<Assets>(plainFile("assets", artifact.properties.file));
  only(`the assets ${id}`, assets, ["dockerImages", "files", "version"]);
  only(`the assets ${id}, images`, assets.dockerImages ?? {}, []);
  for (const { source } of Object.values(assets.files)) {
    only("a file", source, ["packaging", "path"]);
    if (source.packaging !== "file") refuse("a file to pack");
    plainFile("a file", source.path);
  }
}

const manifest = read<Manifest>("manifest.json");
only("a manifest", manifest, ["artifacts", "minimumCliVersion", "version"]);
for (const [id, artifact] of Object.entries(manifest.artifacts)) {
  if (artifact.type === "aws:cloudformation:stack") checkStack(id, artifact);
  else if (artifact.type === "cdk:asset-manifest") checkAssets(id, artifact);
  else if (
    artifact.type !== "cdk:tree" &&
    artifact.type !== "cdk:feature-flag-report"
  ) {
    refuse(`an artifact of the type ${artifact.type}`);
  }
}
