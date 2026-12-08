// Lambda's Node runtime supplies the AWS SDK. The sign-in role has no access
// to tunnel records or the key that signs tunnel grants.
import { createPublicKey } from "node:crypto";
import {
  DeleteItemCommand,
  DynamoDBClient,
  GetItemCommand,
  PutItemCommand,
} from "@aws-sdk/client-dynamodb";
import {
  GetPublicKeyCommand,
  KMSClient,
  SignCommand,
} from "@aws-sdk/client-kms";
import {
  GetSecretValueCommand,
  SecretsManagerClient,
} from "@aws-sdk/client-secrets-manager";
import { createHandler } from "./oauth.mjs";

const env = process.env;
const db = new DynamoDBClient({});
const kms = new KMSClient({});
const secrets = new SecretsManagerClient({});
const table = env.SESSION_TABLE;
const key = (id) => ({ TableName: table, Key: { id: { S: id } } });
const read = (item) =>
  item &&
  Object.fromEntries(
    Object.entries(item).map(([k, v]) => [k, v.S ?? Number(v.N)]),
  );
const store = {
  async put(id, record) {
    const item = Object.fromEntries(
      Object.entries(record).map(([k, v]) => [
        k,
        typeof v === "number" ? { N: String(v) } : { S: v },
      ]),
    );
    await db.send(
      new PutItemCommand({
        TableName: table,
        Item: { ...item, id: { S: id } },
        ConditionExpression: "attribute_not_exists(id)",
      }),
    );
  },
  async get(id) {
    const res = await db.send(
      new GetItemCommand({ ...key(id), ConsistentRead: true }),
    );
    return read(res.Item);
  },
  async consume(id, challenge, back, now) {
    if (!back) return;
    try {
      const res = await db.send(
        new DeleteItemCommand({
          ...key(id),
          ConditionExpression:
            "#challenge = :challenge AND #back = :back AND #expires > :now",
          ExpressionAttributeNames: {
            "#challenge": "challenge",
            "#back": "back",
            "#expires": "expires",
          },
          ExpressionAttributeValues: {
            ":challenge": { S: challenge },
            ":back": { S: back },
            ":now": { N: String(now) },
          },
          ReturnValues: "ALL_OLD",
        }),
      );
      return read(res.Attributes);
    } catch (error) {
      if (error.name !== "ConditionalCheckFailedException") throw error;
    }
  },
  async remove(id) {
    await db.send(new DeleteItemCommand(key(id)));
  },
};

const handle = createHandler({
  env,
  store,
  fetch,
  async appSecret() {
    const res = await secrets.send(
      new GetSecretValueCommand({ SecretId: env.SECRET_ID }),
    );
    return JSON.parse(res.SecretString);
  },
  async publicKey() {
    const res = await kms.send(
      new GetPublicKeyCommand({ KeyId: env.SIGNING_KEY }),
    );
    return createPublicKey({
      key: Buffer.from(res.PublicKey),
      type: "spki",
      format: "der",
    }).export({ format: "jwk" });
  },
  async sign(message) {
    const res = await kms.send(
      new SignCommand({
        KeyId: env.SIGNING_KEY,
        SigningAlgorithm: "RSASSA_PKCS1_V1_5_SHA_256",
        Message: message,
        MessageType: "RAW",
      }),
    );
    return res.Signature;
  },
});

export const handler = (event) =>
  handle(event, `https://${event.requestContext.domainName}`);
