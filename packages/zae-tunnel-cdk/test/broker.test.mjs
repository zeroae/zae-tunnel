// What the construct's CloudFormation template holds.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import { App, Aws, Duration, Stack, Stage, Token } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { Certificate } from "aws-cdk-lib/aws-certificatemanager";
import { ManagedPolicy, PolicyStatement } from "aws-cdk-lib/aws-iam";
import { unzipSync } from "fflate";
import { Broker, BrokerIssuer } from "../dist/index.js";

function deployment({ id = "test", props, env } = {}) {
  const stack = new Stack(new App(), "Stack", { env });
  const broker = new Broker(stack, id, props);
  return {
    stack,
    broker,
    // Read once the stack is complete: a stack is synthesised only once.
    get resources() {
      return resourcesOf(stack);
    },
  };
}

function resourcesOf(stack) {
  return Template.fromStack(stack).toJSON().Resources ?? {};
}

/** The properties of every resource of the type. */
const all = (resources, type, id = /./) =>
  Object.entries(resources)
    .filter(([key, { Type }]) => Type === type && id.test(key))
    .map(([, { Properties }]) => Properties);

function only(resources, type, id) {
  const found = all(resources, type, id);
  assert.equal(found.length, 1, `${found.length} of ${type} ${id ?? ""}`);
  return found[0];
}

/** A value with each reference in braces, under the id of the construct it is to. */
function text(value) {
  if (typeof value === "string") return value;
  const named = (id) => id.replace(/^test(.+)[0-9A-F]{8}$/, "$1");
  const [[intrinsic, argument]] = Object.entries(value);
  if (intrinsic === "Ref") return `{${named(argument)}}`;
  if (intrinsic === "Fn::GetAtt") {
    return `{${named(argument[0])}.${argument[1]}}`;
  }
  assert.equal(intrinsic, "Fn::Join");
  return argument[1].map(text).join(argument[0]);
}

const mapValues = (object, change) =>
  Object.fromEntries(
    Object.entries(object).map(([key, value]) => [key, change(value)]),
  );

/** The services that may assume the role. */
const trust = (role) =>
  role.AssumeRolePolicyDocument.Statement.map(({ Principal, ...statement }) => {
    assert.equal(statement.Effect, "Allow");
    assert.equal(statement.Action, "sts:AssumeRole");
    assert.deepEqual(Object.keys(Principal), ["Service"]);
    return Principal.Service;
  });

/** Every statement the role holds, wherever it comes from. */
function policies(resources, role) {
  assert.equal(role.Policies, undefined);
  // Nothing of another type, such as AWS::IAM::Policy, can attach to the role.
  for (const { Type } of Object.values(resources)) {
    if (Type.startsWith("AWS::IAM::")) {
      assert.ok(
        ["AWS::IAM::Role", "AWS::IAM::ManagedPolicy"].includes(Type),
        Type,
      );
    }
  }
  return role.ManagedPolicyArns.flatMap(({ Ref }) => {
    const { PolicyDocument, Roles } = resources[Ref].Properties;
    assert.equal(Roles, undefined);
    return PolicyDocument.Statement;
  }).map(({ Effect, Resource, ...statement }) => {
    assert.equal(Effect, "Allow");
    const resource = Array.isArray(Resource)
      ? Resource.map(text)
      : text(Resource);
    return { ...statement, Resource: resource };
  });
}

const count = (values) =>
  values.reduce((counts, value) => {
    counts[value] = (counts[value] ?? 0) + 1;
    return counts;
  }, {});

// So there is no bucket, identity pool, person's role or network, nothing
// scheduled, and no custom resource.
test("with no settings the construct creates its inventory and nothing else", () => {
  const { resources } = deployment();

  assert.deepEqual(count(Object.values(resources).map(({ Type }) => Type)), {
    "AWS::Cognito::UserPool": 1,
    "AWS::Cognito::UserPoolDomain": 1,
    "AWS::Cognito::UserPoolClient": 1,
    // AWS's own address.
    "AWS::Cognito::UserPoolResourceServer": 1,
    // The look of the sign-in pages, which do not load without one.
    "AWS::Cognito::ManagedLoginBranding": 1,
    "AWS::ApiGatewayV2::Api": 1,
    "AWS::ApiGatewayV2::Stage": 1,
    "AWS::ApiGatewayV2::Authorizer": 1,
    "AWS::ApiGatewayV2::Integration": 1,
    // The two documents, the key set, the agents' reports and removals, and the
    // methods of everything else.
    "AWS::ApiGatewayV2::Route": 11,
    "AWS::Lambda::Function": 1,
    "AWS::Lambda::Permission": 1,
    // The Lambda's. Left out, Lambda makes one that no stack owns.
    "AWS::Logs::LogGroup": 1,
    "AWS::DynamoDB::Table": 1,
    "AWS::KMS::Key": 1,
    // The key's name.
    "AWS::KMS::Alias": 1,
    "AWS::SSM::Document": 1,
    // The broker's, and the node's.
    "AWS::IAM::Role": 2,
    "AWS::IAM::ManagedPolicy": 2,
  });
});

test("nothing runs between uses", () => {
  const { resources } = deployment();
  const table = only(resources, "AWS::DynamoDB::Table");
  const { VpcConfig } = only(resources, "AWS::Lambda::Function");

  assert.equal(table.BillingMode, "PAY_PER_REQUEST");
  assert.equal(table.ProvisionedThroughput, undefined);
  assert.equal(VpcConfig, undefined);
});

/** What happens to the table, the key and the pool when the stack loses them. */
const kept = (resources) =>
  ["DynamoDB::Table", "KMS::Key", "Cognito::UserPool"].map((type) => {
    const found = Object.values(resources).filter(
      ({ Type }) => Type === `AWS::${type}`,
    );
    assert.equal(found.length, 1, type);
    return [found[0].DeletionPolicy, found[0].UpdateReplacePolicy];
  });

const protection = (resources) => {
  const table = only(resources, "AWS::DynamoDB::Table");
  return [
    table.DeletionProtectionEnabled,
    table.PointInTimeRecoverySpecification?.PointInTimeRecoveryEnabled,
    only(resources, "AWS::Cognito::UserPool").DeletionProtection,
  ];
};

test("by default the table, the key and the user pool are kept and protected", () => {
  const { resources } = deployment();

  // Kept but for a create that fails.
  const keep = ["RetainExceptOnCreate", "Retain"];
  assert.deepEqual(kept(resources), [keep, keep, keep]);
  assert.deepEqual(protection(resources), [true, true, "ACTIVE"]);
});

test("a disposable deployment leaves nothing behind", () => {
  const { resources } = deployment({ props: { disposable: true } });

  // Said, not left out: a deployment that becomes disposable is still protected.
  assert.deepEqual(protection(resources), [false, false, "INACTIVE"]);
  for (const [id, resource] of Object.entries(resources)) {
    for (const policy of ["DeletionPolicy", "UpdateReplacePolicy"]) {
      assert.ok(
        [undefined, "Delete"].includes(resource[policy]),
        `${id}: ${policy} ${resource[policy]}`,
      );
    }
  }
});

test("only people the owner adds can sign in, with PKCE and a loopback redirect", () => {
  const { resources } = deployment();
  const pool = only(resources, "AWS::Cognito::UserPool");
  const client = only(resources, "AWS::Cognito::UserPoolClient");
  const server = only(resources, "AWS::Cognito::UserPoolResourceServer");
  const domain = only(resources, "AWS::Cognito::UserPoolDomain");

  assert.equal(pool.AdminCreateUserConfig.AllowAdminCreateUserOnly, true);
  assert.equal(client.GenerateSecret, false);
  assert.equal(client.AllowedOAuthFlowsUserPoolClient, true);
  assert.deepEqual(client.AllowedOAuthFlows, ["code"]);
  assert.deepEqual(client.CallbackURLs, ["http://127.0.0.1/callback"]);
  assert.deepEqual(client.ExplicitAuthFlows, ["ALLOW_REFRESH_TOKEN_AUTH"]);
  for (const { UserPoolId } of [client, server, domain]) {
    assert.equal(text(UserPoolId), "{UserPool}");
  }
});

/** Where the browser comes back to once a sign-out has ended its sign-in. */
const SIGNED_OUT = [
  "http://127.0.0.1:21894/signed-out",
  "http://127.0.0.1:26631/signed-out",
  "http://127.0.0.1:30413/signed-out",
];

/** The resource servers, with the scope of each. */
const resourceServers = (resources) =>
  all(resources, "AWS::Cognito::UserPoolResourceServer").map(
    ({ Identifier, Scopes }) => [
      text(Identifier),
      ...Scopes.map(({ ScopeName }) => ScopeName),
    ],
  );

/** A client's scope, with the identifier in place of the reference to its server. */
const scopeOf = (resources) => (scope) => {
  const [server, rest] = scope["Fn::Join"][1];
  return text(resources[server.Ref].Properties.Identifier) + rest;
};

/** What each route that needs a token takes, one of which will do. */
const routeScopes = (resources) => {
  const scopes = all(resources, "AWS::ApiGatewayV2::Route")
    .filter(({ AuthorizationType }) => AuthorizationType === "JWT")
    .map(({ AuthorizationScopes }) => AuthorizationScopes.map(text));
  assert.ok(scopes.length > 0);
  for (const others of scopes) assert.deepEqual(others, scopes[0]);
  return scopes[0];
};

