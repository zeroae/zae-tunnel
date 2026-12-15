#!/usr/bin/env bash
# PROTOTYPE #464 (Fargate): the task puts its public address in the DNS name the origin uses.
set -uo pipefail
set -a; . /etc/edge.env; set +a
for i in 1 2 3 4 5 6 7 8 9 10; do
  IP=$(curl -fsS -m 3 https://checkip.amazonaws.com | tr -d '\n') && [ -n "$IP" ] && break; sleep 0.5
done
CRED=$(curl -fsS "http://169.254.170.2${AWS_CONTAINER_CREDENTIALS_RELATIVE_URI}")
AK=$(echo "$CRED" | jq -r .AccessKeyId); SK=$(echo "$CRED" | jq -r .SecretAccessKey); TK=$(echo "$CRED" | jq -r .Token)
BODY="<ChangeResourceRecordSetsRequest xmlns=\"https://route53.amazonaws.com/doc/2013-04-01/\"><ChangeBatch><Changes><Change><Action>UPSERT</Action><ResourceRecordSet><Name>$ORIGIN_NAME</Name><Type>A</Type><TTL>$DNS_TTL</TTL><ResourceRecords><ResourceRecord><Value>$IP</Value></ResourceRecord></ResourceRecords></ResourceRecordSet></Change></Changes></ChangeBatch></ChangeResourceRecordSetsRequest>"
echo "dns: ip=$IP at $(date +%s.%N)"
curl -fsS --aws-sigv4 "aws:amz:us-east-1:route53" --user "$AK:$SK" -H "x-amz-security-token: $TK" -H 'content-type: text/xml' -d "$BODY" "https://route53.amazonaws.com/2013-04-01/hostedzone/$ZONE_ID/rrset/" | sed 's/></>\n</g' | grep -E 'Status|SubmittedAt'
echo "dns: submitted at $(date +%s.%N)"
