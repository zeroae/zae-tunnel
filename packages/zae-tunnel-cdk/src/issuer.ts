import { join } from "node:path";
import {
  type CfnResource,
  Duration,
  Lazy,
  RemovalPolicy,
  Stack,
  Token,
} from "aws-cdk-lib";
import * as apigateway from "aws-cdk-lib/aws-apigatewayv2";
import { HttpLambdaIntegration } from "aws-cdk-lib/aws-apigatewayv2-integrations";
import * as dynamodb from "aws-cdk-lib/aws-dynamodb";
import * as iam from "aws-cdk-lib/aws-iam";
import * as kms from "aws-cdk-lib/aws-kms";
import * as lambda from "aws-cdk-lib/aws-lambda";
import * as logs from "aws-cdk-lib/aws-logs";
import { Construct } from "constructs";
import { DURABLE, origin, Roles } from "./shared";

/**
 * Who of a GitHub organisation may have a token for one broker: its policy at the issuer.
 * A broker with no policy gets no token.
 */
export interface IssuerAdmission {
  /**
   * Every address of the broker, as its clients write it: its `addresses`. A token names
   * the one a client asked for in `aud`.
   */
  readonly addresses: string[];

  /** The organisation's login at GitHub, as in `https://github.com/<organization>`. */
  readonly organization: string;

  /**
   * The teams of the organisation whose members are admitted, by their names as GitHub
   * writes them in a URL. The issuer asks GitHub by each team's id, which it keeps from
   * the first time the name resolves.
   *
   * @default - none: nobody is admitted, unless `wholeOrganization` says otherwise
   */
  readonly teams?: string[];

  /**
   * GitHub's id of a team of `teams`, written beside its name, where the name is to mean
   * the team that has it now and not the one the issuer kept: such as after a team was
   * deleted or renamed and another took its name.
   *
   * @default - none: each name means the team it first resolved to
   */
  readonly teamIds?: { [team: string]: number };

  /**
   * Whether every member of the organisation is admitted. Only this admits them all: no
   * `teams` is never read as everyone.
   *
   * @default false
   */
  readonly wholeOrganization?: boolean;
}

/** A client registered at the issuer beforehand, which no client document names. */
export interface IssuerRegisteredClient {
  /** Its client id. */
  readonly clientId: string;

  /**
   * The addresses it may be sent back to after a sign-in: `https`, or `http` on
   * `127.0.0.1` or `[::1]`, at any port.
   */
  readonly redirectUris: string[];
}

/**
 * The GitHub App the issuer signs people in as, and asks GitHub as. None of it is a
 * secret: the App's private key is in a KMS key, and its client secret in a parameter.
 */
export interface IssuerGitHubApp {
  /** The App's id, which its own tokens name as their issuer. */
  readonly appId: string;

  /** The App's client id, which a person signs in to GitHub with. */
  readonly clientId: string;

  /** The id of the App's installation in the organisation. */
  readonly installationId: string;

  /**
   * The ARN of the KMS key that holds the App's private key as imported material: an RSA
   * 2048 key whose use is to sign. The issuer signs with it and cannot read it.
   */
  readonly keyArn: string;

  /**
   * The name of the `SecureString` parameter that holds the App's client secret, in the
   * issuer's account and region. The issuer reads it as it starts.
   */
  readonly clientSecretParameter: string;

  /**
   * The name of a separate SecureString for verifying GitHub's signed webhook pings.
   * The setup wizard prints this name after the issuer stores the generated secret.
   *
   * @default No webhook endpoint or additional parameter grant.
   */
  readonly webhookSecretParameter?: string;
}

/**
 * The registration of a new GitHub App at the issuer, which the setup script starts
 * (`scripts/github-app-wizard.sh`). None of it is a secret.
 */
export interface IssuerGitHubAppSetup {
  /** The organisation's login at GitHub, which the App is registered under. */
  readonly organization: string;

  /**
   * The name of the `SecureString` parameter the App's client secret goes into, in the
   * issuer's account and region, which is not there yet: a new App's secret is never
   * written over one that is.
   *
   * @default "/zae-tunnel/github-app-client-secret"
   */
  readonly clientSecretParameter?: string;
}

