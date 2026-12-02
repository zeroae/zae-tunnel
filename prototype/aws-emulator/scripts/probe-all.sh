#!/usr/bin/env bash
# Every probe of RESULTS.md except the IAM/throttling one (scripts/iam-probe.sh) and the Rust SDK one (target/debug/probe).
# Run against a fresh emulator: scripts/start-emulator.sh && scripts/probe-all.sh | tee results/probe-all.txt
cd "$(dirname "$0")/.."; source ./env.sh; mkdir -p out
red() { sed -E 's/"(TokenValue|AccessToken|RefreshToken|IdToken|access_token|refresh_token|id_token)": ?"[^"]*"/"\1":"<redacted>"/g'; }
h() { echo; echo "##### $*"; }
ssmcall() { curl -sS -w '\nHTTP %{http_code}\n' --cacert "$AWS_CA_BUNDLE" -X POST "$AWS_ENDPOINT_URL/" -H 'Content-Type: application/x-amz-json-1.1' -H "X-Amz-Target: AmazonSSM.$1" -H 'Authorization: AWS4-HMAC-SHA256 Credential=test/20261202/us-east-1/ssm/aws4_request, SignedHeaders=host, Signature=00' -d "$2" | red; }

h "DYNAMODB"
aws dynamodb create-table --table-name zt-broker --attribute-definitions AttributeName=pk,AttributeType=S AttributeName=sk,AttributeType=S --key-schema AttributeName=pk,KeyType=HASH AttributeName=sk,KeyType=RANGE --billing-mode PAY_PER_REQUEST --query TableDescription.TableStatus
aws dynamodb wait table-exists --table-name zt-broker
aws dynamodb update-time-to-live --table-name zt-broker --time-to-live-specification Enabled=true,AttributeName=ttl
aws dynamodb describe-time-to-live --table-name zt-broker --query TimeToLiveDescription
echo "-- conditional put, first"; aws dynamodb put-item --table-name zt-broker --item '{"pk":{"S":"T#1"},"sk":{"S":"META"},"ttl":{"N":"1"}}' --condition-expression 'attribute_not_exists(pk)' && echo ok
echo "-- conditional put, second (must fail)"; aws dynamodb put-item --table-name zt-broker --item '{"pk":{"S":"T#1"},"sk":{"S":"META"}}' --condition-expression 'attribute_not_exists(pk)' 2>&1
echo "-- TransactWriteItems"; aws dynamodb transact-write-items --transact-items '[{"Put":{"TableName":"zt-broker","Item":{"pk":{"S":"T#1"},"sk":{"S":"MAP#a"}},"ConditionExpression":"attribute_not_exists(pk)"}},{"Put":{"TableName":"zt-broker","Item":{"pk":{"S":"T#1"},"sk":{"S":"MAP#b"}}}},{"Update":{"TableName":"zt-broker","Key":{"pk":{"S":"T#1"},"sk":{"S":"META"}},"UpdateExpression":"SET n = if_not_exists(n, :z) + :one","ExpressionAttributeValues":{":z":{"N":"0"},":one":{"N":"1"}}}}]' && echo ok
echo "-- TransactWriteItems with a failing condition (must cancel, nothing written)"; aws dynamodb transact-write-items --cli-error-format json --transact-items '[{"Put":{"TableName":"zt-broker","Item":{"pk":{"S":"T#1"},"sk":{"S":"MAP#c"}}}},{"Put":{"TableName":"zt-broker","Item":{"pk":{"S":"T#1"},"sk":{"S":"MAP#a"}},"ConditionExpression":"attribute_not_exists(pk)"}}]' 2>&1
echo "-- Query begins_with"; aws dynamodb query --table-name zt-broker --key-condition-expression 'pk = :p AND begins_with(sk, :s)' --expression-attribute-values '{":p":{"S":"T#1"},":s":{"S":"MAP#"}}' --query '[Count, Items[].sk.S]' --output json | tr -d '\n '; echo
echo "-- item with ttl=1 (1970) is still there after TTL enabled (no sweeper)?"; aws dynamodb get-item --table-name zt-broker --key '{"pk":{"S":"T#1"},"sk":{"S":"META"}}' --query Item.ttl --output json

