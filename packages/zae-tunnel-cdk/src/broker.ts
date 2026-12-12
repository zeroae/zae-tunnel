import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  Aws,
  Duration,
  Fn,
  Lazy,
  RemovalPolicy,
  Stack,
  Tags,
  Token,
} from "aws-cdk-lib";
import * as apigateway from "aws-cdk-lib/aws-apigatewayv2";
import {
  HttpIamAuthorizer,
  HttpJwtAuthorizer,
} from "aws-cdk-lib/aws-apigatewayv2-authorizers";
import { HttpLambdaIntegration } from "aws-cdk-lib/aws-apigatewayv2-integrations";
import type * as acm from "aws-cdk-lib/aws-certificatemanager";
import * as cognito from "aws-cdk-lib/aws-cognito";
import * as dynamodb from "aws-cdk-lib/aws-dynamodb";
import * as iam from "aws-cdk-lib/aws-iam";
import * as kms from "aws-cdk-lib/aws-kms";
import * as lambda from "aws-cdk-lib/aws-lambda";
import * as logs from "aws-cdk-lib/aws-logs";
import * as ssm from "aws-cdk-lib/aws-ssm";
import { Construct } from "constructs";

/** A domain name of the broker's own. */
export interface BrokerDomain {
  /** The domain name, such as `tunnel.example.com`. */
  readonly domainName: string;

  /** A certificate for the domain name, in the broker's region. */
  readonly certificate: acm.ICertificate;
}

/** Settings of the construct's own user pool. All are optional. */
export interface OwnPoolOptions {
  /**
   * The addresses a page may be sent back to once its person has signed in, or signed
   * out: `https://app.example.com/signed-in`. A page on the machine's own loopback
   * address may use `http`. Cognito sends a sign-in back to such a page at any port,
   * but a sign-out only at the port listed
   * (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`, "Measured on the
   * test deployment").
   *
   * @default - the command line's loopback redirect only
   */
  readonly pageRedirects?: string[];

  /**
   * How long a person's sign-in lasts, in whole minutes: from an hour to 3650 days. It
   * runs from when they sign in, and renewing a token does not lengthen it, so a person
   * signs in again this long after they last did, used or not. It is also how long a
   * listener that they saved on a machine keeps working with nobody there: after it, the
   * machine's agent waits for them to sign in again.
   *
   * @default - the user pool's client's own: 30 days
   */
  readonly signInLife?: Duration;
}

/** Settings of an issuer outside the deployment. All are optional. */
export interface IssuerAtOptions {
  /**
   * The scope that a token needs to call the broker, the same at each of its addresses.
   * The issuer gives it, and API Gateway requires it of every call that takes a token.
   *
   * @default "tunnels"
   */
  readonly scope?: string;

  /**
   * Scopes that a client is told to ask for too, such as `offline_access` where the
   * issuer gives a refresh token only with it. No call needs them.
   *
   * @default - none
   */
  readonly otherScopes?: string[];

  /**
   * The client id of a registration made at the issuer beforehand for zae-tunnel's
   * clients. The discovery document publishes it, and a client signs in with it.
   *
   * @default - none: each client signs in with a client document of its own, where the
   * issuer takes one
   */
  readonly clientId?: string;

  /**
   * The claim of an access token that holds the subject, where the issuer's `sub` does
   * not keep a subject's four promises, as Entra's `oid` does where its `sub` differs
   * for each registration. The broker alone reads it, and no client is told it. Its name
   * is part of every owner's name, so naming another at a deployment that has owners
   * leaves them behind. A claim that RFC 7519 registers for the token itself, such as
   * `iss`, is refused; that another names one person, and always the same one, is for
   * the operator to know.
   *
   * @default "sub"
   */
  readonly subjectClaim?: string;
}

/**
 * The claims that RFC 7519 registers for a token itself, other than `sub`: each is the
 * same for every person or differs for each token of one, so no owner is named by it.
 * The broker refuses them too. That a claim is not one of these does not make it one
 * that names a person, which the operator answers for.
 */
const TOKENS_OWN_CLAIMS = ["iss", "aud", "exp", "nbf", "iat", "jti"];

/** An issuer outside the deployment, as a broker takes it. */
interface Outside {
  readonly url: string;
  readonly scope: string;
  readonly otherScopes: string[];
  readonly clientId?: string;
  readonly subjectClaim?: string;
}

/** What a `BrokerIssuer` that a function of the class made stands for. */
type Made = { ownPool: OwnPoolOptions } | { at: Outside };

/** What each `BrokerIssuer` that a function of the class made stands for. */
const issuers = new WeakMap<BrokerIssuer, Made>();

/**
 * The issuer whose tokens a broker takes, made by a function of this class and by
 * nothing else.
 */
export class BrokerIssuer {
  /**
   * The construct's own Cognito user pool, as release 0.1.0 has it, with its settings.
   * A broker with no `issuer` takes it with none.
   */
  public static ownPool(options: OwnPoolOptions = {}): BrokerIssuer {
    const issuer = new BrokerIssuer();
    issuers.set(issuer, { ownPool: { ...options } });
    return issuer;
  }