/** Settings of an issuer. All are optional. */
export interface IssuerProps {
  /**
   * Who may have a token for each broker: one policy for each, with every address it has.
   * A broker with no policy gets no token. `admit` adds one later.
   *
   * @default - none: no broker gets a token
   */
  readonly admissions?: IssuerAdmission[];

  /**
   * The exact addresses of the client documents of the clients the issuer takes, such as
   * the command line's, `https://zeroae.github.io/zae-tunnel/oauth/cli.json`. The issuer
   * fetches a document only from an address listed here.
   *
   * @default - none
   */
  readonly clientDocuments?: string[];

  /**
   * The clients registered beforehand, each by its exact client id.
   *
   * @default - none
   */
  readonly registeredClients?: IssuerRegisteredClient[];

  /**
   * How long a sign-in lasts, from the sign-in at GitHub, whatever was renewed in between.
   *
   * @default Duration.hours(8)
   */
  readonly signInLife?: Duration;

  /**
   * How long an access token lasts. A person taken off a team keeps the token they have
   * until it runs out.
   *
   * @default Duration.minutes(5)
   */
  readonly accessTokenLife?: Duration;

  /**
   * The origins whose pages may read the issuer's metadata and call its token and
   * revocation endpoints, each as a browser sends it: `https://app.example.com`.
   *
   * @default - none
   */
  readonly pageOrigins?: string[];

  /**
   * The GitHub App. Without one the issuer serves its metadata and its keys, and refuses
   * every sign-in: the first deploy, before the App is registered with the issuer's
   * address in its callback.
   *
   * @default - none yet
   */
  readonly gitHubApp?: IssuerGitHubApp;

  /**
   * Registers a new GitHub App at this issuer, for the deploy before the App: the issuer
   * serves a registration under `/setup/github`, which a person starts with the setup
   * script, and may import the App's private key into a KMS key made for it and put its
   * client and webhook secrets into separate parameters. With `gitHubApp` the next deploy,
   * which gives the issuer its App, takes the registration and its grants away, and the
   * App's key stays, out of the stack.
   *
   * The key is made with no material, and bills from this deploy on.
   *
   * @default - none: an App that exists is set up by the setup script alone
   */
  readonly gitHubAppSetup?: IssuerGitHubAppSetup;

  /**
   * Whether the issuer is meant to be thrown away.
   *
   * By default its table and its token key stay when the stack is deleted, the table is
   * protected from deletion and has point-in-time recovery, as a broker's are. A table
   * that stays keeps its name, so the same id cannot be deployed again until the table
   * is imported or removed. This switches all of that off.
   *
   * @default false
   */
  readonly disposable?: boolean;

  /**
   * The format of the name of the issuer's role, as a broker's `roleNameFormat`.
   *
   * @default - CloudFormation picks the name
   */
  readonly roleNameFormat?: string;

  /**
   * The format of the name of the issuer's policy, as a broker's `policyNameFormat`.
   *
   * @default - CloudFormation picks the name
   */
  readonly policyNameFormat?: string;

  /**
   * The permissions boundary of the issuer's role.
   *
   * @default - no boundary
   */
  readonly permissionsBoundary?: iam.IManagedPolicy;
}

/** The issuer's table's key, as its program has it (`crates/zae-tunnel-issuer/src/store.rs`). */
const KEY = "pk";
/** The index that finds a family's tokens, and the attribute it is by. */
const FAMILIES = "families";
const FAMILY = "family";
/** The attribute DynamoDB's time to live reads. */
const EXPIRES = "expires";

const ISSUER_URL =
  "It owns the issuer's URL, which is the `iss` of every token the issuer signs, the issuer that each broker at it is given, part of the name of every owner of a tunnel at those brokers, and the GitHub App's callback. A new API has a new URL: each broker refuses the issuer's tokens until it is deployed with the new one, the App's callback has to be changed at GitHub, and every owner is named anew, so the tunnels they have are nobody's. Keeping the issuer's table and its keys does not bring the URL back.";