h "KMS"
K=$(aws kms create-key --key-spec ECC_NIST_P256 --key-usage SIGN_VERIFY --query KeyMetadata.KeyId --output text); echo $K > out/kms_key.txt
aws kms create-alias --alias-name alias/zt-grants --target-key-id $K
aws kms get-public-key --key-id alias/zt-grants --query '[KeySpec,KeyUsage,SigningAlgorithms]' --output json | tr -d '\n '; echo
aws kms get-public-key --key-id $K --query PublicKey --output text | base64 -d > out/kms_pub.der
python3 -I scripts/verify_kms.py

h "SYSTEMS MANAGER: activation"
aws iam create-role --role-name zt-ssm-role --assume-role-policy-document '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"ssm.amazonaws.com"},"Action":"sts:AssumeRole"}]}' --query Role.Arn --output text
EXP=$(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ)
aws ssm create-activation --iam-role zt-ssm-role --registration-limit 1 --expiration-date $EXP --default-instance-name zt-box --tags Key=zt:tunnel,Value=t1 Key=zt:owner,Value=u1 --query 'ActivationId' --output text > out/activation_id.txt; echo "ActivationId=$(cat out/activation_id.txt) (code withheld)"
aws ssm describe-activations
echo "-- nonexistent role"; aws ssm create-activation --iam-role nosuchrole 2>&1 | tail -1
echo "-- RegistrationLimit 0 (the CLI refuses client-side; raw call):"; ssmcall CreateActivation '{"IamRole":"zt-ssm-role","RegistrationLimit":0}'
h "SYSTEMS MANAGER: the private agent calls"
ssmcall RegisterManagedInstance '{"ActivationId":"x","ActivationCode":"y","PublicKey":"AAAA"}'
ssmcall RequestManagedInstanceRoleToken '{"Fingerprint":"x"}'
ssmcall UpdateInstanceInformation '{"AgentName":"amazon-ssm-agent","AgentVersion":"3.3.0.0","AgentStatus":"Active"}'
echo "-- does the activation now show a registration? (it cannot)"; aws ssm describe-activations --query 'ActivationList[].RegistrationsCount'
echo "-- DescribeInstanceInformation with only the activation made: (no managed node)"; aws ssm describe-instance-information --query 'length(InstanceInformationList)'
h "SYSTEMS MANAGER: the one way a managed node exists - an EC2 instance whose profile role allows ssm:UpdateInstanceInformation"
aws iam create-role --role-name zt-ec2-role --assume-role-policy-document '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"ec2.amazonaws.com"},"Action":"sts:AssumeRole"}]}' --query Role.RoleName --output text
aws iam put-role-policy --role-name zt-ec2-role --policy-name p --policy-document '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Action":"ssm:UpdateInstanceInformation","Resource":"*"}]}'
aws iam create-instance-profile --instance-profile-name zt-prof >/dev/null; aws iam add-role-to-instance-profile --instance-profile-name zt-prof --role-name zt-ec2-role
AMI=$(aws ec2 describe-images --query 'Images[0].ImageId' --output text)
I=$(aws ec2 run-instances --image-id $AMI --instance-type t3.micro --iam-instance-profile Name=zt-prof --count 1 --query 'Instances[0].InstanceId' --output text); echo $I > out/instance.txt; echo instance=$I
aws ssm describe-instance-information --query 'InstanceInformationList[].[InstanceId,PingStatus,IamRole,ResourceType]' --output text
h "SYSTEMS MANAGER: Port session document, StartSession, Resume, Terminate"
cat > out/doc.json <<'DOC'
{"schemaVersion":"1.0","description":"zt port","sessionType":"Port","parameters":{"portNumber":{"type":"String","description":"port","allowedPattern":"^([1-9]|[1-9][0-9]{1,3}|[1-5][0-9]{4}|6[0-4][0-9]{3}|65[0-4][0-9]{2}|655[0-2][0-9]|6553[0-5])$"},"localPortNumber":{"type":"String","default":"0"}},"properties":{"portNumber":"{{ portNumber }}","type":"LocalPortForwarding"}}
DOC
aws ssm create-document --name ZtPort --document-type Session --document-format JSON --content file://out/doc.json --query DocumentDescription.Status
aws ssm get-document --name ZtPort --query '[DocumentType,Status]' --output json | tr -d '\n '; echo
echo "-- StartSession (raw JSON 1.1: the CLI's start-session would exec session-manager-plugin)"
ssmcall StartSession "{\"Target\":\"$I\",\"DocumentName\":\"ZtPort\",\"Parameters\":{\"portNumber\":[\"8080\"]},\"Reason\":\"probe\"}" | tee out/start.txt
S=$(grep -o '"SessionId":"[^"]*' out/start.txt | cut -d'"' -f4)
echo "-- WebSocket upgrade at the StreamUrl"; curl -sS -i --max-time 8 --cacert "$AWS_CA_BUNDLE" -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' "$AWS_ENDPOINT_URL/v1/data-channel/$S?stream=input" | head -9
echo "-- ResumeSession"; ssmcall ResumeSession "{\"SessionId\":\"$S\"}"
echo "-- DescribeSessions Active"; ssmcall DescribeSessions '{"State":"Active"}'
echo "-- TerminateSession"; ssmcall TerminateSession "{\"SessionId\":\"$S\"}"
echo "-- TerminateSession again"; ssmcall TerminateSession "{\"SessionId\":\"$S\"}"
echo "-- ResumeSession on the terminated one"; ssmcall ResumeSession "{\"SessionId\":\"$S\"}"
echo "-- DescribeSessions History"; ssmcall DescribeSessions '{"State":"History"}'
echo "-- target never registered"; ssmcall StartSession '{"Target":"mi-0123456789abcdef0","DocumentName":"ZtPort"}'
echo "-- unknown document"; ssmcall StartSession "{\"Target\":\"$I\",\"DocumentName\":\"Nope\"}"
echo "-- portNumber that the document's allowedPattern forbids"; ssmcall StartSession "{\"Target\":\"$I\",\"DocumentName\":\"ZtPort\",\"Parameters\":{\"portNumber\":[\"99999\"]}}"