  /**
   * An issuer outside the deployment, by its URL, written exactly as its tokens name it
   * in `iss`: such as the `url` of an `Issuer` construct. API Gateway reads its OpenID
   * configuration as the broker is deployed, so it answers first
   * (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 12). The broker holds
   * nothing else of it, and the deployment has no user pool.
   */
  public static at(url: string, options: IssuerAtOptions = {}): BrokerIssuer {
    const scope = options.scope ?? "tunnels";
    const otherScopes = [...(options.otherScopes ?? [])];
    issuerUrl(url);
    if (!isScope(scope)) {
      throw new Error(
        `scope takes a scope as RFC 6749 writes one, not ${JSON.stringify(scope)}`,
      );
    }
    for (const other of otherScopes) {
      if (!isScope(other)) {
        throw new Error(
          `otherScopes takes scopes as RFC 6749 writes them, not ${JSON.stringify(other)}`,
        );
      }
    }
    const given = new Set<string>();
    for (const each of [scope, ...otherScopes]) {
      if (given.has(each)) {
        throw new Error(`the scope ${JSON.stringify(each)} is given twice`);
      }
      given.add(each);
    }
    if (options.clientId === "") {
      throw new Error("clientId takes a client id, not an empty one");
    }
    if (options.subjectClaim === "") {
      throw new Error("subjectClaim takes a claim's name, not an empty one");
    }
    if (
      options.subjectClaim !== undefined &&
      TOKENS_OWN_CLAIMS.includes(options.subjectClaim)
    ) {
      const claim = JSON.stringify(options.subjectClaim);
      throw new Error(
        `subjectClaim takes a claim that names a person, not ${claim}, which RFC 7519 registers for the token itself`,
      );
    }
    const issuer = new BrokerIssuer();
    issuers.set(issuer, {
      at: {
        url,
        scope,
        otherScopes,
        clientId: options.clientId,
        subjectClaim: options.subjectClaim,
      },
    });
    return issuer;
  }

  private constructor() {}
}

/** Settings of a broker. All are optional. */
export interface BrokerProps {
  /**
   * The issuer whose tokens the broker takes: `BrokerIssuer.ownPool(...)`, or
   * `BrokerIssuer.at(url, ...)` for one outside the deployment.
   *
   * @default - the construct's own user pool: `BrokerIssuer.ownPool()`, with
   * `signInLife` and `pageRedirects` of these settings
   */
  readonly issuer?: BrokerIssuer;

  /**
   * The format of the names of the roles the construct creates, with the
   * construct's own name for the role in place of `{name}`: `PowerUserPB-{name}`.
   *
   * @default - CloudFormation picks the names
   */
  readonly roleNameFormat?: string;

  /**
   * The format of the names of the policies the construct creates, with the
   * construct's own name for the policy in place of `{name}`: `PowerUserPB-{name}`.
   *
   * @default - CloudFormation picks the names
   */
  readonly policyNameFormat?: string;

  /**
   * The permissions boundary of the roles the construct creates.
   *
   * @default - no boundary
   */
  readonly permissionsBoundary?: iam.IManagedPolicy;

  /**
   * The domain names the broker answers at, up to 9. The first is in its URL. Each
   * needs a DNS record that leads to it, which `domainNames` gives.
   *
   * @default - AWS's own address
   */
  readonly domains?: BrokerDomain[];

  /**
   * The own pool's `pageRedirects`, where no `issuer` is given.
   *
   * @deprecated give it as `issuer: BrokerIssuer.ownPool({ pageRedirects })`. Beside
   * any `issuer` it fails.
   * @default - the command line's loopback redirect only
   */
  readonly pageRedirects?: string[];

  /**
   * The origins whose pages may call the broker, each as a browser sends it:
   * `https://app.example.com`. A page on the machine's own loopback address may use
   * `http`, with its port.
   *
   * @default - none: no page may call the broker
   */
  readonly pageOrigins?: string[];

  /**
   * How long a registration code can be used, in whole minutes: up to an hour. The
   * code holds its tunnel's name as long.
   *
   * @default Duration.minutes(10)
   */
  readonly registrationCodeLife?: Duration;

  /**
   * How many registration codes an owner gets within one code's life, used or not: up
   * to 1000.
   *
   * @default 10
   */
  readonly registrationCodeLimit?: number;

  /**
   * How many live sessions an owner has at most: up to 100. A session holds its place
   * from its start until it ends.
   *
   * @default 10
   */
  readonly liveSessionLimit?: number;

  /**
   * How many sessions an owner starts in a day at most: up to 5000. Each start is paid
   * for, and counts for a day from when it was asked for.
   *
   * @default 200
   */
  readonly sessionStartLimit?: number;

  /**
   * How many sessions the deployment starts in a day at most, of all its owners: up to
   * 5000.
   *
   * @default 1000
   */
  readonly deploymentSessionStartLimit?: number;