// Cognito gives a token for a resource only with scopes of the resource server whose
// identifier it is.
test("each address of the broker is a resource server with the broker's scope", () => {
  for (const [given, addresses] of [
    [undefined, ["{Api.ApiEndpoint}"]],
    [
      [
        ...domains,
        { domainName: "C.Example.COM", certificate: certificate("c") },
      ],
      [
        "{Api.ApiEndpoint}",
        "https://tunnel.example.com",
        "https://b.example.com",
        "https://c.example.com",
      ],
    ],
  ]) {
    const { resources } = deployment({ props: { domains: given } });
    const client = only(resources, "AWS::Cognito::UserPoolClient");
    const scopes = addresses.map((address) => `${address}/broker`);

    assert.deepEqual(
      resourceServers(resources).sort(),
      addresses.map((address) => [address, "broker"]).sort(),
    );
    assert.deepEqual(
      client.AllowedOAuthScopes.map(scopeOf(resources)).sort(),
      [...scopes].sort(),
    );
    assert.deepEqual(routeScopes(resources), scopes);
    assert.deepEqual(audiences(resources), addresses);
    const { Variables } = only(resources, "AWS::Lambda::Function").Environment;
    assert.equal(text(Variables.ZAE_TUNNEL_ADDRESSES), addresses.join(" "));
    assert.equal(Variables.ZAE_TUNNEL_SCOPE, "broker");
    const names = all(resources, "AWS::Cognito::UserPoolResourceServer").map(
      ({ Name }) => Name,
    );
    assert.equal(new Set(names).size, addresses.length);
    for (const name of names) {
      assert.match(name, /^zae-tunnel-test( |$)/);
      // What Cognito takes as one.
      assert.match(name, /^[\w\s+=,.@-]{1,256}$/);
    }
  }
});

test("people sign in with managed login, which names a token's audience", () => {
  const { resources } = deployment();
  const [[, domain]] = Object.entries(resources).filter(
    ([, { Type }]) => Type === "AWS::Cognito::UserPoolDomain",
  );
  const [[, branding]] = Object.entries(resources).filter(
    ([, { Type }]) => Type === "AWS::Cognito::ManagedLoginBranding",
  );

  assert.equal(domain.Properties.ManagedLoginVersion, 2);
  assert.equal(
    only(resources, "AWS::Cognito::UserPool").UserPoolTier,
    "ESSENTIALS",
  );
  assert.deepEqual(
    mapValues(branding.Properties, (value) => value === true || text(value)),
    {
      UserPoolId: "{UserPool}",
      ClientId: "{UserPoolClient}",
      UseCognitoProvidedValues: true,
    },
  );
  // A style is for a pool whose domain is on managed login already.
  assert.deepEqual(
    branding.DependsOn.map((id) => resources[id].Type),
    ["AWS::Cognito::UserPoolDomain"],
  );
});

test("a person who signs out can revoke their refresh token", () => {
  const client = only(deployment().resources, "AWS::Cognito::UserPoolClient");

  assert.equal(client.EnableTokenRevocation, true);
});

test("a sign-in lasts as long as the user pool's client gives it, unless the construct is given how long", () => {
  const client = (signInLife) =>
    only(
      deployment({ props: { signInLife } }).resources,
      "AWS::Cognito::UserPoolClient",
    );
  const lasts = (signInLife) => {
    const { RefreshTokenValidity, TokenValidityUnits } = client(signInLife);
    assert.deepEqual(TokenValidityUnits, { RefreshToken: "minutes" });
    return RefreshTokenValidity;
  };

  // Left out, the client takes Cognito's default, as it did before the setting.
  const unset = client(undefined);
  assert.equal(unset.RefreshTokenValidity, undefined);
  assert.equal(unset.TokenValidityUnits, undefined);
  assert.equal(unset.AccessTokenValidity, undefined);
  assert.equal(unset.IdTokenValidity, undefined);

  assert.equal(lasts(Duration.hours(1)), 60);
  assert.equal(lasts(Duration.days(7)), 7 * 24 * 60);
  assert.equal(lasts(Duration.seconds(5400)), 90);
  assert.equal(lasts(Duration.days(3650)), 3650 * 24 * 60);
  for (const refused of [
    Duration.seconds(0),
    Duration.minutes(59),
    Duration.seconds(3630),
    Duration.days(3651),
  ]) {
    assert.throws(() => client(refused), /^Error: signInLife /);
  }
});

test("a person who signs out ends the browser's sign-in, which comes back to the command line", () => {
  const client = only(deployment().resources, "AWS::Cognito::UserPoolClient");

  // Cognito takes a sign-out URL only as it is registered, port and all, so the command
  // line has a few ports to choose from (docs/research/2026-12-05-ending-a-cognito-
  // browser-session.md, "Measured on the test deployment").
  assert.deepEqual(client.LogoutURLs, SIGNED_OUT);
});

test("the sign-in address is unique to the stack and does not show the account", () => {
  const { resources } = deployment({ env: { account: "111122223333" } });
  const { Domain } = only(resources, "AWS::Cognito::UserPoolDomain");

  assert.deepEqual(Domain, {
    "Fn::Join": [
      "",
      [
        "zae-tunnel-test-",
        // The first part of the stack's own id, 8 hexadecimal digits.
        {
          "Fn::Select": [
            0,
            {
              "Fn::Split": [
                "-",
                {
                  "Fn::Select": [
                    2,
                    { "Fn::Split": ["/", { Ref: "AWS::StackId" }] },
                  ],
                },
              ],
            },
          ],
        },
      ],
    ],
  });
});

const pages = {
  pageRedirects: [
    "https://app.example.com/signed-in",
    "http://localhost:8080/",
  ],
  pageOrigins: ["https://app.example.com", "http://localhost:8080"],
};

test("a page signs in with a listed redirect, beside the command line's", () => {
  const { resources } = deployment({ props: pages });
  const client = only(resources, "AWS::Cognito::UserPoolClient");

  assert.deepEqual(client.CallbackURLs, [
    "http://127.0.0.1/callback",
    "https://app.example.com/signed-in",
    "http://localhost:8080/",
  ]);
});

test("a page that signs out comes back to its listed redirect, beside the command line's ports", () => {
  const { resources } = deployment({ props: pages });
  const client = only(resources, "AWS::Cognito::UserPoolClient");

  assert.deepEqual(client.LogoutURLs, [
    ...SIGNED_OUT,
    "https://app.example.com/signed-in",
    "http://localhost:8080/",
  ]);
});

test("a redirect that is not a page's is refused", () => {
  const refused = [
    // What a page on the network is sent there, anyone on the way reads.
    "http://app.example.com/signed-in",
    "http://localhost.example.com/",
    "http://127.0.0.2/",
    "https://app.example.com/#signed-in",
    "https://*.example.com/",
    "app.example.com/signed-in",
    "javascript:alert(1)",
    "",
  ];
  for (const redirect of refused) {
    assert.throws(
      () => deployment({ props: { pageRedirects: [redirect] } }),
      (error) =>
        error.message.startsWith("pageRedirects") &&
        error.message.endsWith(`"${redirect}"`),
      redirect,
    );
  }
  const pageRedirects = [
    "https://app.example.com",
    "http://127.0.0.1:3000/a?b=c",
    "http://[::1]/",
    // Not known before the deploy.
    `https://${Aws.URL_SUFFIX}/`,
  ];
  deployment({ props: { pageRedirects } });
});

test("with no page's origin the API allows none", () => {
  const { resources } = deployment({
    props: { pageRedirects: pages.pageRedirects },
  });

  const api = only(resources, "AWS::ApiGatewayV2::Api");
  assert.equal(api.CorsConfiguration, undefined);
});

test("a page at a listed origin may call the broker with its token and JSON, and no other", () => {
  const { resources } = deployment({ props: pages });

  const api = only(resources, "AWS::ApiGatewayV2::Api");
  assert.deepEqual(api.CorsConfiguration, {
    AllowOrigins: ["https://app.example.com", "http://localhost:8080"],
    AllowMethods: ["GET", "POST", "PUT", "DELETE"],
    // And the header an MCP client sends as it reads the standard path (spec #360,
    // decision 38; #352).
    AllowHeaders: ["authorization", "content-type", "mcp-protocol-version"],
  });
});

test("API Gateway answers a preflight itself: it fits no route, so none asks it for a token", () => {
  const { resources } = deployment({ props: pages });

  for (const { RouteKey } of all(resources, "AWS::ApiGatewayV2::Route")) {
    assert.match(RouteKey, /^(GET|POST|PUT|DELETE|HEAD|PATCH) /);
  }
});

test("an origin no browser would send, or that names more than one page's, is refused", () => {
  const refused = [
    "*",
    "https://*",
    "https://*.example.com",
    "http://app.example.com",
    "https://app.example.com/",
    "https://app.example.com/page",
    "https://App.example.com",
    "https://app.example.com:443",
    "app.example.com",
    "null",
  ];
  for (const origin of refused) {
    assert.throws(
      () => deployment({ props: { pageOrigins: [origin] } }),
      (error) =>
        error.message.startsWith("pageOrigins") &&
        error.message.endsWith(`"${origin}"`),
      origin,
    );
  }
  const pageOrigins = [
    "https://app.example.com:8443",
    "http://127.0.0.1:3000",
    "http://[::1]",
    // Not known before the deploy.
    `https://${Aws.URL_SUFFIX}`,
  ];
  deployment({ props: { pageOrigins } });
});