/**
 * An issuer of zae-tunnel's own, which signs the tokens a broker takes and admits people
 * to each broker by GitHub organisation and team: a Lambda behind an HTTP API, a table and
 * a KMS key that signs its tokens. Nothing of it runs all month.
 */
export class Issuer extends Construct {
  /**
   * The issuer's URL: the `iss` of its tokens, which a broker is given as
   * `BrokerIssuer.at(url)`.
   */
  public readonly url: string;

  /**
   * The GitHub App's callback URL, which the App is registered with once the issuer is
   * deployed: the issuer's sign-in at GitHub comes back there.
   */
  public readonly gitHubCallback: string;

  /** The policies, in the order given. */
  private readonly policies: object[] = [];

  /** The literal addresses that a policy names, so that no two name one. */
  private readonly admitted = new Set<string>();

  constructor(scope: Construct, id: string, props: IssuerProps = {}) {
    super(scope, id);
    const base = `zae-tunnel-${id.toLowerCase()}`;
    const name = `${base}-issuer`;
    const app = props.gitHubApp && gitHubApp(props.gitHubApp);
    // Checked whether or not it is used, so that a mistake is found at any deploy.
    const registration =
      props.gitHubAppSetup && gitHubAppSetup(props.gitHubAppSetup);
    const registering = app === undefined ? registration : undefined;
    for (const admission of props.admissions ?? []) this.admit(admission);
    const accessToken = life(
      "accessTokenLife",
      props.accessTokenLife ?? Duration.minutes(5),
      MOST_ACCESS_TOKEN_MINUTES,
    );
    const signIn = life(
      "signInLife",
      props.signInLife ?? Duration.hours(8),
      MOST_SIGN_IN_MINUTES,
    );
    if (signIn < accessToken) {
      throw new Error(
        `signInLife takes at least the access token's life, ${accessToken} minutes, not ${signIn}`,
      );
    }
    const stack = Stack.of(this);
    const keep = !(props.disposable ?? false);
    const removalPolicy = keep
      ? RemovalPolicy.RETAIN_ON_UPDATE_OR_DELETE
      : RemovalPolicy.DESTROY;

    const table = new dynamodb.Table(this, "Table", {
      tableName: name,
      partitionKey: { name: KEY, type: dynamodb.AttributeType.STRING },
      billingMode: dynamodb.BillingMode.PAY_PER_REQUEST,
      timeToLiveAttribute: EXPIRES,
      pointInTimeRecoverySpecification: { pointInTimeRecoveryEnabled: keep },
      deletionProtection: keep,
      removalPolicy,
    });
    table.addGlobalSecondaryIndex({
      indexName: FAMILIES,
      partitionKey: { name: FAMILY, type: dynamodb.AttributeType.STRING },
      projectionType: dynamodb.ProjectionType.KEYS_ONLY,
    });
    // Signs the issuer's tokens as RS256, which API Gateway's JWT authorizer takes.
    const tokenKey = new kms.Key(this, "TokenKey", {
      alias: name,
      keySpec: kms.KeySpec.RSA_2048,
      keyUsage: kms.KeyUsage.SIGN_VERIFY,
      removalPolicy,
    });

    // The App's key, empty until the registration imports the App's private key into it.
    // It stays when the next deploy drops it from the stack: it then holds the App's key.
    let appKey: kms.CfnKey | undefined;
    if (registering !== undefined) {
      appKey = new kms.CfnKey(this, "AppKey", {
        origin: "EXTERNAL",
        keySpec: "RSA_2048",
        keyUsage: "SIGN_VERIFY",
        description: `zae-tunnel: the private key of the GitHub App of ${registering.organization}, imported`,
      });
      appKey.applyRemovalPolicy(RemovalPolicy.RETAIN_ON_UPDATE_OR_DELETE);
    }

    const logGroup = new logs.LogGroup(this, "LogGroup", {
      logGroupName: `/aws/lambda/${name}`,
      retention: logs.RetentionDays.ONE_MONTH,
      removalPolicy: RemovalPolicy.DESTROY,
    });
    // The issuer's role is the Lambda's own, and holds nothing of a broker's.
    const role = new Roles(this, base, props).role({
      id: "Issuer",
      principal: new iam.ServicePrincipal("lambda.amazonaws.com"),
      statements: [
        new iam.PolicyStatement({
          actions: ["logs:CreateLogStream", "logs:PutLogEvents"],
          resources: [logGroup.logGroupArn],
        }),
        new iam.PolicyStatement({
          actions: [
            "dynamodb:ConditionCheckItem",
            "dynamodb:DeleteItem",
            "dynamodb:GetItem",
            "dynamodb:PutItem",
            "dynamodb:UpdateItem",
          ],
          resources: [table.tableArn],
        }),
        new iam.PolicyStatement({
          actions: ["dynamodb:Query"],
          resources: [`${table.tableArn}/index/${FAMILIES}`],
        }),
        new iam.PolicyStatement({
          actions: ["kms:GetPublicKey", "kms:Sign"],
          resources: [tokenKey.keyArn],
        }),
        ...(app === undefined ? [] : this.appStatements(app)),
        ...(appKey === undefined || registering === undefined
          ? []
          : this.registrationStatements(appKey.attrArn, registering.parameter)),
      ],
    });

    // No authorizer: everyone who calls an issuer has no token yet.
    const api = new apigateway.HttpApi(this, "Api", { apiName: name });
    // AWS's own hostname for the API is its id, so a new API is a new URL, and the
    // update procedure stops a change set that would replace or remove this one
    // (bin/update.mjs).
    (api.node.defaultChild as CfnResource).addMetadata(DURABLE, ISSUER_URL);
    this.url = api.apiEndpoint;
    // The program's route (crates/zae-tunnel-issuer/src/sign_in.rs, CALLBACK).
    this.gitHubCallback = `${this.url}/github/callback`;
    const issuer = new lambda.Function(this, "Function", {
      functionName: name,
      runtime: lambda.Runtime.PROVIDED_AL2023,
      architecture: lambda.Architecture.ARM_64,
      handler: "bootstrap",
      code: lambda.Code.fromAsset(join(__dirname, "issuer.zip")),
      role,
      logGroup,
      // Under the 30 seconds an HTTP API waits for its integration (API Gateway's quotas
      // for HTTP APIs), so that a slow call ends as the issuer's answer, not the API's.
      timeout: Duration.seconds(28),
      environment: {
        ZAE_TUNNEL_ISSUER: this.url,
        ZAE_TUNNEL_ISSUER_TABLE: table.tableName,
        ZAE_TUNNEL_ISSUER_TOKEN_KEYS: tokenKey.keyId,
        // Read as the stack is synthesised, so that `admit` adds to it.
        ZAE_TUNNEL_ISSUER_ADMISSIONS: Lazy.string({
          produce: () => stack.toJsonString(this.policies),
        }),
        ZAE_TUNNEL_ISSUER_CLIENTS: stack.toJsonString(
          clients(props.clientDocuments ?? [], props.registeredClients ?? []),
        ),
        ZAE_TUNNEL_ISSUER_PAGE_ORIGINS: stack.toJsonString(
          (props.pageOrigins ?? []).map(origin),
        ),
        ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES: String(signIn),
        ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES: String(accessToken),
        ...(appKey === undefined || registering === undefined
          ? {}
          : {
              ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION: registering.organization,
              ZAE_TUNNEL_ISSUER_SETUP_KEY: appKey.attrArn,
              ZAE_TUNNEL_ISSUER_SETUP_SECRET_PARAMETER: registering.parameter,
            }),
        ...(app === undefined
          ? {}
          : {
              ZAE_TUNNEL_ISSUER_APP_ID: app.appId,
              ZAE_TUNNEL_ISSUER_APP_CLIENT_ID: app.clientId,
              ZAE_TUNNEL_ISSUER_APP_INSTALLATION: app.installationId,
              ZAE_TUNNEL_ISSUER_APP_KEY: app.keyArn,
              ZAE_TUNNEL_ISSUER_APP_SECRET_PARAMETER: app.clientSecretParameter,
              ...(app.webhookSecretParameter === undefined
                ? {}
                : {
                    ZAE_TUNNEL_ISSUER_WEBHOOK_PARAMETER:
                      app.webhookSecretParameter,
                  }),
            }),
      },
    });
    // API Gateway answers no preflight itself: with no CORS of its own it passes OPTIONS
    // on, and the issuer answers a page of an origin it lists.
    api.addRoutes({
      path: "/{proxy+}",
      methods: [
        apigateway.HttpMethod.GET,
        apigateway.HttpMethod.POST,
        apigateway.HttpMethod.OPTIONS,
      ],
      integration: new HttpLambdaIntegration("Integration", issuer, {
        scopePermissionToRoute: false,
      }),
    });
  }

