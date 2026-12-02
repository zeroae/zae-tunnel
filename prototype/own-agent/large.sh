#!/bin/sh
# Step 4c: 3 MB download plus 3 concurrent small requests (several smux streams) through the tunnel.
cd "$(dirname "$0")"; P="--profile zeroae-code/ZAEPowerUserAccess --region us-east-1"
ID=$(python3 -I -c "import json;print(json.load(open('state/registration.json'))['instance_id'])")
echo "date: $(date -u +%FT%TZ)"
timeout 90 aws ssm start-session $P --target $ID --document-name AWS-StartPortForwardingSession --parameters portNumber=19237,localPortNumber=19307 > state/client.log 2>&1 &
CP=$!; sleep 12
echo "local sha256: $(sha256sum state/www/big.bin | cut -c1-16)"
/usr/bin/time -f "download took %es" timeout 60 curl -sS -m 55 -o state/big.out http://127.0.0.1:19307/big.bin; echo "tunnel sha256: $(sha256sum state/big.out | cut -c1-16)"
for i in 1 2 3; do timeout 30 curl -sS -m 25 http://127.0.0.1:19307/ & done; wait %2 %3 %4 2>/dev/null; sleep 3
kill $CP 2>/dev/null; sleep 1
SID=$(grep -o 'SessionId: [^ ]*' state/client.log | cut -d' ' -f2); aws ssm terminate-session $P --session-id $SID --query SessionId --output text | sed 's/^/terminated /'