test("every route needs a token of ours, or for an agent's calls a signature, but the two documents' and the key set's", () => {
  const { resources } = deployment();
  const routes = all(resources, "AWS::ApiGatewayV2::Route");
  const authorizer = only(resources, "AWS::ApiGatewayV2::Authorizer");
  const [endpoint] = authorizer.JwtConfiguration.Audience;

  assert.deepEqual(
    routes.map((route) => [
      route.RouteKey,
      route.AuthorizationType,
      route.AuthorizationScopes,
      route.AuthorizerId && text(route.AuthorizerId),
    ]),
    [
      // Every method but OPTIONS, which is a preflight's.
      ...["GET", "POST", "PUT", "DELETE", "HEAD", "PATCH"].map((method) => [
        `${method} /{proxy+}`,
        "JWT",
        [{ "Fn::Join": ["", [endpoint, "/broker"]] }],
        "{ApiAuthorizer}",
      ]),
      [
        "GET /.well-known/oauth-protected-resource",
        "NONE",
        undefined,
        undefined,
      ],
      ["GET /.well-known/zae-tunnel", "NONE", undefined, undefined],
      ["GET /.well-known/jwks.json", "NONE", undefined, undefined],
      ["POST /report", "AWS_IAM", undefined, undefined],
      ["POST /deregister", "AWS_IAM", undefined, undefined],
    ],
  );
  assert.equal(authorizer.AuthorizerType, "JWT");
  assert.deepEqual(authorizer.IdentitySource, [
    "$request.header.Authorization",
  ]);
  assert.equal(
    text(authorizer.JwtConfiguration.Issuer),
    "{UserPool.ProviderURL}",
  );
});

/** The audiences the authorizer takes, with no client's id among them. */
const audiences = (resources) =>
  only(
    resources,
    "AWS::ApiGatewayV2::Authorizer",
  ).JwtConfiguration.Audience.map(text);

test("the broker takes a token for its own address, and for no client's id", () => {
  // API Gateway reads a token's `client_id` in place of an audience it does not
  // have, so an entry that is one would take a token for any broker.
  assert.deepEqual(audiences(deployment().resources), ["{Api.ApiEndpoint}"]);
});

test("API Gateway may call the Lambda for every route of the API, and of no other", () => {
  const { resources } = deployment();

  assert.deepEqual(
    all(resources, "AWS::Lambda::Permission").map((permission) => [
      permission.Principal,
      permission.Action,
      text(permission.FunctionName),
      text(permission.SourceArn),
    ]),
    [
      [
        "apigateway.amazonaws.com",
        "lambda:InvokeFunction",
        "{Function.Arn}",
        "arn:{AWS::Partition}:execute-api:{AWS::Region}:{AWS::AccountId}:{Api}/*/*/*",
      ],
    ],
  );
});

const certificate = (name) =>
  Certificate.fromCertificateArn(
    new Stack(),
    "Certificate",
    `arn:aws:acm:us-east-1:111122223333:certificate/${name}`,
  );

const domains = ["tunnel.example.com", "b.example.com"].map((domainName) => ({
  domainName,
  certificate: certificate(domainName),
}));

test("with no domain the broker's URL is AWS's own address", () => {
  const { stack, broker } = deployment();

  assert.equal(text(stack.resolve(broker.url)), "{Api.ApiEndpoint}");
  assert.deepEqual(broker.domainNames, []);
});

test("the broker answers at each domain, with its certificate, and reports the first as its URL", () => {
  const { resources, stack, broker } = deployment({ props: { domains } });

  assert.equal(broker.url, "https://tunnel.example.com");
  const found = all(resources, "AWS::ApiGatewayV2::DomainName");
  assert.deepEqual(
    found.map(({ DomainName, DomainNameConfigurations, Tags }) => [
      DomainName,
      DomainNameConfigurations,
      Tags,
    ]),
    domains.map(({ domainName, certificate }) => [
      domainName,
      [
        {
          CertificateArn: certificate.certificateArn,
          EndpointType: "REGIONAL",
        },
      ],
      { "zae-tunnel-deployment": "test" },
    ]),
  );
  // The root of each leads to the API.
  assert.deepEqual(
    all(resources, "AWS::ApiGatewayV2::ApiMapping").map((mapping) => [
      resources[mapping.DomainName.Ref].Properties.DomainName,
      text(mapping.ApiId),
      mapping.Stage,
      mapping.ApiMappingKey,
    ]),
    domains.map(({ domainName }) => [
      domainName,
      "{Api}",
      "$default",
      undefined,
    ]),
  );
  // What a DNS record for each needs.
  assert.deepEqual(
    broker.domainNames.map((domain) => {
      const { "Fn::GetAtt": target } = stack.resolve(domain.regionalDomainName);
      const { "Fn::GetAtt": zone } = stack.resolve(domain.regionalHostedZoneId);
      return [target[1], zone[1], resources[target[0]].Properties.DomainName];
    }),
    domains.map(({ domainName }) => [
      "RegionalDomainName",
      "RegionalHostedZoneId",
      domainName,
    ]),
  );
  // Nothing else is new, and no record: the zone is the caller's.
  const before = deployment().resources;
  assert.deepEqual(count(Object.values(resources).map(({ Type }) => Type)), {
    ...count(Object.values(before).map(({ Type }) => Type)),
    "AWS::ApiGatewayV2::DomainName": 2,
    "AWS::ApiGatewayV2::ApiMapping": 2,
    // AWS's own address, and each domain.
    "AWS::Cognito::UserPoolResourceServer": 3,
  });
});

test("a broker with a domain still answers at AWS's own address", () => {
  const { resources } = deployment({ props: { domains } });

  assert.notEqual(
    only(resources, "AWS::ApiGatewayV2::Api").DisableExecuteApiEndpoint,
    true,
  );
});

test("the broker takes a token for each of its addresses, as a client writes them", () => {
  const given = [
    ...domains,
    { domainName: "C.Example.COM", certificate: certificate("c") },
  ];
  const { resources } = deployment({ props: { domains: given } });

  assert.deepEqual(audiences(resources), [
    "{Api.ApiEndpoint}",
    "https://tunnel.example.com",
    "https://b.example.com",
    "https://c.example.com",
  ]);
  for (const { domainName } of given) {
    const props = { domains: given.filter((d) => d.domainName === domainName) };
    const { broker, resources } = deployment({ props });
    assert.equal(broker.url, new URL(`https://${domainName}/`).origin);
    assert.ok(audiences(resources).includes(broker.url));
  }
});

test("a domain that is no one address is refused", () => {
  for (const domainName of [
    "*.example.com",
    "https://example.com",
    "example.com/",
    "example.com:8443",
    "a b",
    "",
  ]) {
    assert.throws(
      () =>
        deployment({
          props: { domains: [{ domainName, certificate: certificate("a") }] },
        }),
      (error) =>
        error.message.startsWith("domains ") &&
        error.message.endsWith(`"${domainName}"`),
      domainName,
    );
  }
});

test("adding, reordering or removing a domain replaces no other's resource server", () => {
  const servers = (domains) =>
    Object.entries(deployment({ props: { domains } }).resources)
      .filter(([, { Type }]) => Type === "AWS::Cognito::UserPoolResourceServer")
      .map(([id, { Properties }]) => `${id} ${JSON.stringify(Properties)}`)
      .sort();

  const both = servers(domains);
  assert.equal(both.length, 3);
  assert.deepEqual(servers([...domains].reverse()), both);
  const [first, second] = domains;
  for (const fewer of [[first], [second], []]) {
    const left = servers(fewer);
    assert.equal(left.length, fewer.length + 1);
    for (const server of left) assert.ok(both.includes(server), server);
  }
  // The name in other letters is the same address.
  const upper = { ...first, domainName: first.domainName.toUpperCase() };
  assert.deepEqual(servers([upper, second]), both);
});

// API Gateway takes 10 scopes for a route, and AWS's own address has one.
test("more domains than API Gateway takes scopes for are refused", () => {
  const some = (count) =>
    Array.from({ length: count }, (_, i) => ({
      domainName: `${i}.example.com`,
      certificate: certificate(`${i}`),
    }));
  assert.equal(
    routeScopes(deployment({ props: { domains: some(9) } }).resources).length,
    10,
  );
  assert.throws(
    () => deployment({ props: { domains: some(10) } }),
    /^Error: domains .* 9 /,
  );
});

test("adding, reordering or removing a domain replaces no other", () => {
  const names = (domains) =>
    Object.entries(deployment({ props: { domains } }).resources)
      .filter(([, { Type }]) => Type === "AWS::ApiGatewayV2::DomainName")
      .map(([id, { Properties }]) => `${id} ${Properties.DomainName}`)
      .sort();

  const both = names(domains);
  assert.deepEqual(names([...domains].reverse()), both);
  assert.ok(both.includes(names(domains.slice(1))[0]));
});

