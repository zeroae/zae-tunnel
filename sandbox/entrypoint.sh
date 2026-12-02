#!/bin/sh
# Register once (the registration lives in the /var/lib/amazon/ssm volume),
# start the test app on loopback, then run the agent in the foreground.
set -eu
if [ ! -s /var/lib/amazon/ssm/registration ]; then
  : "${SSM_ACTIVATION_CODE:?not registered yet: SSM_ACTIVATION_CODE is required}"
  : "${SSM_ACTIVATION_ID:?not registered yet: SSM_ACTIVATION_ID is required}"
  amazon-ssm-agent -register -y -code "$SSM_ACTIVATION_CODE" -id "$SSM_ACTIVATION_ID" -region "${AWS_REGION:-us-east-1}"
fi
mkdir -p /srv/app
echo "zae-tunnel sandbox box: hello from $(hostname)" > /srv/app/index.html
(cd /srv/app && python3 -m http.server 8080 --bind 127.0.0.1 >/var/log/test-app.log 2>&1 &)
exec amazon-ssm-agent
