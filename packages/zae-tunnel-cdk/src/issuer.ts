// PROTOTYPE (issue #352), throwaway: an issuer of ours that admits people by GitHub
// organisation and team, for the proof's stack alone. `crates/zae-tunnel-issuer` is
// its program, and `PROTOTYPE.md` there says what it is for.
import { join } from "node:path";
import { Duration, RemovalPolicy, Stack } from "aws-cdk-lib";
import * as apigateway from "aws-cdk-lib/aws-apigatewayv2";
import { HttpLambdaIntegration } from "aws-cdk-lib/aws-apigatewayv2-integrations";
import * as dynamodb from "aws-cdk-lib/aws-dynamodb";
import * as iam from "aws-cdk-lib/aws-iam";
import * as kms from "aws-cdk-lib/aws-kms";
import * as lambda from "aws-cdk-lib/aws-lambda";
import * as logs from "aws-cdk-lib/aws-logs";
import { Construct } from "constructs";

/** Who is admitted to one resource. */
export interface IssuerAdmission {
  /** The resource's address: a broker's URL, as its clients write it. */
  readonly address: string;
  /** The GitHub organisation, by its name. */
  readonly organization: string;
  /** Its teams, by their slugs. A person in any is admitted, and none admits nobody. */
  readonly teams: string[];
}

/** A client registered beforehand. */
export interface IssuerRegisteredClient {
  /** Its client id. */
  readonly clientId: string;
  /** Its redirects. One on `http://127.0.0.1` names a port, and any port is taken. */
  readonly redirectUris: string[];
}

/** The GitHub App the issuer asks GitHub as. None of these is a secret. */
export interface IssuerGitHubApp {
  /** The App's id. */
  readonly appId: string;
  /** The App's client id. */
  readonly clientId: string;
  /** The id of its installation in the organisation. */
  readonly installationId: string;
}

/** What an issuer is given. */
export interface IssuerProps {
  /** Who is admitted to each resource. A resource that is not here gets no token. */
  readonly admissions: IssuerAdmission[];
  /**
   * The exact URLs of the client ID metadata documents of the clients it takes.
   *
   * @default - none
   */
  readonly clientDocuments?: string[];
  /**
   * The clients registered beforehand.
   *
   * @default - none
   */
  readonly registeredClients?: IssuerRegisteredClient[];
  /**
   * The GitHub App. Without one the stack deploys and the issuer answers nothing,
   * which is what the first deploy is: the App's callback is the issuer's address.
   *
   * @default - none yet
   */
  readonly gitHubApp?: IssuerGitHubApp;
  /**
   * How long after the sign-in at GitHub a sign-in ends.
   *
   * @default Duration.hours(8)
   */
  readonly signInLife?: Duration;
  /**
   * How long an access token lasts.
   *
   * @default Duration.minutes(5)
   */
  readonly accessTokenLife?: Duration;
  /**
   * The origins of the pages that sign in, which may call the token endpoint.
   *
   * @default - none
   */
  readonly pageOrigins?: string[];
  /**
   * The name of the issuer's role and of its policy, where `{name}` is the name
   * the construct gives.
   *
   * @default - the name as the construct gives it
   */
  readonly nameFormat?: string;
  /**
   * The permissions boundary of the issuer's role.
   *
   * @default - none
   */
  readonly permissionsBoundary?: iam.IManagedPolicy;
}

/**
 * An issuer: a Lambda behind an HTTP API, a table, a key that signs its tokens and
 * a key that holds the GitHub App's private key, which is imported by hand.
 *
 * The App's client secret is a `SecureString` parameter made by hand, named
 * `/<name>/github-app-client-secret`: CloudFormation makes no such parameter.
 */
export class Issuer extends Construct {
  /** The issuer's address, which is the `iss` of its tokens. */
  public readonly url: string;
  /** The key that signs the issuer's tokens. */
  public readonly tokenKey: kms.Key;
  /** The key whose material is the GitHub App's private key, once imported. */
  public readonly appKey: kms.Key;
  /** The name of the parameter that holds the App's client secret. */
  public readonly clientSecretParameter: string;