test("the Lambda is told how to sign in and what the deployment is", () => {
  const { resources } = deployment();
  const { Environment, Architectures, Runtime, Role } = only(
    resources,
    "AWS::Lambda::Function",
  );

  assert.deepEqual(Architectures, ["arm64"]);
  assert.equal(Runtime, "provided.al2023");
  assert.equal(text(Role), "{BrokerRole.Arn}");
  const { ZAE_TUNNEL_BUILD, ...told } = Environment.Variables;
  assert.deepEqual(mapValues(told, text), {
    ZAE_TUNNEL_ISSUER: "{UserPool.ProviderURL}",
    ZAE_TUNNEL_SIGN_IN_ADDRESS:
      "https://{UserPoolSignIn}.auth.{AWS::Region}.amazoncognito.com",
    ZAE_TUNNEL_CLIENT_ID: "{UserPoolClient}",
    ZAE_TUNNEL_ADDRESSES: "{Api.ApiEndpoint}",
    ZAE_TUNNEL_SCOPE: "broker",
    ZAE_TUNNEL_SIGNED_OUT: SIGNED_OUT.join(" "),
    ZAE_TUNNEL_DEPLOYMENT: "test",
    ZAE_TUNNEL_TABLE: "{Table}",
    ZAE_TUNNEL_NODE_ROLE: "{NodeRole}",
    // What the ARN of a node of ours begins with, where it signs.
    ZAE_TUNNEL_NODE_IDENTITY:
      "arn:{AWS::Partition}:sts::{AWS::AccountId}:assumed-role/{NodeRole}/",
    ZAE_TUNNEL_LOWEST_AGENT_VERSION: "0.1.0",
    ZAE_TUNNEL_CODE_MINUTES: "10",
    ZAE_TUNNEL_CODE_LIMIT: "10",
    ZAE_TUNNEL_GRANT_KEYS: "{SigningKey}",
    // One hour.
    ZAE_TUNNEL_GRANT_MINUTES: "60",
    ZAE_TUNNEL_DOCUMENT: "{SessionDocument}",
    ZAE_TUNNEL_LIVE_SESSION_LIMIT: "10",
    ZAE_TUNNEL_START_LIMIT: "200",
    ZAE_TUNNEL_DEPLOYMENT_START_LIMIT: "1000",
  });
});

// The broker stops a call itself after 26 seconds, and API Gateway after 30.
test("the Lambda has the time to answer what the broker stops", () => {
  const { Timeout } = only(deployment().resources, "AWS::Lambda::Function");

  assert.equal(Timeout, 28);
});

test("a registration code holds for as many minutes as are given", () => {
  const minutes = (registrationCodeLife) =>
    only(
      deployment({ props: { registrationCodeLife } }).resources,
      "AWS::Lambda::Function",
    ).Environment.Variables.ZAE_TUNNEL_CODE_MINUTES;

  assert.equal(minutes(Duration.minutes(1)), "1");
  assert.equal(minutes(Duration.seconds(300)), "5");
  assert.equal(minutes(Duration.hours(1)), "60");
  for (const refused of [
    Duration.seconds(0),
    Duration.seconds(59),
    Duration.seconds(90),
    Duration.minutes(61),
    Duration.days(1),
  ]) {
    assert.throws(() => minutes(refused), /^Error: registrationCodeLife /);
  }
});

test("a grant lives for as many minutes as are given", () => {
  const minutes = (grantLife) =>
    only(
      deployment({ props: { grantLife } }).resources,
      "AWS::Lambda::Function",
    ).Environment.Variables.ZAE_TUNNEL_GRANT_MINUTES;

  assert.equal(minutes(Duration.minutes(1)), "1");
  assert.equal(minutes(Duration.seconds(120)), "2");
  assert.equal(minutes(Duration.hours(1)), "60");
  for (const refused of [
    Duration.seconds(0),
    Duration.seconds(59),
    Duration.seconds(90),
    Duration.minutes(61),
    Duration.days(1),
  ]) {
    assert.throws(() => minutes(refused), /^Error: grantLife /);
  }
});

test("an owner gets as many registration codes as are given", () => {
  const limit = (registrationCodeLimit) =>
    only(
      deployment({ props: { registrationCodeLimit } }).resources,
      "AWS::Lambda::Function",
    ).Environment.Variables.ZAE_TUNNEL_CODE_LIMIT;

  assert.equal(limit(undefined), "10");
  assert.equal(limit(1), "1");
  assert.equal(limit(1000), "1000");
  for (const refused of [
    0,
    -1,
    1.5,
    1001,
    Number.NaN,
    Number.POSITIVE_INFINITY,
    // Not known before the deploy.
    Token.asNumber({ Ref: "AWS::NoValue" }),
  ]) {
    assert.throws(() => limit(refused), /^Error: registrationCodeLimit /);
  }
});

test("the caps on sessions are the ones given", () => {
  const caps = (props) => {
    const told = only(deployment({ props }).resources, "AWS::Lambda::Function")
      .Environment.Variables;
    return [
      told.ZAE_TUNNEL_LIVE_SESSION_LIMIT,
      told.ZAE_TUNNEL_START_LIMIT,
      told.ZAE_TUNNEL_DEPLOYMENT_START_LIMIT,
    ];
  };

  assert.deepEqual(caps({}), ["10", "200", "1000"]);
  assert.deepEqual(
    caps({
      liveSessionLimit: 1,
      sessionStartLimit: 1,
      deploymentSessionStartLimit: 1,
    }),
    ["1", "1", "1"],
  );
  assert.deepEqual(
    caps({
      liveSessionLimit: 100,
      sessionStartLimit: 5000,
      deploymentSessionStartLimit: 5000,
    }),
    ["100", "5000", "5000"],
  );
  for (const [setting, most] of [
    ["liveSessionLimit", 100],
    ["sessionStartLimit", 5000],
    ["deploymentSessionStartLimit", 5000],
  ]) {
    for (const refused of [
      0,
      -1,
      1.5,
      most + 1,
      Number.NaN,
      Number.POSITIVE_INFINITY,
      // Not known before the deploy.
      Token.asNumber({ Ref: "AWS::NoValue" }),
    ]) {
      assert.throws(
        () => caps({ [setting]: refused }),
        new RegExp(
          `^Error: ${setting} takes a whole number, from 1 to ${most},`,
        ),
      );
    }
  }
});

test("the lowest version of the agent is the one given", () => {
  const lowest = (lowestAgentVersion) =>
    only(
      deployment({ props: { lowestAgentVersion } }).resources,
      "AWS::Lambda::Function",
    ).Environment.Variables.ZAE_TUNNEL_LOWEST_AGENT_VERSION;

  assert.equal(lowest("0.2.0"), "0.2.0");
  assert.equal(lowest("10.20.30"), "10.20.30");
  for (const refused of [
    "",
    "1",
    "1.2",
    "v1.2.3",
    "1.2.3.4",
    // Semantic Versioning has none of these, so an agent could read none.
    "01.2.3",
    "1.2.3\n",
    // AWS's numbering.
    "3.3.5828.0",
    // Not known before the deploy.
    Token.asString({ Ref: "AWS::NoValue" }),
  ]) {
    assert.throws(() => lowest(refused), /^Error: lowestAgentVersion /);
  }
});

test("the table finds a tunnel by its id, and the index has no more of it than its keys", () => {
  const table = only(deployment().resources, "AWS::DynamoDB::Table");

  // The index of the broker's records (`zae-tunnel-types`).
  assert.deepEqual(table.GlobalSecondaryIndexes, [
    {
      IndexName: "ids",
      KeySchema: [
        { AttributeName: "id", KeyType: "HASH" },
        { AttributeName: "sk", KeyType: "RANGE" },
      ],
      Projection: { ProjectionType: "KEYS_ONLY" },
    },
  ]);
  assert.deepEqual(table.AttributeDefinitions, [
    { AttributeName: "pk", AttributeType: "S" },
    { AttributeName: "sk", AttributeType: "S" },
    { AttributeName: "id", AttributeType: "S" },
  ]);
});

test("DynamoDB removes what is kept no longer, and the table stays the one it was", () => {
  const table = only(deployment().resources, "AWS::DynamoDB::Table");

  // The attribute of the broker's items (`zae-tunnel-types`).
  assert.deepEqual(table.TimeToLiveSpecification, {
    AttributeName: "kept",
    Enabled: true,
  });
  // What CloudFormation replaces a table for.
  assert.equal(table.TableName, "zae-tunnel-test");
  assert.deepEqual(table.KeySchema, [
    { AttributeName: "pk", KeyType: "HASH" },
    { AttributeName: "sk", KeyType: "RANGE" },
  ]);
  assert.equal(table.LocalSecondaryIndexes, undefined);
  assert.equal(table.ImportSourceSpecification, undefined);
});

test("the Lambda is told which build it is, and one program is one build", () => {
  const told = ({ resources, stack }) => {
    const { Code, Environment } = only(resources, "AWS::Lambda::Function");
    const zip = join(Stage.of(stack).outdir, `asset.${Code.S3Key}`);
    const sha256 = createHash("sha256").update(readFileSync(zip)).digest("hex");
    assert.equal(Environment.Variables.ZAE_TUNNEL_BUILD, sha256);
    return sha256;
  };

  assert.equal(told(deployment()), told(deployment({ id: "other" })));
});

test("grants are signed by a key that never leaves AWS and is used for nothing else", () => {
  const { resources } = deployment();
  const key = only(resources, "AWS::KMS::Key");

  assert.equal(key.KeySpec, "ECC_NIST_P256");
  assert.equal(key.KeyUsage, "SIGN_VERIFY");
});

test("the session document opens `Port` sessions and leaves the caller nothing to choose", () => {
  const { resources } = deployment();
  const document = only(resources, "AWS::SSM::Document");

  assert.equal(document.DocumentType, "Session");
  assert.equal(document.Content.sessionType, "Port");
  assert.equal(document.Content.parameters, undefined);
  // Otherwise a change to a document with a name of its own fails.
  assert.equal(document.UpdateMethod, "NewVersion");
});

