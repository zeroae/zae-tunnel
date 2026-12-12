// What the constructs share: how their roles are named and bounded, and which origins a
// page may call them from.
import { Stack, Token } from "aws-cdk-lib";
import * as iam from "aws-cdk-lib/aws-iam";
import type { Construct } from "constructs";

/**
 * The metadata of a resource that owns a URL a deployment cannot change, which the update
 * procedure reads (bin/update.mjs): what depends on the URL. An issuer's API and a
 * broker's carry it, since AWS's own hostname for an API is its id, and a new API is a
 * new URL.
 */
export const DURABLE = "zae-tunnel:durable";

/** The settings of a construct's roles, which `BrokerProps` and `IssuerProps` both have. */
export interface RoleNames {
  readonly roleNameFormat?: string;
  readonly policyNameFormat?: string;
  readonly permissionsBoundary?: iam.IManagedPolicy;
}

/** Makes every role and policy of a construct. */
export class Roles {
  constructor(
    private readonly scope: Construct,
    private readonly name: string,
    private readonly props: RoleNames,
  ) {}

  /**
   * A role that holds the one policy. The policy is managed because only a managed
   * policy's name can be left to CloudFormation; a statement added to it later
   * changes neither the policy's name nor the role.
   */
  role(made: {
    id: string;
    principal: iam.IPrincipal;
    statements: iam.PolicyStatement[];
  }): iam.Role {
    // IAM's names span regions, and a deployment's id does not.
    const name = `${this.name}-${made.id.toLowerCase()}-${Stack.of(this.scope).region}`;
    const role = new iam.Role(this.scope, `${made.id}Role`, {
      roleName: formatted("roleNameFormat", this.props.roleNameFormat, name),
      assumedBy: made.principal,
      permissionsBoundary: this.props.permissionsBoundary,
    });
    role.addManagedPolicy(
      new iam.ManagedPolicy(this.scope, `${made.id}Policy`, {
        managedPolicyName: formatted(
          "policyNameFormat",
          this.props.policyNameFormat,
          name,
        ),
        statements: made.statements,
      }),
    );
    return role;
  }
}

function formatted(
  setting: "roleNameFormat" | "policyNameFormat",
  format: string | undefined,
  name: string,
): string | undefined {
  if (format !== undefined && !format.includes("{name}")) {
    throw new Error(`${setting} holds no {name}: "${format}"`);
  }
  return format?.replaceAll("{name}", name);
}

/**
 * The address of a page, when browsers keep others from reading or changing it: on
 * `https`, or on the machine itself. These are also the only ones Cognito takes
 * from a page. It names one host, so no wildcard.
 */
export function pageAddress(address: string): URL | undefined {
  if (!URL.canParse(address)) return undefined;
  const url = new URL(address);
  const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  const safe =
    url.protocol === "https:" || (url.protocol === "http:" && loopback);
  return safe && !url.hostname.includes("*") ? url : undefined;
}

export function origin(address: string): string {
  if (Token.isUnresolved(address)) return address;
  if (pageAddress(address)?.origin !== address) {
    throw new Error(
      `pageOrigins takes origins as a browser sends them, such as https://app.example.com, or an http one on localhost, with no wildcard, not "${address}"`,
    );
  }
  return address;
}
