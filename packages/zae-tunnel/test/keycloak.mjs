// Optional interoperability test against the operator's locally cached Keycloak image.
// Only loopback is published. The disposable realm exists only in this container.
import { execFile } from "node:child_process";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";

const run = promisify(execFile);
export async function startKeycloak(t, { origin, broker, clientId, subject }) {
  const folder = await mkdtemp(join(tmpdir(), "zae-test-keycloak-"));
  t.after(() => rm(folder, { recursive: true, force: true }));
  await chmod(folder, 0o755);
  const realm = {
    realm: "work",
    enabled: true,
    sslRequired: "none",
    clients: [
      {
        clientId,
        protocol: "openid-connect",
        publicClient: true,
        standardFlowEnabled: true,
        directAccessGrantsEnabled: false,
        implicitFlowEnabled: false,
        serviceAccountsEnabled: false,
        redirectUris: [`${origin}/`],
        webOrigins: [origin],
        optionalClientScopes: ["tunnels"],
        attributes: {
          "pkce.code.challenge.method": "S256",
          "post.logout.redirect.uris": `${origin}/`,
        },
      },
    ],
    clientScopes: [
      {
        name: "tunnels",
        protocol: "openid-connect",
        attributes: { "include.in.token.scope": "true" },
        protocolMappers: [
          {
            name: "broker audience",
            protocol: "openid-connect",
            protocolMapper: "oidc-audience-mapper",
            config: {
              "included.custom.audience": broker,
              "access.token.claim": "true",
              "id.token.claim": "false",
            },
          },
          {
            name: "subject",
            protocol: "openid-connect",
            protocolMapper: "oidc-sub-mapper",
            config: { "access.token.claim": "true" },
          },
        ],
      },
    ],
    users: [
      {
        id: subject,
        username: "tester",
        firstName: "Test",
        lastName: "User",
        email: "tester@example.com",
        emailVerified: true,
        enabled: true,
        credentials: [
          { type: "password", value: "fixture-only", temporary: false },
        ],
      },
    ],
  };
  await writeFile(join(folder, "work-realm.json"), JSON.stringify(realm), {
    mode: 0o644,
  });
  const { stdout } = await run("docker", [
    "run",
    "-d",
    "--pull=never",
    "-p",
    "127.0.0.1::8080",
    "--mount",
    `type=bind,source=${folder},target=/opt/keycloak/data/import,readonly`,
    "quay.io/keycloak/keycloak:26.0",
    "start-dev",
    "--import-realm",
  ]);
  const container = stdout.trim();
  t.after(() => run("docker", ["rm", "-f", container]));
  const { stdout: published } = await run("docker", [
    "port",
    container,
    "8080/tcp",
  ]);
  const issuer = `http://${published.trim()}/realms/work`;
  const discovery = `${issuer}/.well-known/openid-configuration`;
  const until = Date.now() + 90_000;
  while (Date.now() < until) {
    if (
      await fetch(discovery, { signal: AbortSignal.timeout(1500) }).then(
        (r) => r.ok,
        () => false,
      )
    )
      return issuer;
    await delay(350);
  }
  throw new Error(
    `Keycloak did not serve its realm: ${(await run("docker", ["logs", "--tail", "15", container])).stdout}`,
  );
}