test("the broker's role may do what the broker does and nothing more", () => {
  const { resources } = deployment();
  const role = only(resources, "AWS::IAM::Role", /BrokerRole/);

  assert.deepEqual(trust(role), ["lambda.amazonaws.com"]);
  assert.deepEqual(policies(resources, role), [
    {
      Action: ["logs:CreateLogStream", "logs:PutLogEvents"],
      Resource: "{LogGroup.Arn}",
    },
    {
      Action: [
        "dynamodb:DeleteItem",
        "dynamodb:PutItem",
        "dynamodb:Query",
        "dynamodb:UpdateItem",
      ],
      Resource: "{Table.Arn}",
    },
    { Action: "dynamodb:Query", Resource: "{Table.Arn}/index/ids" },
    {
      Action: "ssm:StartSession",
      Resource:
        "arn:{AWS::Partition}:ssm:{AWS::Region}:{AWS::AccountId}:managed-instance/*",
      Condition: {
        StringEquals: { "ssm:resourceTag/zae-tunnel-deployment": "test" },
        BoolIfExists: { "ssm:SessionDocumentAccessCheck": "true" },
      },
    },
    {
      Action: "ssm:StartSession",
      Resource:
        "arn:{AWS::Partition}:ssm:{AWS::Region}:{AWS::AccountId}:document/{SessionDocument}",
    },
    {
      Action: ["ssm:ResumeSession", "ssm:TerminateSession"],
      Resource:
        "arn:{AWS::Partition}:ssm:{AWS::Region}:{AWS::AccountId}:session/*",
      // IAM's own, for who calls.
      Condition: {
        StringEquals: {
          "ssm:resourceTag/aws:ssmmessages:session-id": "${aws:userid}",
        },
      },
    },
    {
      Action: ["kms:GetPublicKey", "kms:Sign"],
      Resource: "{SigningKey.Arn}",
    },
    {
      Action: "ssm:DeregisterManagedInstance",
      Resource:
        "arn:{AWS::Partition}:ssm:{AWS::Region}:{AWS::AccountId}:managed-instance/*",
      Condition: {
        StringEquals: { "ssm:resourceTag/zae-tunnel-deployment": "test" },
      },
    },
    {
      Action: "ssm:CreateActivation",
      Resource: "*",
      Condition: {
        StringEquals: { "aws:RequestTag/zae-tunnel-deployment": "test" },
      },
    },
    {
      Action: [
        "ssm:DeleteActivation",
        "ssm:DescribeActivations",
        "ssm:DescribeInstanceInformation",
        // Which of an owner's sessions ended, which AWS tells nobody.
        "ssm:DescribeSessions",
      ],
      Resource: "*",
    },
    {
      Action: "ssm:AddTagsToResource",
      Resource: "{NodeRole.Arn}",
      Condition: {
        StringEquals: { "aws:RequestTag/zae-tunnel-deployment": "test" },
      },
    },
    {
      Action: "iam:PassRole",
      Resource: "{NodeRole.Arn}",
      Condition: {
        StringEquals: { "iam:PassedToService": "ssm.amazonaws.com" },
      },
    },
  ]);
});

const NODE_ACTIONS = [
  "ssm:UpdateInstanceInformation",
  "ssmmessages:CreateControlChannel",
  "ssmmessages:CreateDataChannel",
  "ssmmessages:OpenControlChannel",
  "ssmmessages:OpenDataChannel",
];

test("the node role holds only the heartbeat, the four channel actions and the agent's two calls", () => {
  const { resources } = deployment();
  const role = only(resources, "AWS::IAM::Role", /NodeRole/);

  assert.deepEqual(trust(role), ["ssm.amazonaws.com"]);
  assert.deepEqual(role.AssumeRolePolicyDocument.Statement[0].Condition, {
    StringEquals: { "aws:SourceAccount": { Ref: "AWS::AccountId" } },
  });
  assert.deepEqual(policies(resources, role), [
    { Action: NODE_ACTIONS, Resource: "*" },
    // The report and the removal, and no other route of this API.
    {
      Action: "execute-api:Invoke",
      Resource: [
        "arn:{AWS::Partition}:execute-api:{AWS::Region}:{AWS::AccountId}:{Api}/$default/POST/report",
        "arn:{AWS::Partition}:execute-api:{AWS::Region}:{AWS::AccountId}:{Api}/$default/POST/deregister",
      ],
    },
  ]);
});

test("the node role can gain a statement and nothing is replaced", () => {
  const settings = { roleNameFormat: "A-{name}", policyNameFormat: "B-{name}" };
  for (const props of [undefined, settings]) {
    const before = deployment({ props }).resources;
    const { stack, broker } = deployment({ props });
    broker.node.findChild("NodePolicy").addStatements(
      new PolicyStatement({
        actions: ["s3:PutObject"],
        resources: ["arn:aws:s3:::bucket/${aws:userid}/*"],
      }),
    );
    const after = resourcesOf(stack);

    const [policy, ...others] = Object.keys(after).filter(
      (id) => !isDeepStrictEqual(after[id], before[id]),
    );
    assert.deepEqual(others, []);
    // CloudFormation updates a managed policy's document in place, under its name.
    assert.equal(after[policy].Type, "AWS::IAM::ManagedPolicy");
    const role = only(after, "AWS::IAM::Role", /NodeRole/);
    assert.deepEqual(
      policies(after, role).map(({ Action }) => Action),
      [NODE_ACTIONS, "execute-api:Invoke", "s3:PutObject"],
    );
    delete after[policy].Properties.PolicyDocument;
    delete before[policy].Properties.PolicyDocument;
    assert.deepEqual(after, before);
  }
});

test("everything carries the deployment's id in its name", () => {
  const names = {
    "AWS::Cognito::UserPool": ["UserPoolName", "zae-tunnel-test"],
    "AWS::Cognito::UserPoolClient": ["ClientName", "zae-tunnel-test"],
    "AWS::Cognito::UserPoolResourceServer": ["Name", "zae-tunnel-test"],
    "AWS::ApiGatewayV2::Api": ["Name", "zae-tunnel-test"],
    "AWS::ApiGatewayV2::Authorizer": ["Name", "zae-tunnel-test"],
    "AWS::Lambda::Function": ["FunctionName", "zae-tunnel-test-broker"],
    "AWS::Logs::LogGroup": [
      "LogGroupName",
      "/aws/lambda/zae-tunnel-test-broker",
    ],
    "AWS::DynamoDB::Table": ["TableName", "zae-tunnel-test"],
    "AWS::KMS::Alias": ["AliasName", "alias/zae-tunnel-test"],
    "AWS::SSM::Document": ["Name", "zae-tunnel-test-port"],
  };
  // These have no name of their own. The sign-in address has a test above.
  const unnamed = [
    "AWS::Cognito::UserPoolDomain",
    "AWS::Cognito::ManagedLoginBranding",
    "AWS::ApiGatewayV2::Stage",
    "AWS::ApiGatewayV2::Integration",
    "AWS::ApiGatewayV2::Route",
    "AWS::Lambda::Permission",
    "AWS::KMS::Key",
  ];
  // CloudFormation names these after the stack and their id in it.
  const picked = ["AWS::IAM::Role", "AWS::IAM::ManagedPolicy"];

  for (const id of ["test", "Test"]) {
    for (const [key, resource] of Object.entries(
      deployment({ id }).resources,
    )) {
      const { Type, Properties } = resource;
      if (picked.includes(Type)) {
        assert.match(key, new RegExp(`^${id}`));
        assert.equal(Properties.RoleName, undefined);
        assert.equal(Properties.ManagedPolicyName, undefined);
      } else if (!unnamed.includes(Type)) {
        assert.ok(Type in names, Type);
        const [property, name] = names[Type];
        assert.equal(Properties[property], name);
      }
    }
  }
});

test("everything that takes tags carries the deployment's id in one", () => {
  // CloudFormation tags nothing of these types.
  const untaggable = [
    "AWS::Cognito::UserPoolDomain",
    "AWS::Cognito::UserPoolClient",
    "AWS::Cognito::UserPoolResourceServer",
    "AWS::Cognito::ManagedLoginBranding",
    "AWS::ApiGatewayV2::Authorizer",
    "AWS::ApiGatewayV2::Integration",
    "AWS::ApiGatewayV2::Route",
    "AWS::Lambda::Permission",
    "AWS::KMS::Alias",
    "AWS::IAM::ManagedPolicy",
  ];

  for (const { Type, Properties } of Object.values(deployment().resources)) {
    if (untaggable.includes(Type)) continue;
    const tags = Properties.Tags ?? Properties.UserPoolTags ?? {};
    assert.deepEqual(
      Array.isArray(tags)
        ? Object.fromEntries(tags.map(({ Key, Value }) => [Key, Value]))
        : tags,
      { "zae-tunnel-deployment": "test" },
      Type,
    );
  }
});

/** Two brokers in one stack, the closest that two deployments come. */
function sideBySide(ids, props) {
  const stack = new Stack(new App(), "Stack", {
    env: { account: "111122223333", region: "us-east-1" },
  });
  for (const id of ids) new Broker(stack, id, props);
  const resources = resourcesOf(stack);
  return ids.map((id) =>
    Object.fromEntries(
      // Between the construct's id and the resource's own.
      Object.entries(resources).filter(([key]) =>
        new RegExp(`^${id.replaceAll("-", "")}[A-Z]`).test(key),
      ),
    ),
  );
}

