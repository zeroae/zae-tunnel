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

/** Top-level string claims in an external provider's signed access token. */
export interface OidcClaims {
  /** Immutable, unique, never reassigned user UUID. */
  readonly subject: string;
  /** Claim naming the public client that obtained the token. */
  readonly client: string;
  /** Provider-controlled claim distinguishing access tokens from ID tokens. */
  readonly tokenKind: string;
  /** Exact value of tokenKind in an access token. */
  readonly accessValue: string;
}

/** An existing provider with an OpenID Connect discovery document. */
export interface OidcProvider {
  /** Exact HTTPS issuer of this realm or authorization server. */
  readonly issuer: string;
  /** Public native client registered at the provider. */
  readonly clientId: string;
  /** One API permission emitted in the access token's scope. */
  readonly scope: string;
  /** How to identify the caller of a protected route. */
  readonly claims: OidcClaims;
}

interface SignInSettings {
  issuer: string;
  clientId: string;
  scope: string;
  authorizationScopes: string[];
  environment: Record<string, string>;
}

/** Settings of a broker. All are optional. */
export interface BrokerProps {
  /** Use an existing OpenID provider. By default the construct creates a Cognito user pool. */
  readonly oidc?: OidcProvider;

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
   * How long a person's sign-in lasts, in whole minutes: from an hour to 3650 days. It
   * runs from when they sign in, and renewing a token does not lengthen it, so a person
   * signs in again this long after they last did, used or not. It is also how long a
   * listener that they saved on a machine keeps working with nobody there: after it, the
   * machine's agent waits for them to sign in again.
   *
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

    const deployment = deploymentId(id, props.oidc === undefined);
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
    const signIn =
      props.oidc === undefined
        ? this.signIn(name, addresses, props, keep, removalPolicy)
        : externalProvider(props.oidc, props);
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
        ZAE_TUNNEL_ISSUER: signIn.issuer,
        ...signIn.environment,
        ZAE_TUNNEL_CLIENT_ID: signIn.clientId,
        ZAE_TUNNEL_ADDRESSES: addresses.join(" "),
        ZAE_TUNNEL_SCOPE: signIn.scope,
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
        ZAE_TUNNEL_LOWEST_AGENT_VERSION: agentVersion(props.lowestAgentVersion),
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
      defaultAuthorizer: new HttpJwtAuthorizer("Authorizer", signIn.issuer, {
        authorizerName: name,
        // Only the broker's own addresses. With a client's id here, API Gateway
        // would take a token that names no audience.
        jwtAudience: addresses,
      }),
      // One of them will do.
      defaultAuthorizationScopes: signIn.authorizationScopes,
      corsPreflight: origins.length
        ? {
            allowOrigins: origins,
            allowMethods: METHODS.map(
              (method) => apigateway.CorsHttpMethod[method],
            ),
            allowHeaders: ["authorization", "content-type"],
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
    // The metadata document, and the keys that an agent checks grants with.
    for (const document of ["zae-tunnel", "jwks.json"]) {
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
    props: BrokerProps,
    keep: boolean,
    removalPolicy: RemovalPolicy,
  ): SignInSettings {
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
          ...(props.pageRedirects ?? []).map(redirect),
        ],
        logoutUrls: [
          ...SIGNED_OUT,
          ...(props.pageRedirects ?? []).map(redirect),
        ],
      },
      // The refresh token's, which the client renews its token with.
      refreshTokenValidity: signInLife(props.signInLife),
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
      authorizationScopes: addresses.map(
        (address) => `${address}/${brokerScope.scopeName}`,
      ),
      environment: {
        ZAE_TUNNEL_SIGN_IN_ADDRESS: domain.baseUrl(),
        ZAE_TUNNEL_SIGNED_OUT: SIGNED_OUT.join(" "),
      },
      clientId: client.userPoolClientId,
      scope: brokerScope.scopeName,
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

function externalProvider(
  provider: OidcProvider,
  props: BrokerProps,
): SignInSettings {
  if (props.signInLife || props.pageRedirects) {
    throw new Error(
      "Configure token lifetimes and redirects at the external OIDC provider.",
    );
  }
  const issuer = new URL(provider.issuer);
  if (
    issuer.protocol !== "https:" ||
    issuer.username ||
    issuer.password ||
    /[?#]/.test(provider.issuer) ||
    (provider.issuer !== issuer.href && provider.issuer !== issuer.origin)
  ) {
    throw new Error(
      "oidc.issuer must be a canonical HTTPS issuer without credentials, query or fragment",
    );
  }
  if (
    typeof provider.clientId !== "string" ||
    !/^[A-Za-z0-9._-]+$/.test(provider.clientId) ||
    typeof provider.scope !== "string" ||
    !/^[A-Za-z0-9:._/-]+$/.test(provider.scope) ||
    ["openid", "offline_access"].includes(provider.scope)
  ) {
    throw new Error("oidc needs a public client ID and a dedicated API scope");
  }
  const { subject, client, tokenKind, accessValue } = provider.claims;
  const names = [subject, client, tokenKind];
  if (
    names.some(
      (n) =>
        typeof n !== "string" ||
        !/^[A-Za-z0-9_]{1,64}$/.test(n) ||
        ["iss", "aud", "scope", "exp", "iat", "nbf"].includes(n),
    ) ||
    new Set(names).size !== names.length ||
    typeof accessValue !== "string" ||
    !/^[!-~]+$/.test(accessValue)
  ) {
    throw new Error(
      "oidc.claims needs distinct subject, client and tokenKind claim names and an accessValue",
    );
  }
  return {
    issuer: provider.issuer,
    scope: provider.scope,
    clientId: provider.clientId,
    authorizationScopes: [provider.scope],
    environment: {
      ZAE_TUNNEL_OIDC_CLAIMS: JSON.stringify({
        subject,
        client,
        tokenKind,
        accessValue,
      }),
    },
  };
}

/** The deployment's id, which the construct's own id gives. */
function deploymentId(id: string, userPool: boolean): string {
  const deployment = id.toLowerCase();
  // A sign-in address takes lower case letters, digits and single hyphens only.
  if (deployment.length > 32 || !/^[a-z0-9]+(-[a-z0-9]+)*$/.test(deployment)) {
    throw new Error(
      `The id of a Broker is in the name of everything it creates: give up to 32 letters, digits and single hyphens between them, not "${id}"`,
    );
  }
  if (userPool && /aws|amazon|cognito/.test(deployment)) {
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

function agentVersion(version = LOWEST_AGENT_VERSION): string {
  // As Semantic Versioning has it, which is how an agent reads it.
  if (!/^(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/.test(version)) {
    throw new Error(
      `lowestAgentVersion takes a version of zae-tunnel, such as 0.1.0, not "${version}"`,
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