  /**
   * How long a grant lives, in whole minutes: up to an hour. A client gets a fresh one
   * in time while it has a stream open. A person who loses access moves nothing over what
   * is open for longer than this, and the device closes it a minute after it hears their
   * client.
   *
   * @default Duration.hours(1)
   */
  readonly grantLife?: Duration;

  /**
   * The own pool's `signInLife`, where no `issuer` is given.
   *
   * @deprecated give it as `issuer: BrokerIssuer.ownPool({ signInLife })`. Beside any
   * `issuer` it fails.
   * @default - the user pool's client's own: 30 days
   */
  readonly signInLife?: Duration;

  /**
   * The lowest version of the agent that the deployment accepts, as `0.1.0`: a version
   * of zae-tunnel. An older agent says that a newer one is needed, and runs on.
   *
   * @default - the one that this release of zae-tunnel needs
   */
  readonly lowestAgentVersion?: string;

  /**
   * The lowest version of zae-tunnel whose clients the deployment takes, as `0.2.0`.
   * The discovery document says it to a client, which says that a newer one is needed.
   *
   * @default - none
   */
  readonly lowestClientVersion?: string;

  /**
   * Whether the deployment is meant to be thrown away.
   *
   * By default the table, the signing key and the user pool stay when the stack is
   * deleted, the table and the pool are protected from deletion, and the table has
   * point-in-time recovery. A table that stays keeps its name, so the same
   * deployment id cannot be deployed again until the table is imported or removed.
   * This switches all of that off.
   *
   * @default false
   */
  readonly disposable?: boolean;
}

/** The tag that says which deployment a thing belongs to, with its id as the value. */
const DEPLOYMENT_TAG = "zae-tunnel-deployment";

/**
 * The lowest version of the agent that this release's broker needs. It is raised
 * when the broker stops serving an older agent.
 */
const LOWEST_AGENT_VERSION = "0.1.0";

/**
 * The same at an issuer outside the deployment: the first release whose agent reads a
 * broker's addresses at the standard path, which release 0.1.x's does not (spec #360,
 * decision 44). An older one says that a newer one is needed, and runs on.
 *
 * Provisional: 0.2.0 is the expected number of that release, which is not yet numbered.
 * Its release sets this to its own number and checks it, and later releases keep it
 * (#389). It is the agent's floor alone; `lowestClientVersion` is a setting apart.
 */
const OUTSIDE_ISSUER_AGENT_VERSION = "0.2.0";

/** The path of an agent's report. */
const REPORT = "/report";
/** The path at which a tunnel's agent removes it. */
const DEREGISTER = "/deregister";

/** API Gateway takes 10 scopes for a route, and AWS's own address has one. */
const MOST_DOMAINS = 9;

/**
 * Where the browser comes back to once a sign-out has ended Cognito's session in it,
 * so that the command line knows it did. Cognito takes a sign-out URL only as it is
 * registered, port and all, unlike a callback URL, so the command line listens on the
 * first of these ports that is free
 * (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`, "Measured on the
 * test deployment").
 */
const SIGNED_OUT = [21894, 26631, 30413].map(
  (port) => `http://127.0.0.1:${port}/signed-out`,
);

/** The methods of the broker's calls. */
const METHODS = ["GET", "POST", "PUT", "DELETE"] as const;

/**
 * A broker and everything it needs: one deployment of zae-tunnel.
 *
 * The construct's own id, in lower case, is the deployment's id. It is in the
 * names and the tags of everything the construct creates, so it is unique in an
 * account and region.
 */
export class Broker extends Construct {
  /** The broker's URL, the one value a client is given. */
  public readonly url: string;

  /** The broker's domain names in API Gateway, in the order of `domains`. */
  public readonly domainNames: apigateway.DomainName[];