  constructor(scope: Construct, id: string, props: IssuerProps) {
    super(scope, id);
    const name = `zae-tunnel-${id.toLowerCase()}`;
    const removalPolicy = RemovalPolicy.DESTROY;

    const table = new dynamodb.Table(this, "Table", {
      tableName: name,
      partitionKey: { name: "pk", type: dynamodb.AttributeType.STRING },
      billingMode: dynamodb.BillingMode.PAY_PER_REQUEST,
      timeToLiveAttribute: "ttl",
      removalPolicy,
    });
    // Finds a family's tokens, to revoke them.
    const families = "families";
    table.addGlobalSecondaryIndex({
      indexName: families,
      partitionKey: { name: "family", type: dynamodb.AttributeType.STRING },
      projectionType: dynamodb.ProjectionType.KEYS_ONLY,
    });

    // Signs the issuer's tokens, as RS256, which is what API Gateway's JWT
    // authorizer takes.
    this.tokenKey = new kms.Key(this, "TokenKey", {
      alias: `${name}-tokens`,
      keySpec: kms.KeySpec.RSA_2048,
      keyUsage: kms.KeyUsage.SIGN_VERIFY,
      removalPolicy,
    });
    // Holds the GitHub App's private key. Its material is imported by hand, and the
    // key signs nothing until then.
    this.appKey = new kms.Key(this, "AppKey", {
      alias: `${name}-github-app`,
      keySpec: kms.KeySpec.RSA_2048,
      keyUsage: kms.KeyUsage.SIGN_VERIFY,
      removalPolicy,
    });
    (this.appKey.node.defaultChild as kms.CfnKey).origin = "EXTERNAL";

    this.clientSecretParameter = `/${name}/github-app-client-secret`;
    const functionName = `${name}-issuer`;
    const logGroup = new logs.LogGroup(this, "LogGroup", {
      logGroupName: `/aws/lambda/${functionName}`,
      retention: logs.RetentionDays.ONE_MONTH,
      removalPolicy,
    });
    const named = (role: string) =>
      props.nameFormat?.replaceAll("{name}", `${name}-${role}`);
    const region = Stack.of(this).region;
    // The issuer's role is the Lambda's own, and holds nothing of a broker's.
    const role = new iam.Role(this, "Role", {
      roleName: named(`issuer-${region}`),
      assumedBy: new iam.ServicePrincipal("lambda.amazonaws.com"),
      permissionsBoundary: props.permissionsBoundary,
    });
    role.addManagedPolicy(
      new iam.ManagedPolicy(this, "Policy", {
        managedPolicyName: named(`issuer-${region}`),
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
            ],
            resources: [table.tableArn],
          }),
          new iam.PolicyStatement({
            actions: ["dynamodb:Query"],
            resources: [`${table.tableArn}/index/${families}`],
          }),
          // It signs with each key and reads the public half of its own. It can
          // read neither private key, and KMS gives nobody an imported one back.
          new iam.PolicyStatement({
            actions: ["kms:GetPublicKey", "kms:Sign"],
            resources: [this.tokenKey.keyArn],
          }),
          new iam.PolicyStatement({
            actions: ["kms:Sign"],
            resources: [this.appKey.keyArn],
          }),
          new iam.PolicyStatement({
            actions: ["ssm:GetParameter"],
            resources: [
              Stack.of(this).formatArn({
                service: "ssm",
                resource: `parameter${this.clientSecretParameter}`,
              }),
            ],
          }),
        ],
      }),
    );

    // No authorizer: every route of an issuer is for somebody who has no token yet.
    const api = new apigateway.HttpApi(this, "Api", {
      apiName: name,
      corsPreflight: props.pageOrigins?.length
        ? {
            allowOrigins: props.pageOrigins,
            allowMethods: [
              apigateway.CorsHttpMethod.GET,
              apigateway.CorsHttpMethod.POST,
            ],
            allowHeaders: ["content-type", "mcp-protocol-version"],
          }
        : undefined,
    });
    this.url = api.apiEndpoint;

    const app = props.gitHubApp;
    const policy = {
      resources: props.admissions.map(({ address, organization, teams }) => ({
        address,
        organization,
        teams,
      })),
      clients: {
        documents: props.clientDocuments ?? [],
        registered: (props.registeredClients ?? []).map(
          ({ clientId, redirectUris }) => ({
            client_id: clientId,
            redirect_uris: redirectUris,
          }),
        ),
      },
      sign_in_seconds: (props.signInLife ?? Duration.hours(8)).toSeconds(),
      access_token_seconds: (
        props.accessTokenLife ?? Duration.minutes(5)
      ).toSeconds(),
    };
    const issuer = new lambda.Function(this, "Function", {
      functionName,
      runtime: lambda.Runtime.PROVIDED_AL2023,
      architecture: lambda.Architecture.ARM_64,
      handler: "bootstrap",
      code: lambda.Code.fromAsset(join(__dirname, "issuer.zip")),
      role,
      logGroup,
      timeout: Duration.seconds(28),
      environment: {
        ZAE_TUNNEL_ISSUER: api.apiEndpoint,
        ZAE_TUNNEL_ISSUER_TABLE: table.tableName,
        ZAE_TUNNEL_ISSUER_TOKEN_KEYS: this.tokenKey.keyId,
        ZAE_TUNNEL_ISSUER_APP_KEY: this.appKey.keyId,
        ZAE_TUNNEL_ISSUER_APP_SECRET: this.clientSecretParameter,
        ZAE_TUNNEL_ISSUER_APP_ID: app?.appId ?? "",
        ZAE_TUNNEL_ISSUER_APP_CLIENT_ID: app?.clientId ?? "",
        ZAE_TUNNEL_ISSUER_APP_INSTALLATION: app?.installationId ?? "",
        ZAE_TUNNEL_ISSUER_POLICY: Stack.of(this).toJsonString(policy),
      },
    });
    api.addRoutes({
      path: "/{proxy+}",
      methods: [apigateway.HttpMethod.GET, apigateway.HttpMethod.POST],
      integration: new HttpLambdaIntegration("Integration", issuer, {
        scopePermissionToRoute: false,
      }),
    });
  }
}