  /**
   * Admits people to one more broker, by its policy: as one of `admissions`, for a broker
   * made after the issuer.
   */
  public admit(admission: IssuerAdmission): void {
    const { addresses, organization, wholeOrganization = false } = admission;
    const teams = admission.teams ?? [];
    if (addresses.length === 0) {
      throw new Error(
        `admissions takes every address of a broker, and the policy for ${organization} has none`,
      );
    }
    for (const address of addresses) {
      // A broker's own address is a token until deploy, and one token is one address: a
      // repeat is refused here, as the issuer's program would refuse it at every start.
      if (!Token.isUnresolved(address)) brokerAddress(address);
      if (this.admitted.has(address)) {
        throw new Error(`admissions names ${address} in two policies`);
      }
      this.admitted.add(address);
    }
    if (!/^[A-Za-z0-9](-?[A-Za-z0-9]){0,38}$/.test(organization)) {
      throw new Error(
        `admissions takes an organisation's login at GitHub, not ${JSON.stringify(organization)}`,
      );
    }
    const named = new Set<string>();
    for (const team of teams) {
      if (!/^[^\s/]+$/.test(team) || named.has(team)) {
        throw new Error(
          `teams takes each team's name once, as GitHub writes it in a URL, not ${JSON.stringify(team)}`,
        );
      }
      named.add(team);
    }
    const ids = admission.teamIds ?? {};
    for (const [team, id] of Object.entries(ids)) {
      if (!named.has(team) || !Number.isSafeInteger(id) || id < 1) {
        throw new Error(
          `teamIds takes GitHub's id of a team of teams, a whole number, not ${JSON.stringify(team)}: ${id}`,
        );
      }
    }
    if (wholeOrganization && teams.length > 0) {
      throw new Error(
        `admissions takes teams or the whole organisation, and the policy for ${organization} names both`,
      );
    }
    this.policies.push({
      addresses,
      organization,
      ...(wholeOrganization
        ? { whole_organization: true }
        : {
            teams: teams.map((team) =>
              ids[team] === undefined
                ? { name: team }
                : { name: team, id: ids[team] },
            ),
          }),
    });
  }