  constructor(scope: Construct, id: string, props: BrokerProps = {}) {
    super(scope, id);

    const deployment = deploymentId(id);
    const name = `zae-tunnel-${deployment}`;
    Tags.of(this).add(DEPLOYMENT_TAG, deployment);

    const keep = !(props.disposable ?? false);
    const removalPolicy = keep
      ? RemovalPolicy.RETAIN_ON_UPDATE_OR_DELETE
      : RemovalPolicy.DESTROY;

    const domains = props.domains ?? [];
    if (domains.length > MOST_DOMAINS) {
      throw new Error(
        `domains takes up to ${MOST_DOMAINS} names, not ${domains.length}`,
      );
    }
    // AWS's own first. The API is made below, and waits for nothing of the pool's.
    const addresses: string[] = [
      Lazy.string({ produce: () => api.apiEndpoint }),
      ...domains.map(({ domainName }) => address(domainName)),
    ];
    const issuer = issuerOf(props);
    // What API Gateway checks of a token, and what the Lambda is told of the issuer.
    const tokens =
      "ownPool" in issuer
        ? this.signIn(name, addresses, issuer.ownPool, keep, removalPolicy)
        : outside(issuer.at, addresses);
    const table = new dynamodb.Table(this, "Table", {
      tableName: name,
      partitionKey: { name: "pk", type: dynamodb.AttributeType.STRING },
      sortKey: { name: "sk", type: dynamodb.AttributeType.STRING },
      billingMode: dynamodb.BillingMode.PAY_PER_REQUEST,
      // In every item the broker writes: a time, or the node that keeps it for good.
      timeToLiveAttribute: "kept",
      pointInTimeRecoverySpecification: { pointInTimeRecoveryEnabled: keep },
      deletionProtection: keep,
      removalPolicy,
    });
    // An agent knows its tunnel's id and not whose it is. The index has every
    // tunnel's keys, and nothing else of it.
    const ids = "ids";
    table.addGlobalSecondaryIndex({
      indexName: ids,
      partitionKey: { name: "id", type: dynamodb.AttributeType.STRING },
      sortKey: { name: "sk", type: dynamodb.AttributeType.STRING },
      projectionType: dynamodb.ProjectionType.KEYS_ONLY,
    });
    // Signs grants, as ES256.
    const signingKey = new kms.Key(this, "SigningKey", {
      alias: name,
      keySpec: kms.KeySpec.ECC_NIST_P256,
      keyUsage: kms.KeyUsage.SIGN_VERIFY,
      removalPolicy,
    });

    const roles = new Roles(this, name, props);
    const nodeRole = roles.role({
      id: "Node",
      // One account's registrations only.
      principal: new iam.ServicePrincipal("ssm.amazonaws.com", {
        conditions: { StringEquals: { "aws:SourceAccount": Aws.ACCOUNT_ID } },
      }),
      statements: [
        new iam.PolicyStatement({
          actions: [
            "ssm:UpdateInstanceInformation",
            "ssmmessages:CreateControlChannel",
            "ssmmessages:CreateDataChannel",
            "ssmmessages:OpenControlChannel",
            "ssmmessages:OpenDataChannel",
          ],
          resources: ["*"],
        }),
        // The report and the removal, and no other call. The API is made below.
        new iam.PolicyStatement({
          actions: ["execute-api:Invoke"],
          resources: [REPORT, DEREGISTER].map((path) =>
            Lazy.string({
              produce: () => api.arnForExecuteApi("POST", path, "$default"),
            }),
          ),
        }),
      ],
    });
    const sessionDocument = new ssm.CfnDocument(this, "SessionDocument", {
      name: `${name}-port`,
      documentType: "Session",
      documentFormat: "JSON",
      updateMethod: "NewVersion",
      content: {
        schemaVersion: "1.0",
        description: "A zae-tunnel session",
        sessionType: "Port",
        // The port means nothing: a stream names its service to the agent, which
        // decides. A literal leaves the caller no parameter to set. The agent takes
        // the port 1 of a plain session for the one service with plain access.
        properties: { type: "LocalPortForwarding", portNumber: "1" },
      },
    });

    const functionName = `${name}-broker`;
    const logGroup = new logs.LogGroup(this, "LogGroup", {
      logGroupName: `/aws/lambda/${functionName}`,
      retention: logs.RetentionDays.ONE_MONTH,
      removalPolicy: RemovalPolicy.DESTROY,
    });
    const arn = (resource: string) =>
      Stack.of(this).formatArn({ service: "ssm", resource });
    // The broker's role is the Lambda's own (ADR 0002): nothing else assumes it.
    const brokerRole = roles.role({
      id: "Broker",
      principal: new iam.ServicePrincipal("lambda.amazonaws.com"),
      statements: [
        new iam.PolicyStatement({
          actions: ["logs:CreateLogStream", "logs:PutLogEvents"],
          resources: [logGroup.logGroupArn],
        }),
        new iam.PolicyStatement({
          actions: [
            "dynamodb:DeleteItem",
            "dynamodb:PutItem",
            "dynamodb:Query",
            "dynamodb:UpdateItem",
          ],
          resources: [table.tableArn],
        }),
        new iam.PolicyStatement({
          actions: ["dynamodb:Query"],
          resources: [`${table.tableArn}/index/${ids}`],
        }),
        // Only to this deployment's nodes. With the access check on, a session
        // that names no document needs the default document allowed too.
        new iam.PolicyStatement({
          actions: ["ssm:StartSession"],
          resources: [arn("managed-instance/*")],
          conditions: {
            StringEquals: { [`ssm:resourceTag/${DEPLOYMENT_TAG}`]: deployment },
            BoolIfExists: { "ssm:SessionDocumentAccessCheck": "true" },
          },
        }),
        // Only with our document.
        new iam.PolicyStatement({
          actions: ["ssm:StartSession"],
          resources: [arn(`document/${sessionDocument.ref}`)],
        }),
        // Only those that this role itself started: AWS tags each session with the
        // `aws:userid` of whoever did.
        new iam.PolicyStatement({
          actions: ["ssm:ResumeSession", "ssm:TerminateSession"],
          resources: [arn("session/*")],
          conditions: {
            StringEquals: {
              "ssm:resourceTag/aws:ssmmessages:session-id": "${aws:userid}",
            },
          },
        }),
        new iam.PolicyStatement({
          actions: ["kms:GetPublicKey", "kms:Sign"],
          resources: [signingKey.keyArn],
        }),
        // A removed tunnel's node, and only this deployment's.
        new iam.PolicyStatement({
          actions: ["ssm:DeregisterManagedInstance"],
          resources: [arn("managed-instance/*")],
          conditions: {
            StringEquals: { [`ssm:resourceTag/${DEPLOYMENT_TAG}`]: deployment },
          },
        }),
        // Only activations that carry this deployment's tag. This call and the next
        // three have no resource to name.
        new iam.PolicyStatement({
          actions: ["ssm:CreateActivation"],
          resources: ["*"],
          conditions: {
            StringEquals: { [`aws:RequestTag/${DEPLOYMENT_TAG}`]: deployment },
          },
        }),
        new iam.PolicyStatement({
          actions: [
            "ssm:DeleteActivation",
            "ssm:DescribeActivations",
            // With which activation a node was registered, which node registered
            // with the code of a tunnel that is removed, and whether a tunnel's node
            // is online.
            "ssm:DescribeInstanceInformation",
            // Which of an owner's sessions ended, which AWS tells nobody.
            "ssm:DescribeSessions",
          ],
          resources: ["*"],
        }),
        // Creating an activation that carries tags needs this too, on the role it
        // is given (measured on 2026-12-03). It tags no node and no document, and
        // an activation only as this deployment's.
        new iam.PolicyStatement({
          actions: ["ssm:AddTagsToResource"],
          resources: [nodeRole.roleArn],
          conditions: {
            StringEquals: { [`aws:RequestTag/${DEPLOYMENT_TAG}`]: deployment },
          },
        }),
        new iam.PolicyStatement({
          actions: ["iam:PassRole"],
          resources: [nodeRole.roleArn],
          conditions: {
            StringEquals: { "iam:PassedToService": "ssm.amazonaws.com" },
          },
        }),
      ],
    });

    const program = join(__dirname, "broker.zip");
    const broker = new lambda.Function(this, "Function", {
      functionName,
      runtime: lambda.Runtime.PROVIDED_AL2023,
      architecture: lambda.Architecture.ARM_64,
      handler: "bootstrap",
      code: lambda.Code.fromAsset(program),
      role: brokerRole,
      logGroup,
      // The broker answers within 26 seconds, whatever AWS does.
      timeout: Duration.seconds(28),
      environment: {
        // The program's own hash, so that only a new program is a new build.
        ZAE_TUNNEL_BUILD: createHash("sha256")
          .update(readFileSync(program))
          .digest("hex"),
        ...tokens.told,
        ZAE_TUNNEL_DEPLOYMENT: deployment,
        ZAE_TUNNEL_TABLE: table.tableName,
        ZAE_TUNNEL_NODE_ROLE: nodeRole.roleName,
        // What the ARN of one of the role's nodes begins with, where it signs.
        ZAE_TUNNEL_NODE_IDENTITY: Stack.of(this).formatArn({
          service: "sts",
          region: "",
          resource: "assumed-role",
          resourceName: `${nodeRole.roleName}/`,
        }),
        ZAE_TUNNEL_LOWEST_AGENT_VERSION: version(
          "lowestAgentVersion",
          props.lowestAgentVersion ?? tokens.lowestAgentVersion,
        ),
        // Only where the operator set a floor.
        ...(props.lowestClientVersion === undefined
          ? {}
          : {
              ZAE_TUNNEL_LOWEST_CLIENT_VERSION: version(
                "lowestClientVersion",
                props.lowestClientVersion,
              ),
            }),
        ZAE_TUNNEL_CODE_MINUTES: minutes(
          "registrationCodeLife",
          props.registrationCodeLife ?? Duration.minutes(10),
        ),
        ZAE_TUNNEL_CODE_LIMIT: codeLimit(props.registrationCodeLimit),
        // The first signs, and all are in the key set.
        ZAE_TUNNEL_GRANT_KEYS: signingKey.keyId,
        ZAE_TUNNEL_GRANT_MINUTES: minutes(
          "grantLife",
          props.grantLife ?? Duration.hours(1),
        ),
        ZAE_TUNNEL_DOCUMENT: sessionDocument.ref,
        ZAE_TUNNEL_LIVE_SESSION_LIMIT: limit(
          "liveSessionLimit",
          props.liveSessionLimit ?? 10,
          100,
        ),
        ZAE_TUNNEL_START_LIMIT: limit(
          "sessionStartLimit",
          props.sessionStartLimit ?? 200,
          MOST_STARTS,
        ),
        ZAE_TUNNEL_DEPLOYMENT_START_LIMIT: limit(
          "deploymentSessionStartLimit",
          props.deploymentSessionStartLimit ?? 1000,
          MOST_STARTS,
        ),
      },
    });

    const integration = new HttpLambdaIntegration("Integration", broker, {
      // One permission for the API, and not one for each route.
      scopePermissionToRoute: false,
    });
    const origins = (props.pageOrigins ?? []).map(origin);
    // Every path needs a person's token except the ones added below.
    const api: apigateway.HttpApi = new apigateway.HttpApi(this, "Api", {
      apiName: name,
      defaultAuthorizer: new HttpJwtAuthorizer("Authorizer", tokens.issuer, {
        authorizerName: name,
        // Only the broker's own addresses. With a client's id here, API Gateway
        // would take a token that names no audience.
        jwtAudience: addresses,
      }),
      defaultAuthorizationScopes: tokens.scopes,
      corsPreflight: origins.length
        ? {
            allowOrigins: origins,
            allowMethods: METHODS.map(
              (method) => apigateway.CorsHttpMethod[method],
            ),
            // And the header an MCP client sends as it reads the standard path.
            allowHeaders: [
              "authorization",
              "content-type",
              "mcp-protocol-version",
            ],
          }
        : undefined,
    });
    // By their methods, because API Gateway answers only a preflight that fits no
    // route. One that fitted `$default` would be refused for its missing token.
    api.addRoutes({
      path: "/{proxy+}",
      methods: [
        ...METHODS.map((method) => apigateway.HttpMethod[method]),
        // No call has these, but with no route they would need no token.
        apigateway.HttpMethod.HEAD,
        apigateway.HttpMethod.PATCH,
      ],
      integration,
    });
    // The documents that say how to sign in, RFC 9728's and release 0.1.0's, and the
    // keys that an agent checks grants with.
    for (const document of [
      "oauth-protected-resource",
      "zae-tunnel",
      "jwks.json",
    ]) {
      api.addRoutes({
        path: `/.well-known/${document}`,
        methods: [apigateway.HttpMethod.GET],
        integration,
        authorizer: new apigateway.HttpNoneAuthorizer(),
        authorizationScopes: [],
      });
    }
    // An agent has its node's AWS identity, and no person's token. API Gateway takes
    // the signature of any identity of the account that may invoke the route, so the
    // broker itself refuses each that is no node.
    const signed = new HttpIamAuthorizer();
    for (const path of [REPORT, DEREGISTER]) {
      api.addRoutes({
        path,
        methods: [apigateway.HttpMethod.POST],
        integration,
        authorizer: signed,
        authorizationScopes: [],
      });
    }
    // AWS's own address stays open beside them: it checks the same token, and
    // whoever was given it before a domain was added still has only that.
    this.domainNames = domains.map(({ domainName, certificate }) => {
      const domain = new apigateway.DomainName(this, `Domain-${domainName}`, {
        domainName,
        certificate,
      });
      new apigateway.ApiMapping(domain, "Mapping", { api, domainName: domain });
      return domain;
    });
    this.url = addresses[1] ?? api.apiEndpoint;
  }