test("two deployments in one account and region share no name and no tag", () => {
  const settings = { roleNameFormat: "A-{name}", policyNameFormat: "A-{name}" };
  for (const props of [undefined, settings]) {
    const marks = sideBySide(["test", "test-2"], props).map((resources) =>
      Object.values(resources).flatMap(({ Type, Properties }) => [
        ...Object.entries(Properties)
          .filter(([key]) => /^(.*Name|Identifier|Domain)$/.test(key))
          .filter(([key]) => key !== "StageName")
          .map(([, name]) => `${Type} ${JSON.stringify(name)}`),
        ...[Properties.Tags ?? Properties.UserPoolTags ?? []]
          .flat()
          .map((tags) => `tag ${JSON.stringify(tags)}`),
      ]),
    );

    assert.equal(marks[0].length, marks[1].length);
    assert.ok(marks[0].length > 20, marks[0].join("\n"));
    assert.deepEqual(
      marks[0].filter((mark) => marks[1].includes(mark)),
      [],
    );
  }
});

/** Whether the broker's role may start a session to a node with the tag. */
function mayStart(resources, { tag, document }) {
  const arn = (kind) =>
    `arn:{AWS::Partition}:ssm:us-east-1:111122223333:${kind}`;
  const allowed = (resource) =>
    policies(resources, only(resources, "AWS::IAM::Role", /BrokerRole/))
      .filter(({ Action }) =>
        [Action]
          .flat()
          .some((action) => /^(ssm:(Start.*|\*)|\*)$/.test(action)),
      )
      .some(({ Resource, Condition = {} }) => {
        const { StringEquals = {}, BoolIfExists, ...others } = Condition;
        assert.deepEqual(others, {});
        const pattern = Resource.split("*").map(RegExp.escape).join(".*");
        return (
          new RegExp(`^${pattern}$`).test(resource) &&
          Object.entries(StringEquals).every(
            ([key, value]) =>
              key === "ssm:resourceTag/zae-tunnel-deployment" && value === tag,
          )
        );
      });
  return (
    allowed(arn("managed-instance/mi-0123456789abcdef0")) &&
    allowed(arn(`document/${document}`))
  );
}

test("a broker's role reaches only its own deployment's tunnels", () => {
  const ids = ["test", "test-2"];
  const deployments = sideBySide(ids);

  for (const [i, own] of ids.entries()) {
    const resources = deployments[i];
    // The session document's reference is to its name, which the template holds.
    const documents = Object.fromEntries(
      deployments.map((other, j) => {
        const isDocument = (key) => other[key].Type === "AWS::SSM::Document";
        return [ids[j], text({ Ref: Object.keys(other).find(isDocument) })];
      }),
    );
    for (const tag of [...ids, undefined, "tes", "test-"]) {
      for (const document of [...ids, undefined]) {
        assert.equal(
          mayStart(resources, {
            tag,
            document: documents[document] ?? "AWS-StartPortForwardingSession",
          }),
          tag === own && document === own,
          `${own} to a node of ${tag} with the document of ${document}`,
        );
      }
    }
  }
});

test("a broker's role deregisters only its own deployment's nodes", () => {
  const ids = ["test", "test-2"];
  for (const [i, resources] of sideBySide(ids).entries()) {
    const role = only(resources, "AWS::IAM::Role", /BrokerRole/);
    const deregistering = policies(resources, role).filter(({ Action }) =>
      [Action]
        .flat()
        .some((action) => /^(ssm:(Deregister.*|\*)|\*)$/.test(action)),
    );
    assert.deepEqual(
      deregistering.map(({ Action, Resource, Condition }) => [
        Action,
        Resource,
        Condition,
      ]),
      [
        [
          "ssm:DeregisterManagedInstance",
          "arn:{AWS::Partition}:ssm:us-east-1:111122223333:managed-instance/*",
          {
            StringEquals: {
              "ssm:resourceTag/zae-tunnel-deployment": ids[i],
            },
          },
        ],
      ],
    );
  }
});

test("a broker's role creates only its own deployment's activations, and only tagged ones", () => {
  const ids = ["test", "test-2"];
  for (const [i, resources] of sideBySide(ids).entries()) {
    const role = only(resources, "AWS::IAM::Role", /BrokerRole/);
    const creating = policies(resources, role).filter(({ Action }) =>
      [Action].flat().some((action) => /^(ssm:(Create.*|\*)|\*)$/.test(action)),
    );
    assert.deepEqual(
      creating.map(({ Action, Condition }) => [Action, Condition]),
      [
        [
          "ssm:CreateActivation",
          {
            StringEquals: {
              "aws:RequestTag/zae-tunnel-deployment": ids[i],
            },
          },
        ],
      ],
    );
  }
});

test("a construct id that cannot be in every name is refused", () => {
  for (const id of ["te_st", "a--b", "-a", "a-", "é", "a".repeat(33)]) {
    assert.throws(() => deployment({ id }), /is in the name of everything/, id);
  }
  // Cognito takes no sign-in address with one of these in it.
  for (const id of ["aws", "my-Amazon", "cognito2"]) {
    assert.throws(() => deployment({ id }), /a sign-in address/, id);
  }
  for (const id of ["a", "a-1", "2", "a".repeat(32)]) deployment({ id });
});

test("the formats of names and the boundary are honoured by every role and policy", () => {
  const { resources } = deployment({
    props: {
      roleNameFormat: "PowerUserPB-{name}",
      policyNameFormat: "{name}-policy",
      permissionsBoundary: ManagedPolicy.fromManagedPolicyArn(
        new Stack(),
        "Boundary",
        "arn:aws:iam::111122223333:policy/Boundary",
      ),
    },
  });

  assert.deepEqual(
    all(resources, "AWS::IAM::Role").map((role) => [
      text(role.RoleName),
      role.PermissionsBoundary,
    ]),
    ["node", "broker"].map((role) => [
      `PowerUserPB-zae-tunnel-test-${role}-{AWS::Region}`,
      "arn:aws:iam::111122223333:policy/Boundary",
    ]),
  );
  assert.deepEqual(
    all(resources, "AWS::IAM::ManagedPolicy").map(({ ManagedPolicyName }) =>
      text(ManagedPolicyName),
    ),
    ["node", "broker"].map(
      (policy) => `zae-tunnel-test-${policy}-{AWS::Region}-policy`,
    ),
  );
  // No role or policy comes from anywhere else.
  assert.deepEqual(
    Object.values(resources)
      .map(({ Type }) => Type)
      .filter((type) => /::(IAM|CloudFormation|Custom)|Custom::/.test(type))
      .sort(),
    [
      "AWS::IAM::ManagedPolicy",
      "AWS::IAM::ManagedPolicy",
      "AWS::IAM::Role",
      "AWS::IAM::Role",
    ],
  );
});

test("a format without `{name}` is refused, since its names would be the same", () => {
  for (const setting of ["roleNameFormat", "policyNameFormat"]) {
    assert.throws(
      () => deployment({ props: { [setting]: "PowerUserPB-" } }),
      new RegExp(`${setting} .* \\{name\\}`),
    );
  }
});

test("the package ships the Lambda as a static program for arm64", () => {
  const { resources, stack } = deployment();
  const { Code } = only(resources, "AWS::Lambda::Function");
  const zip = readFileSync(join(Stage.of(stack).outdir, `asset.${Code.S3Key}`));

  const files = {};
  const modes = {};
  for (const [name, content] of Object.entries(unzipSync(zip))) {
    files[name] = Buffer.from(content);
    modes[name] = unixMode(zip, name);
  }
  assert.deepEqual(modes, { bootstrap: 0o755 });
  const { bootstrap } = files;
  assert.equal(bootstrap.subarray(0, 4).toString("latin1"), "\x7fELF");
  // ELF's e_machine: AArch64.
  assert.equal(bootstrap.readUInt16LE(18), 183);
  // No PT_INTERP: no C library of the system's is loaded, whatever its version.
  const at = Number(bootstrap.readBigUInt64LE(32));
  const size = bootstrap.readUInt16LE(54);
  const headers = Array.from({ length: bootstrap.readUInt16LE(56) }, (_, i) =>
    bootstrap.readUInt32LE(at + i * size),
  );
  assert.ok(headers.includes(1), "no program is loaded");
  assert.ok(!headers.includes(3), "the program loads a system's libraries");
});

/** The mode the zip's directory gives the file, when it was made on Unix. */
function unixMode(zip, name) {
  const entry = zip.lastIndexOf(name) - 46;
  assert.equal(zip.readUInt32LE(entry), 0x02014b50);
  assert.equal(zip.readUInt8(entry + 5), 3);
  return (zip.readUInt32LE(entry + 38) >>> 16) & 0o777;
}

/**
 * The template of release 0.1.x, as its construct synthesised it with `aws-cdk-lib`
 * 2.278.0. The construct's source is the same at v0.1.0 and v0.1.1, and this was
 * synthesised from it before the construct took `issuer`, for these settings.
 */
const RELEASE_0_1 = JSON.parse(
  readFileSync(join(import.meta.dirname, "release-0.1.template.json"), "utf8"),
);
const release01 = {
  id: "home",
  env: { account: "111122223333", region: "us-east-1" },
  props: {
    domains: [
      { domainName: "tunnel.example.com", certificate: certificate("c") },
    ],
    signInLife: Duration.days(7),
    pageRedirects: ["https://app.example.com/"],
    pageOrigins: ["https://app.example.com"],
  },
};