  /**
   * What the issuer does to register the App, for the deploy before it alone: it imports
   * the App's private key into the one key made for it and signs with it, and puts the
   * client and webhook secrets into separate parameters. Setup checks both are free.
   */
  private registrationStatements(
    keyArn: string,
    parameter: string,
  ): iam.PolicyStatement[] {
    const parameters = [
      this.parameterArn(parameter),
      this.parameterArn(webhookParameter(parameter)),
    ];
    return [
      new iam.PolicyStatement({
        actions: [
          "kms:DescribeKey",
          "kms:GetParametersForImport",
          "kms:ImportKeyMaterial",
          "kms:Sign",
        ],
        resources: [keyArn],
      }),
      new iam.PolicyStatement({
        actions: ["ssm:GetParameter", "ssm:PutParameter"],
        resources: parameters,
      }),
      // Systems Manager's guide says the write of a standard SecureString needs
      // kms:Encrypt, and shows no policy of its own key that would give it (ADR-0000-001).
      // That key's ARN is not known here, so the grant is held by its conditions.
      new iam.PolicyStatement({
        actions: ["kms:Encrypt"],
        resources: [
          Stack.of(this).formatArn({
            service: "kms",
            resource: "key",
            resourceName: "*",
          }),
        ],
        conditions: {
          StringEquals: {
            "kms:EncryptionContext:PARAMETER_ARN": parameters,
            "kms:ViaService": `ssm.${Stack.of(this).region}.${Stack.of(this).urlSuffix}`,
          },
        },
      }),
    ];
  }