  /** The user pool, and what a person needs to sign in to it for the addresses. */
  private signIn(
    name: string,
    addresses: string[],
    pool: OwnPoolOptions,
    keep: boolean,
    removalPolicy: RemovalPolicy,
  ): Tokens {
    const userPool = new cognito.UserPool(this, "UserPool", {
      userPoolName: name,
      selfSignUpEnabled: false,
      signInAliases: { email: true },
      signInCaseSensitive: false,
      accountRecovery: cognito.AccountRecovery.EMAIL_ONLY,
      // The least of Cognito's plans with managed login.
      featurePlan: cognito.FeaturePlan.ESSENTIALS,
      deletionProtection: keep,
      removalPolicy,
    });
    // The prefix is unique in the region across all accounts, so it ends in a
    // piece of the stack's own id. The account's id would be in public.
    const stackId = Fn.select(2, Fn.split("/", Aws.STACK_ID));
    const domain = userPool.addDomain("SignIn", {
      cognitoDomain: {
        domainPrefix: `${name}-${Fn.select(0, Fn.split("-", stackId))}`,
      },
      // Only managed login gives a token the audience it is asked for.
      managedLoginVersion: cognito.ManagedLoginVersion.NEWER_MANAGED_LOGIN,
    });
    const brokerScope = new cognito.ResourceServerScope({
      scopeName: "broker",
      scopeDescription: "Call the broker",
    });
    // Cognito gives a token for an address only with the scope of the resource server
    // whose identifier it is. The ids are the addresses' own, so that each one's stays
    // when another comes or goes.
    const resourceServers = addresses.map((identifier) => {
      const host = Token.isUnresolved(identifier)
        ? undefined
        : new URL(identifier).hostname;
      return userPool.addResourceServer(
        host ? `ResourceServer-${host}` : "ResourceServer",
        {
          identifier,
          userPoolResourceServerName: host ? `${name} ${host}` : name,
          scopes: [brokerScope],
        },
      );
    });
    const client = userPool.addClient("Client", {
      userPoolClientName: name,
      generateSecret: false,
      enableTokenRevocation: true,
      preventUserExistenceErrors: true,
      supportedIdentityProviders: [
        cognito.UserPoolClientIdentityProvider.COGNITO,
      ],
      oAuth: {
        flows: { authorizationCodeGrant: true },
        scopes: resourceServers.map((server) =>
          cognito.OAuthScope.resourceServer(server, brokerScope),
        ),
        // Cognito accepts any port on a loopback address.
        callbackUrls: [
          "http://127.0.0.1/callback",
          ...(pool.pageRedirects ?? []).map(redirect),
        ],
        logoutUrls: [
          ...SIGNED_OUT,
          ...(pool.pageRedirects ?? []).map(redirect),
        ],
      },
      // The refresh token's, which the client renews its token with.
      refreshTokenValidity: signInLife(pool.signInLife),
    });
    // Left out, Cognito also lets a client send a person's password.
    const cfnClient = client.node.defaultChild as cognito.CfnUserPoolClient;
    cfnClient.explicitAuthFlows = ["ALLOW_REFRESH_TOKEN_AUTH"];
    // Cognito's own look. Managed login shows no page to a client without one.
    const branding = new cognito.CfnManagedLoginBranding(this, "Branding", {
      userPoolId: userPool.userPoolId,
      clientId: client.userPoolClientId,
      useCognitoProvidedValues: true,
    });
    // A style is for a pool whose domain is on managed login.
    branding.node.addDependency(domain);
    return {
      issuer: userPool.userPoolProviderUrl,
      // One of them will do.
      scopes: addresses.map((address) => `${address}/${brokerScope.scopeName}`),
      told: {
        ZAE_TUNNEL_ISSUER: userPool.userPoolProviderUrl,
        ZAE_TUNNEL_SIGN_IN_ADDRESS: domain.baseUrl(),
        ZAE_TUNNEL_CLIENT_ID: client.userPoolClientId,
        ZAE_TUNNEL_ADDRESSES: addresses.join(" "),
        ZAE_TUNNEL_SCOPE: brokerScope.scopeName,
        ZAE_TUNNEL_SIGNED_OUT: SIGNED_OUT.join(" "),
      },
      lowestAgentVersion: LOWEST_AGENT_VERSION,
    };
  }
}