/** The properties that name a resource where AWS sees it. */
const physicalNames = ({ Properties = {} }) =>
  Object.fromEntries(
    Object.entries(Properties).filter(([key]) =>
      /Name$|^Domain$|^Identifier$/.test(key),
    ),
  );

// Decision 58 of #360: an operator who upgrades and changes nothing keeps the
// deployment they have.
test("a release 0.1.x stack upgrades with every resource under its logical and physical name, and the pool, its client and the owners' table as they were", () => {
  const after = deployment(release01).resources;

  for (const [id, before] of Object.entries(RELEASE_0_1.Resources)) {
    assert.ok(after[id], `${id} (${before.Type}) is gone`);
    assert.equal(after[id].Type, before.Type, id);
    assert.deepEqual(physicalNames(after[id]), physicalNames(before), id);
    assert.equal(after[id].DeletionPolicy, before.DeletionPolicy, id);
    assert.equal(after[id].UpdateReplacePolicy, before.UpdateReplacePolicy, id);
  }
  for (const type of [
    "AWS::Cognito::UserPool",
    "AWS::Cognito::UserPoolClient",
    "AWS::DynamoDB::Table",
  ]) {
    const [[id, before]] = Object.entries(RELEASE_0_1.Resources).filter(
      ([, { Type }]) => Type === type,
    );
    assert.deepEqual(after[id], before, type);
  }
});

// Ticket #396: AWS's own address of the broker is AWS's hostname for its API, so a new
// API is a new address. The update procedure stops a change set that would replace or
// remove a resource with this mark, and prints what the mark says (bin/update.mjs).
test("the broker's API is marked as owning an address the deployment cannot change, under either issuer, with what depends on it", () => {
  for (const props of [
    undefined,
    { issuer: BrokerIssuer.at("https://issuer.example.com") },
  ]) {
    const apis = Object.values(deployment({ props }).resources).filter(
      ({ Type }) => Type === "AWS::ApiGatewayV2::Api",
    );
    assert.equal(apis.length, 1);
    const said = apis[0].Metadata?.["zae-tunnel:durable"];
    assert.equal(typeof said, "string", `the mark is ${said}`);
    for (const dependent of [
      /`aud` of every token/,
      /device registered through it/,
      /discovery document/,
      /domain name/,
    ]) {
      assert.match(said, dependent);
    }
  }
});

/** The whole template of a deployment with the settings. */
const templateOf = (props) =>
  Template.fromStack(deployment({ ...release01, props }).stack).toJSON();

// Decisions 40 and 58 of #360: nothing set is the construct's own pool, and release
// 0.1.0's spelling of its settings is the same deployment as the new one.
test("nothing set, release 0.1.0's spelling and BrokerIssuer.ownPool with the same values are one template", () => {
  const { signInLife, pageRedirects, ...rest } = release01.props;

  const nothing = templateOf({});
  assert.deepEqual(templateOf({ issuer: BrokerIssuer.ownPool() }), nothing);
  assert.deepEqual(templateOf({ issuer: BrokerIssuer.ownPool({}) }), nothing);

  const old = templateOf(release01.props);
  assert.notDeepEqual(old, nothing);
  assert.deepEqual(
    templateOf({
      ...rest,
      issuer: BrokerIssuer.ownPool({ signInLife, pageRedirects }),
    }),
    old,
  );
  // Each alone, too.
  assert.deepEqual(
    templateOf({ signInLife }),
    templateOf({ issuer: BrokerIssuer.ownPool({ signInLife }) }),
  );
  assert.deepEqual(
    templateOf({ pageRedirects }),
    templateOf({ issuer: BrokerIssuer.ownPool({ pageRedirects }) }),
  );
});

// Decisions 42 and 43 of #360: the top-level names are taken only where no issuer is
// given. This file is JavaScript, so its caller has no types to stop it either.
test("a top-level signInLife or pageRedirects beside an issuer fails at synthesis, and names the member to move", () => {
  const { signInLife, pageRedirects } = release01.props;
  const issuers = {
    "an own pool with nothing": () => BrokerIssuer.ownPool(),
    "an own pool with the same values": () =>
      BrokerIssuer.ownPool({ signInLife, pageRedirects }),
    "an own pool with other values": () =>
      BrokerIssuer.ownPool({
        signInLife: Duration.days(1),
        pageRedirects: ["https://other.example.com/"],
      }),
  };
  for (const [what, issuer] of Object.entries(issuers)) {
    for (const [member, value] of Object.entries({
      signInLife,
      pageRedirects,
    })) {
      assert.throws(
        () => deployment({ props: { issuer: issuer(), [member]: value } }),
        (error) =>
          error.message ===
          `${member} is a setting of the construct's own pool, and issuer is given: move it into BrokerIssuer.ownPool({ ${member} })`,
        `${member} beside ${what}`,
      );
    }
  }
  // Left out or undefined, they are not given.
  deployment({
    props: {
      issuer: BrokerIssuer.ownPool({ signInLife }),
      signInLife: undefined,
      pageRedirects: undefined,
    },
  });
});

// Decision 43 of #360. A caller with no types can give anything.
test("an issuer that no function of BrokerIssuer made fails at synthesis", () => {
  const made = BrokerIssuer.ownPool();
  const unmade = {
    "an object of its own": {},
    "the own pool's settings, as an object": { signInLife: Duration.days(1) },
    "an object made from a made one": Object.create(made),
    "a copy of a made one": { ...made },
    "a string": "ownPool",
    null: null,
  };
  for (const [what, issuer] of Object.entries(unmade)) {
    assert.throws(
      () => deployment({ props: { issuer } }),
      (error) =>
        error.message ===
        "issuer takes what a function of BrokerIssuer makes, such as BrokerIssuer.ownPool()",
      what,
    );
  }
});

/** The issuer of the brokers at an outside issuer here, as its tokens name it. */
const OUTSIDE = "https://issuer.example/tenant";

/** A deployment whose broker takes the tokens of an issuer outside it. */
const atOutside = ({ options, ...props } = {}) =>
  deployment({
    props: { issuer: BrokerIssuer.at(OUTSIDE, options), ...props },
  });

// Decision 41 of #360: the broker holds nothing of any provider.
test("a broker at an outside issuer creates no Cognito resource, and the rest of its inventory", () => {
  const { resources } = atOutside({ domains });
  const types = count(Object.values(resources).map(({ Type }) => Type));

  assert.deepEqual(
    Object.keys(types).filter((type) => type.startsWith("AWS::Cognito::")),
    [],
  );
  assert.equal(types["AWS::ApiGatewayV2::Authorizer"], 1);
  assert.equal(types["AWS::Lambda::Function"], 1);
  assert.equal(types["AWS::DynamoDB::Table"], 1);
});

// Decisions 4 and 40 of #360: the issuer as its tokens name it, the broker's addresses as
// the audience, and the one scope a call needs.
test("a broker at an outside issuer takes its tokens for its own addresses, with the scope given", () => {
  for (const [options, scope] of [
    [undefined, "tunnels"],
    [{}, "tunnels"],
    [{ scope: "broker", otherScopes: ["offline_access"] }, "broker"],
  ]) {
    const { resources } = atOutside({ options, domains });
    const authorizer = only(resources, "AWS::ApiGatewayV2::Authorizer");

    assert.equal(authorizer.AuthorizerType, "JWT");
    // Exactly as given: a token's `iss` is compared as it is written.
    assert.equal(authorizer.JwtConfiguration.Issuer, OUTSIDE);
    assert.deepEqual(audiences(resources), [
      "{Api.ApiEndpoint}",
      "https://tunnel.example.com",
      "https://b.example.com",
    ]);
    const routes = all(resources, "AWS::ApiGatewayV2::Route");
    const token = routes.filter(
      ({ AuthorizationType }) => AuthorizationType === "JWT",
    );
    assert.equal(token.length, 6);
    for (const route of token) {
      assert.deepEqual(route.AuthorizationScopes, [scope], route.RouteKey);
      assert.equal(text(route.AuthorizerId), "{ApiAuthorizer}");
    }
  }
});

// Decisions 3, 38 and 40 of #360: the Lambda is told the issuer, the scopes and a
// registration made beforehand, and nothing of a pool.
test("the Lambda of a broker at an outside issuer is told the issuer, its scopes and a client id only where one is given", () => {
  const told = (options) => {
    const { Environment } = only(
      atOutside({ options }).resources,
      "AWS::Lambda::Function",
    );
    const { ZAE_TUNNEL_BUILD, ...variables } = Environment.Variables;
    return mapValues(variables, text);
  };
  const common = {
    ZAE_TUNNEL_ADDRESSES: "{Api.ApiEndpoint}",
    ZAE_TUNNEL_DEPLOYMENT: "test",
    ZAE_TUNNEL_TABLE: "{Table}",
    ZAE_TUNNEL_NODE_ROLE: "{NodeRole}",
    ZAE_TUNNEL_NODE_IDENTITY:
      "arn:{AWS::Partition}:sts::{AWS::AccountId}:assumed-role/{NodeRole}/",
    ZAE_TUNNEL_CODE_MINUTES: "10",
    ZAE_TUNNEL_CODE_LIMIT: "10",
    ZAE_TUNNEL_GRANT_KEYS: "{SigningKey}",
    ZAE_TUNNEL_GRANT_MINUTES: "60",
    ZAE_TUNNEL_DOCUMENT: "{SessionDocument}",
    ZAE_TUNNEL_LIVE_SESSION_LIMIT: "10",
    ZAE_TUNNEL_START_LIMIT: "200",
    ZAE_TUNNEL_DEPLOYMENT_START_LIMIT: "1000",
  };
  const { ZAE_TUNNEL_LOWEST_AGENT_VERSION, ...withNone } = told();
  assert.deepEqual(withNone, {
    ...common,
    ZAE_TUNNEL_ISSUER_AT: OUTSIDE,
    ZAE_TUNNEL_SCOPE: "tunnels",
  });
  const { ZAE_TUNNEL_LOWEST_AGENT_VERSION: _, ...withAll } = told({
    scope: "broker",
    otherScopes: ["offline_access", "email"],
    clientId: "a-registration",
    subjectClaim: "oid",
  });
  assert.deepEqual(withAll, {
    ...common,
    ZAE_TUNNEL_ISSUER_AT: OUTSIDE,
    ZAE_TUNNEL_SCOPE: "broker",
    ZAE_TUNNEL_OTHER_SCOPES: "offline_access email",
    ZAE_TUNNEL_CLIENT_ID: "a-registration",
    ZAE_TUNNEL_SUBJECT_CLAIM: "oid",
  });
});