  private parameterArn(name: string): string {
    return Stack.of(this).formatArn({
      service: "ssm",
      resource: "parameter",
      resourceName: name.replace(/^\//, ""),
    });
  }

  /**
   * What the issuer does with the App: it signs with the App's key, and reads the App's
   * client secret and, when configured, its webhook secret.
   */
  private appStatements(app: IssuerGitHubApp): iam.PolicyStatement[] {
    const parameters = [this.parameterArn(app.clientSecretParameter)];
    if (app.webhookSecretParameter !== undefined) {
      parameters.push(this.parameterArn(app.webhookSecretParameter));
    }
    return [
      // Signing alone, and nothing else of the key: not even its public half.
      new iam.PolicyStatement({
        actions: ["kms:Sign"],
        resources: [app.keyArn],
      }),
      // A parameter of AWS's own key for Systems Manager, as the setup script makes it,
      // which the role decrypts through Systems Manager with no grant of the key's
      // (docs/research/2026-12-04-aws-session-behaviour.md, fact 13).
      new iam.PolicyStatement({
        actions: ["ssm:GetParameter"],
        resources: parameters,
      }),
    ];
  }
}

/**
 * The App, as the issuer takes it. Its ids are GitHub's, which are numbers but for the
 * client id. The key is named by its ARN, since a grant names a key by its ARN and an
 * alias's grants none of its key's.
 */
function gitHubApp(app: IssuerGitHubApp): IssuerGitHubApp {
  for (const member of ["appId", "installationId"] as const) {
    const value = app[member];
    if (!Token.isUnresolved(value) && !/^[1-9][0-9]*$/.test(value)) {
      throw new Error(
        `gitHubApp.${member} takes GitHub's id, a whole number, not ${JSON.stringify(value)}`,
      );
    }
  }
  if (!Token.isUnresolved(app.clientId) && !/^\S+$/.test(app.clientId)) {
    throw new Error(
      `gitHubApp.clientId takes the App's client id, not ${JSON.stringify(app.clientId)}`,
    );
  }
  if (
    !Token.isUnresolved(app.keyArn) &&
    !/^arn:aws[a-z-]*:kms:[a-z0-9-]+:[0-9]{12}:key\/[A-Za-z0-9-]+$/.test(
      app.keyArn,
    )
  ) {
    throw new Error(
      `gitHubApp.keyArn takes the ARN of a KMS key, arn:aws:kms:<region>:<account>:key/<id>, not ${JSON.stringify(app.keyArn)}`,
    );
  }
  parameterName("gitHubApp.clientSecretParameter", app.clientSecretParameter);
  if (app.webhookSecretParameter !== undefined) {
    parameterName(
      "gitHubApp.webhookSecretParameter",
      app.webhookSecretParameter,
    );
    if (
      app.webhookSecretParameter.replace(/^\//, "") ===
      app.clientSecretParameter.replace(/^\//, "")
    ) {
      throw new Error(
        "gitHubApp.webhookSecretParameter must differ from clientSecretParameter",
      );
    }
  }
  return app;
}

// Mirrors webhook::parameter in crates/zae-tunnel-issuer/src/webhook.rs.
function webhookParameter(parameter: string): string {
  const name = `${parameter}-webhook`;
  parameterName(
    "gitHubAppSetup.clientSecretParameter with -webhook appended",
    name,
  );
  return name;
}

/** A parameter's name by Systems Manager's own rule: a name with a path begins with "/". */
function parameterName(setting: string, parameter: string): void {
  if (
    Token.isUnresolved(parameter) ||
    !/^[A-Za-z0-9_.\-/]{1,1011}$/.test(parameter) ||
    (parameter.includes("/") && !parameter.startsWith("/")) ||
    parameter.includes("//")
  ) {
    throw new Error(
      `${setting} takes a parameter's name as it is written, such as /zae-tunnel/github-app-client-secret, not ${JSON.stringify(parameter)}`,
    );
  }
}

/** The registration, as the issuer takes it, with its parameter's name. */
function gitHubAppSetup(setup: IssuerGitHubAppSetup): {
  organization: string;
  parameter: string;
} {
  const { organization } = setup;
  if (
    Token.isUnresolved(organization) ||
    !/^[A-Za-z0-9](-?[A-Za-z0-9]){0,38}$/.test(organization)
  ) {
    throw new Error(
      `gitHubAppSetup.organization takes an organisation's login at GitHub, not ${JSON.stringify(organization)}`,
    );
  }
  const parameter =
    setup.clientSecretParameter ?? "/zae-tunnel/github-app-client-secret";
  parameterName("gitHubAppSetup.clientSecretParameter", parameter);
  return { organization, parameter };
}

/**
 * The longest an access token lasts: an hour, in minutes. Exported for the tests; jsii
 * leaves a constant out of the package's API.
 */
export const MOST_ACCESS_TOKEN_MINUTES = 60;
/** The longest a sign-in lasts: 3650 days, as the construct's own pool's, in minutes. */
export const MOST_SIGN_IN_MINUTES = 3650 * 24 * 60;

/** A life in whole minutes, from one to `most`. */
function life(setting: string, given: Duration, most: number): number {
  const seconds = given.toSeconds();
  if (seconds < 60 || seconds > most * 60 || seconds % 60 !== 0) {
    throw new Error(
      `${setting} takes whole minutes, from 1 to ${most}, not ${given.toHumanString()}`,
    );
  }
  return seconds / 60;
}

/**
 * A broker's address, as a client writes it and a token names it in `aud`: `https`, a host
 * and nothing after it.
 */
function brokerAddress(address: string): void {
  const url = URL.canParse(address) ? new URL(address) : undefined;
  if (url?.protocol !== "https:" || url.origin !== address) {
    throw new Error(
      `admissions takes a broker's addresses as its clients write them, such as https://tunnel.example.com, not ${JSON.stringify(address)}`,
    );
  }
}

/** The clients the issuer takes, as its program reads them. */
function clients(
  documents: string[],
  registered: IssuerRegisteredClient[],
): object {
  const listed = new Set<string>();
  const once = (setting: string, id: string) => {
    if (listed.has(id)) {
      throw new Error(`${setting} lists ${JSON.stringify(id)} twice`);
    }
    listed.add(id);
  };
  for (const document of documents) {
    if (Token.isUnresolved(document)) continue;
    const url = URL.canParse(document) ? new URL(document) : undefined;
    // The document's own address is its client id, which names a document and no site.
    if (
      url?.protocol !== "https:" ||
      url.pathname === "/" ||
      url.username !== "" ||
      url.password !== "" ||
      document.includes("#")
    ) {
      throw new Error(
        `clientDocuments takes the exact https addresses of client documents, such as https://zeroae.github.io/zae-tunnel/oauth/cli.json, not ${JSON.stringify(document)}`,
      );
    }
    once("clientDocuments", document);
  }
  for (const { clientId, redirectUris } of registered) {
    if (!/^\S+$/.test(clientId)) {
      throw new Error(
        `registeredClients takes a client id, not ${JSON.stringify(clientId)}`,
      );
    }
    once("registeredClients", clientId);
    if (redirectUris.length === 0) {
      throw new Error(
        `registeredClients takes at least one redirect for ${clientId}`,
      );
    }
    for (const uri of redirectUris) {
      if (Token.isUnresolved(uri)) continue;
      const url = URL.canParse(uri) ? new URL(uri) : undefined;
      const loopback =
        url?.protocol === "http:" &&
        ["127.0.0.1", "[::1]"].includes(url.hostname);
      if ((url?.protocol !== "https:" && !loopback) || uri.includes("#")) {
        throw new Error(
          `registeredClients takes redirects on https, or http on 127.0.0.1 or [::1], with no "#", not ${JSON.stringify(uri)}`,
        );
      }
    }
  }
  return {
    documents,
    registered: registered.map(({ clientId, redirectUris }) => ({
      client_id: clientId,
      redirect_uris: redirectUris,
    })),
  };
}