/** Makes every role and policy of a broker. */
class Roles {
  constructor(
    private readonly scope: Construct,
    private readonly name: string,
    private readonly props: BrokerProps,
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

/**
 * The issuer the broker takes: the construct's own pool, with its settings wherever
 * they are given, or one outside the deployment.
 */
function issuerOf(props: BrokerProps): Made {
  if (props.issuer === undefined) {
    return {
      ownPool: {
        pageRedirects: props.pageRedirects,
        signInLife: props.signInLife,
      },
    };
  }
  // A caller with no types can give anything, a copy of a made one included. A map
  // with weak keys answers nothing for a value that is no object.
  const issuer = issuers.get(props.issuer);
  if (issuer === undefined) {
    throw new Error(
      "issuer takes what a function of BrokerIssuer makes, such as BrokerIssuer.ownPool()",
    );
  }
  // Even where the values agree: one setting holds one issuer's, and a name beside it
  // would be read as a second.
  for (const member of ["signInLife", "pageRedirects"] as const) {
    if (props[member] === undefined) continue;
    throw new Error(
      "ownPool" in issuer
        ? `${member} is a setting of the construct's own pool, and issuer is given: move it into BrokerIssuer.ownPool({ ${member} })`
        : `${member} is a setting of the construct's own pool, and has no meaning at an issuer outside the deployment: leave it out`,
    );
  }
  return issuer;
}

/** What API Gateway checks of a token, and what the Lambda is told of an issuer. */
interface Tokens {
  /** The issuer, as a token names it. */
  readonly issuer: string;
  /** The scopes, one of which a call needs. */
  readonly scopes: string[];
  /** The Lambda's settings of the issuer. */
  readonly told: Record<string, string>;
  /** The lowest version of the agent that the deployment accepts by default. */
  readonly lowestAgentVersion: string;
}

/** An issuer outside the deployment: the broker holds nothing else of it. */
function outside(at: Outside, addresses: string[]): Tokens {
  return {
    issuer: at.url,
    scopes: [at.scope],
    told: {
      ZAE_TUNNEL_ISSUER_AT: at.url,
      ZAE_TUNNEL_ADDRESSES: addresses.join(" "),
      ZAE_TUNNEL_SCOPE: at.scope,
      ...(at.otherScopes.length
        ? { ZAE_TUNNEL_OTHER_SCOPES: at.otherScopes.join(" ") }
        : {}),
      ...(at.clientId === undefined
        ? {}
        : { ZAE_TUNNEL_CLIENT_ID: at.clientId }),
      // With none named the broker names its owners by `sub`, and is told nothing.
      ...(at.subjectClaim === undefined
        ? {}
        : { ZAE_TUNNEL_SUBJECT_CLAIM: at.subjectClaim }),
    },
    lowestAgentVersion: OUTSIDE_ISSUER_AGENT_VERSION,
  };
}

/**
 * An issuer's URL, as a token names it: `https`, with no user, password, query or
 * fragment. It is compared as it is written, so it is taken as it is. One that is not
 * known before the deploy, such as an `Issuer` construct's, the broker checks as it
 * starts.
 */
function issuerUrl(url: string): string {
  if (Token.isUnresolved(url)) return url;
  const parsed = URL.canParse(url) ? new URL(url) : undefined;
  if (
    parsed?.protocol !== "https:" ||
    parsed.hostname === "" ||
    parsed.username !== "" ||
    parsed.password !== "" ||
    url.includes("?") ||
    url.includes("#")
  ) {
    throw new Error(
      `BrokerIssuer.at takes an https URL with no user, password, query or fragment, not ${JSON.stringify(url)}`,
    );
  }
  return url;
}

/**
 * Whether it is a scope as RFC 6749 writes one, section 3.3: printable ASCII but for
 * the space, `"` and `\`. The Lambda is told the scopes with spaces between them.
 */
function isScope(scope: string): boolean {
  return /^[\x21\x23-\x5B\x5D-\x7E]+$/.test(scope);
}

/** The deployment's id, which the construct's own id gives. */
function deploymentId(id: string): string {
  const deployment = id.toLowerCase();
  // A sign-in address takes lower case letters, digits and single hyphens only.
  if (deployment.length > 32 || !/^[a-z0-9]+(-[a-z0-9]+)*$/.test(deployment)) {
    throw new Error(
      `The id of a Broker is in the name of everything it creates: give up to 32 letters, digits and single hyphens between them, not "${id}"`,
    );
  }
  if (/aws|amazon|cognito/.test(deployment)) {
    throw new Error(
      `Cognito takes no name with "aws", "amazon" or "cognito" in it for a sign-in address, and the id of this Broker would be in one: "${id}"`,
    );
  }
  return deployment;
}

function minutes(setting: string, life: Duration): string {
  const seconds = life.toSeconds();
  if (seconds < 60 || seconds > 3600 || seconds % 60 !== 0) {
    throw new Error(
      `${setting} takes whole minutes, from 1 to 60, not ${life.toHumanString()}`,
    );
  }
  return String(seconds / 60);
}

function signInLife(life: Duration | undefined): Duration | undefined {
  if (life === undefined) return undefined;
  // What Cognito takes for a refresh token, "any value between 60 minutes and 10
  // years", given to the client in minutes. It "expires 30 days after your application
  // user signs into your user pool" by default. A refresh with no rotation returns new
  // access and ID tokens only, and rotation "doesn't extend the window", so a sign-in
  // lasts this long whatever the client does (the refresh token page of Cognito's
  // guide, read 2026-12-06: docs.aws.amazon.com/cognito/latest/developerguide/amazon-
  // cognito-user-pools-using-the-refresh-token.html).
  const seconds = life.toSeconds();
  if (seconds < 3600 || seconds > 3650 * 86400 || seconds % 60 !== 0) {
    throw new Error(
      `signInLife takes whole minutes, from an hour to 3650 days, not ${life.toHumanString()}`,
    );
  }
  return life;
}

function codeLimit(limit = 10): string {
  // Their count is one item of the table, which has a size.
  if (!Number.isInteger(limit) || limit < 1 || limit > 1000) {
    throw new Error(
      `registrationCodeLimit takes a whole number, from 1 to 1000, not ${limit}`,
    );
  }
  return String(limit);
}

/**
 * The most starts a cap on starts in a day takes. They are counted in one item of the
 * table, which has a size.
 */
const MOST_STARTS = 5000;

function limit(setting: string, limit: number, most: number): string {
  if (!Number.isInteger(limit) || limit < 1 || limit > most) {
    throw new Error(
      `${setting} takes a whole number, from 1 to ${most}, not ${limit}`,
    );
  }
  return String(limit);
}

function version(
  setting: "lowestAgentVersion" | "lowestClientVersion",
  version: string,
): string {
  // As Semantic Versioning has it, which is how an agent or a client reads it.
  if (!/^(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(version)) {
    throw new Error(
      `${setting} takes a version of zae-tunnel, such as 0.1.0, not "${version}"`,
    );
  }
  return version;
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
function pageAddress(address: string): URL | undefined {
  if (!URL.canParse(address)) return undefined;
  const url = new URL(address);
  const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  const safe =
    url.protocol === "https:" || (url.protocol === "http:" && loopback);
  return safe && !url.hostname.includes("*") ? url : undefined;
}

/**
 * The broker's URL at a domain name, in the one form that a client sends and a token
 * names. It is compared as it is written.
 */
function address(domainName: string): string {
  const name = domainName.toLowerCase();
  const url = `https://${name}`;
  if (
    name.includes("*") ||
    !URL.canParse(url) ||
    new URL(url).hostname !== name
  ) {
    throw new Error(
      `domains takes names of one address each, such as tunnel.example.com, with no wildcard, not "${domainName}"`,
    );
  }
  return url;
}

function redirect(address: string): string {
  if (Token.isUnresolved(address)) return address;
  if (!pageAddress(address) || address.includes("#")) {
    throw new Error(
      `pageRedirects takes https addresses, or http ones on localhost, with no "#" or wildcard, not "${address}"`,
    );
  }
  return address;
}

function origin(address: string): string {
  if (Token.isUnresolved(address)) return address;
  if (pageAddress(address)?.origin !== address) {
    throw new Error(
      `pageOrigins takes origins as a browser sends them, such as https://app.example.com, or an http one on localhost, with no wildcard, not "${address}"`,
    );
  }
  return address;
}