h "COGNITO"
P=$(aws cognito-idp create-user-pool --pool-name zt-pool --query UserPool.Id --output text); echo "pool=$P"
aws cognito-idp create-resource-server --user-pool-id $P --identifier zt --name zt --scopes ScopeName=connect,ScopeDescription=connect --query ResourceServer.Scopes --output json | tr -d '\n '; echo
C=$(aws cognito-idp create-user-pool-client --user-pool-id $P --client-name zt-cli --no-generate-secret --allowed-o-auth-flows code --allowed-o-auth-scopes zt/connect openid --allowed-o-auth-flows-user-pool-client --callback-urls http://127.0.0.1:8765/cb --supported-identity-providers COGNITO --explicit-auth-flows ALLOW_USER_PASSWORD_AUTH ALLOW_REFRESH_TOKEN_AUTH ALLOW_ADMIN_USER_PASSWORD_AUTH --query UserPoolClient.ClientId --output text); echo "public PKCE client=$C"
aws cognito-idp create-user-pool-domain --user-pool-id $P --domain zt-test-dom
aws cognito-idp admin-create-user --user-pool-id $P --username alice --message-action SUPPRESS --temporary-password 'Tmp-Passw0rd!' --query User.UserStatus
aws cognito-idp admin-set-user-password --user-pool-id $P --username alice --password 'Real-Passw0rd!' --permanent
aws cognito-idp admin-initiate-auth --user-pool-id $P --client-id $C --auth-flow ADMIN_USER_PASSWORD_AUTH --auth-parameters USERNAME=alice,PASSWORD='Real-Passw0rd!' > out/adminauth.json && echo "AdminInitiateAuth: tokens issued (kept in out/, not printed)"
aws cognito-idp initiate-auth --client-id $C --auth-flow USER_PASSWORD_AUTH --auth-parameters USERNAME=alice,PASSWORD='Real-Passw0rd!' --query 'AuthenticationResult.TokenType' --output text
CH=$(python3 -I -c "import secrets,base64,hashlib;v=base64.urlsafe_b64encode(secrets.token_bytes(32)).rstrip(b'=');print(base64.urlsafe_b64encode(hashlib.sha256(v).digest()).rstrip(b'=').decode())")
echo "-- hosted /oauth2/authorize with PKCE, path-style and Host-style"
A="response_type=code&client_id=$C&redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Fcb&scope=zt%2Fconnect+openid&state=s1&code_challenge=$CH&code_challenge_method=S256"
curl -sS -o /dev/null -w 'path-style /zt-test-dom/oauth2/authorize -> HTTP %{http_code}\n' --cacert "$AWS_CA_BUNDLE" "$AWS_ENDPOINT_URL/zt-test-dom/oauth2/authorize?$A"
curl -sS -o /dev/null -w 'Host: zt-test-dom.auth.us-east-1.amazoncognito.com /oauth2/authorize -> HTTP %{http_code}\n' --cacert "$AWS_CA_BUNDLE" -H 'Host: zt-test-dom.auth.us-east-1.amazoncognito.com' "$AWS_ENDPOINT_URL/oauth2/authorize?$A"
echo "-- hosted /oauth2/token, authorization_code (any code)"; curl -sS -w '  HTTP %{http_code}\n' --cacert "$AWS_CA_BUNDLE" -d "grant_type=authorization_code&code=x&client_id=$C&redirect_uri=http://127.0.0.1:8765/cb&code_verifier=abc" "$AWS_ENDPOINT_URL/zt-test-dom/oauth2/token"
echo "-- openid-configuration"; curl -sS --cacert "$AWS_CA_BUNDLE" "$AWS_ENDPOINT_URL/$P/.well-known/openid-configuration" | python3 -I -c "import json,sys;d=json.load(sys.stdin);print({k:d[k] for k in ('issuer','jwks_uri','authorization_endpoint','token_endpoint')})"
echo "-- confidential client with client_credentials + zt/connect"
read -r CC CS < <(aws cognito-idp create-user-pool-client --user-pool-id $P --client-name zt-m2m --generate-secret --allowed-o-auth-flows client_credentials --allowed-o-auth-scopes zt/connect --allowed-o-auth-flows-user-pool-client --query '[UserPoolClient.ClientId,UserPoolClient.ClientSecret]' --output text)
curl -sS --cacert "$AWS_CA_BUNDLE" -u "$CC:$CS" -d 'grant_type=client_credentials&scope=zt/connect' "$AWS_ENDPOINT_URL/zt-test-dom/oauth2/token" > out/m2m.json && echo "client_credentials: token issued (kept in out/)"
python3 -I scripts/verify_cognito.py "$P"

h "LAMBDA + API GATEWAY v2"
mkdir -p out/lam; cat > out/lam/index.py <<'PY'
import json
def handler(event, context):
    return {"statusCode": 200, "headers": {"content-type": "application/json"}, "body": json.dumps({"hello": "broker", "authorizer": event.get("requestContext", {}).get("authorizer")})}
PY
(cd out/lam && python3 -I -c "import zipfile;z=zipfile.ZipFile('f.zip','w');z.write('index.py');z.close()")
LR=$(aws iam create-role --role-name zt-lambda-role --assume-role-policy-document '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"lambda.amazonaws.com"},"Action":"sts:AssumeRole"}]}' --query Role.Arn --output text)
aws lambda create-function --function-name zt-fn-py --runtime python3.12 --handler index.handler --role $LR --zip-file fileb://out/lam/f.zip --query '[State,Runtime]' --output text
sleep 2   # a new function is Pending for about a second
aws lambda invoke --function-name zt-fn-py --payload '{}' --cli-binary-format raw-in-base64-out out/lam/resp.json --query '[StatusCode,FunctionError]' --output text; cat out/lam/resp.json; echo
echo "-- provided.al2023 (what a Rust function uses)"
aws lambda create-function --function-name zt-fn-rs --runtime provided.al2023 --handler bootstrap --role $LR --zip-file fileb://out/lam/f.zip --architectures arm64 --query '[State,Runtime]' --output text
sleep 2
aws lambda invoke --function-name zt-fn-rs --payload '{}' --cli-binary-format raw-in-base64-out --cli-error-format json out/lam/resp2.json 2>&1 | tail -6
which cargo-lambda || echo "cargo-lambda: not installed (not installed on purpose)"
API=$(aws apigatewayv2 create-api --name zt-broker --protocol-type HTTP --query ApiId --output text)
AID=$(aws apigatewayv2 create-authorizer --api-id $API --name cog --authorizer-type JWT --identity-source '$request.header.Authorization' --jwt-configuration Audience=$CC,Issuer=$AWS_ENDPOINT_URL/$P --query AuthorizerId --output text)
FARN=$(aws lambda get-function --function-name zt-fn-py --query Configuration.FunctionArn --output text)
INT=$(aws apigatewayv2 create-integration --api-id $API --integration-type AWS_PROXY --integration-uri $FARN --payload-format-version 2.0 --query IntegrationId --output text)
RID=$(aws apigatewayv2 create-route --api-id $API --route-key 'ANY /{proxy+}' --target integrations/$INT --authorization-type JWT --authorizer-id $AID --authorization-scopes zt/connect --query RouteId --output text)
aws apigatewayv2 create-route --api-id $API --route-key 'GET /open' --target integrations/$INT --query RouteKey --output text
aws apigatewayv2 create-stage --api-id $API --stage-name '$default' --auto-deploy --query StageName --output text
U=$(aws apigatewayv2 get-api --api-id $API --query ApiEndpoint --output text); echo "invoke URL: $U"
M2M=$(python3 -I -c "import json;print(json.load(open('out/m2m.json'))['access_token'])"); ADM=$(python3 -I -c "import json;print(json.load(open('out/adminauth.json'))['AuthenticationResult']['AccessToken'])")
c() { echo "-- $1"; shift; curl -sS -o out/body.txt -w "HTTP %{http_code}  " --cacert "$AWS_CA_BUNDLE" "$@"; head -c 330 out/body.txt | red; echo; }
c "valid token, but the Lambda has no resource policy for API Gateway yet" -H "Authorization: Bearer $M2M" $U/x
aws lambda add-permission --function-name zt-fn-py --statement-id apigw --action lambda:InvokeFunction --principal apigateway.amazonaws.com --source-arn "arn:aws:execute-api:us-east-1:000000000000:$API/*" --query Statement --output text >/dev/null
c "route with no authorizer, no token" $U/open
c "protected, no token" $U/x
c "protected, garbage token" -H "Authorization: Bearer abc.def.ghi" $U/x
c "protected, user token from AdminInitiateAuth (wrong audience, no zt/connect scope)" -H "Authorization: Bearer $ADM" $U/x
c "protected, valid token with zt/connect (audience = its client_id)" -H "Authorization: Bearer $M2M" -X POST -d '{}' $U/x
aws apigatewayv2 update-route --api-id $API --route-id $RID --authorization-scopes zt/other --query AuthorizationScopes --output json | tr -d '\n '; echo
c "protected, route now requires zt/other" -H "Authorization: Bearer $M2M" $U/x
aws apigatewayv2 update-authorizer --api-id $API --authorizer-id $AID --jwt-configuration Audience=$CC,Issuer=https://other.example/ >/dev/null
aws apigatewayv2 update-route --api-id $API --route-id $RID --authorization-scopes zt/connect >/dev/null
c "protected, authorizer issuer changed to another issuer" -H "Authorization: Bearer $M2M" $U/x