// #387: the claim that holds the subject is the broker's alone to read. Its Lambda is
// told it, and nothing a client reads is: no other resource of the stack holds it. With
// none named the Lambda is told nothing, as at the first release, and names its owners
// by sub.
test("only the Lambda of a broker at an outside issuer is told the claim that holds the subject, and only where one is named", () => {
  const claim = "a-claim-named-for-this-test";
  const { stack, resources } = atOutside({ options: { subjectClaim: claim } });
  assert.equal(
    only(resources, "AWS::Lambda::Function").Environment.Variables
      .ZAE_TUNNEL_SUBJECT_CLAIM,
    claim,
  );
  const template = JSON.stringify(Template.fromStack(stack).toJSON());
  assert.equal(template.split(claim).length - 1, 1, template);

  for (const options of [undefined, {}, { subjectClaim: undefined }]) {
    const { Variables: variables } = only(
      atOutside({ options }).resources,
      "AWS::Lambda::Function",
    ).Environment;
    assert.equal(
      "ZAE_TUNNEL_SUBJECT_CLAIM" in variables,
      false,
      JSON.stringify(options),
    );
  }
});

// Decision 43 of #360: each also fails as the broker starts.
// The claims that the broker refuses as an outside issuer's subject claim, as it lists them.
const TOKENS_OWN_CLAIMS = (() => {
  const broker = readFileSync(
    join(import.meta.dirname, "../../../crates/zae-tunnel-broker/src/lib.rs"),
    "utf8",
  );
  const list =
    /pub const TOKENS_OWN_CLAIMS: \[&str; \d+\] = \[([^\]]*)\];/.exec(broker);
  return [...list[1].matchAll(/"([^"]+)"/g)].map(([, claim]) => claim);
})();

test("an outside issuer the broker cannot take fails at synthesis, with a message that names the setting", () => {
  assert.ok(TOKENS_OWN_CLAIMS.includes("iss"), TOKENS_OWN_CLAIMS);
  const url = (given) =>
    `BrokerIssuer.at takes an https URL with no user, password, query or fragment, not ${JSON.stringify(given)}`;
  for (const [given, options, message] of [
    ["http://issuer.example", {}, url("http://issuer.example")],
    ["https://user@issuer.example", {}, url("https://user@issuer.example")],
    [
      "https://user:secret@issuer.example",
      {},
      url("https://user:secret@issuer.example"),
    ],
    ["https://issuer.example/?a=b", {}, url("https://issuer.example/?a=b")],
    ["https://issuer.example/?", {}, url("https://issuer.example/?")],
    ["https://issuer.example/#a", {}, url("https://issuer.example/#a")],
    ["https://issuer.example/#", {}, url("https://issuer.example/#")],
    ["issuer.example", {}, url("issuer.example")],
    ["", {}, url("")],
    [
      OUTSIDE,
      { scope: "" },
      'scope takes a scope as RFC 6749 writes one, not ""',
    ],
    [
      OUTSIDE,
      { scope: "two words" },
      'scope takes a scope as RFC 6749 writes one, not "two words"',
    ],
    [
      OUTSIDE,
      { otherScopes: [""] },
      'otherScopes takes scopes as RFC 6749 writes them, not ""',
    ],
    [
      OUTSIDE,
      { otherScopes: ["offline access"] },
      'otherScopes takes scopes as RFC 6749 writes them, not "offline access"',
    ],
    [
      OUTSIDE,
      { otherScopes: ["tunnels"] },
      'the scope "tunnels" is given twice',
    ],
    [
      OUTSIDE,
      { scope: "broker", otherScopes: ["email", "email"] },
      'the scope "email" is given twice',
    ],
    [OUTSIDE, { clientId: "" }, "clientId takes a client id, not an empty one"],
    // #387.
    [
      OUTSIDE,
      { subjectClaim: "" },
      "subjectClaim takes a claim's name, not an empty one",
    ],
    // A claim that RFC 7519 registers for the token itself is the same for every
    // person, or differs for each token of one: no owner is named by it. The construct
    // refuses each that the broker does.
    ...TOKENS_OWN_CLAIMS.map((claim) => [
      OUTSIDE,
      { subjectClaim: claim },
      `subjectClaim takes a claim that names a person, not ${JSON.stringify(claim)}, which RFC 7519 registers for the token itself`,
    ]),
  ]) {
    assert.throws(
      () => BrokerIssuer.at(given, options),
      (error) => error.message === message,
      `${given} ${JSON.stringify(options)}`,
    );
  }
  // Each as its tokens have it: taken as it is written.
  for (const given of [
    "https://issuer.example",
    "https://issuer.example/",
    "https://issuer.example:8443/tenant/v2.0",
  ]) {
    const { resources } = deployment({
      props: { issuer: BrokerIssuer.at(given) },
    });
    const authorizer = only(resources, "AWS::ApiGatewayV2::Authorizer");
    assert.equal(authorizer.JwtConfiguration.Issuer, given);
  }
  // A URL known only at the deploy, such as an Issuer construct's, the broker checks.
  const stack = new Stack(new App(), "Stack");
  const later = Token.asString({ "Fn::ImportValue": "an-issuer" });
  new Broker(stack, "test", { issuer: BrokerIssuer.at(later) });
  const authorizer = only(resourcesOf(stack), "AWS::ApiGatewayV2::Authorizer");
  assert.deepEqual(authorizer.JwtConfiguration.Issuer, {
    "Fn::ImportValue": "an-issuer",
  });
});

// User story 29 of #360: a setting that has no meaning at the broker's issuer fails, and
// says so, where it would otherwise be silently ignored.
test("a top-level signInLife or pageRedirects beside an outside issuer fails at synthesis, as having no meaning there", () => {
  for (const [member, value] of Object.entries({
    signInLife: Duration.days(7),
    pageRedirects: ["https://app.example.com/"],
  })) {
    assert.throws(
      () =>
        deployment({
          props: { issuer: BrokerIssuer.at(OUTSIDE), [member]: value },
        }),
      (error) =>
        error.message ===
        `${member} is a setting of the construct's own pool, and has no meaning at an issuer outside the deployment: leave it out`,
      member,
    );
  }
  // A page's origin is every broker's.
  const { resources } = atOutside({ pageOrigins: ["https://app.example.com"] });
  assert.deepEqual(
    only(resources, "AWS::ApiGatewayV2::Api").CorsConfiguration.AllowOrigins,
    ["https://app.example.com"],
  );
});

const lambdaVariables = (resources) =>
  only(resources, "AWS::Lambda::Function").Environment.Variables;

// Decision 44 of #360: at an outside issuer an agent of 0.1.x cannot confirm the broker's
// other addresses, and is told that a newer one is needed.
test("at an outside issuer the lowest version of the agent is the release that reads the standard path, unless one is given", () => {
  const outside = (props) =>
    lambdaVariables(atOutside(props).resources).ZAE_TUNNEL_LOWEST_AGENT_VERSION;
  assert.equal(outside(), "0.2.0");
  assert.equal(outside({ lowestAgentVersion: "0.1.0" }), "0.1.0");
  assert.equal(outside({ lowestAgentVersion: "0.3.1" }), "0.3.1");
  // At the construct's own pool it stays.
  for (const props of [{}, { issuer: BrokerIssuer.ownPool() }]) {
    assert.equal(
      lambdaVariables(deployment({ props }).resources)
        .ZAE_TUNNEL_LOWEST_AGENT_VERSION,
      "0.1.0",
    );
  }
});

// Decisions 3 and 44 of #360.
test("the lowest version of a client is told to the broker only where one is given", () => {
  for (const make of [
    (props) => deployment({ props }),
    (props) => atOutside(props),
  ]) {
    const told = (props) =>
      lambdaVariables(make(props).resources).ZAE_TUNNEL_LOWEST_CLIENT_VERSION;
    assert.equal(told(), undefined);
    assert.equal(told({ lowestClientVersion: "0.2.0" }), "0.2.0");
    for (const refused of ["", "0.2", "v0.2.0", "0.2.0\n"]) {
      assert.throws(
        () => told({ lowestClientVersion: refused }),
        (error) =>
          error.message ===
          `lowestClientVersion takes a version of zae-tunnel, such as 0.1.0, not "${refused}"`,
        JSON.stringify(refused),
      );
    }
  }
});
