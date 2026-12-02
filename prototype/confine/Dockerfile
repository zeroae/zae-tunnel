# Throwaway stand-in for "a Linux machine" running AWS's SSM agent. The
# container is NOT part of what is being tested: the agent's unprivileged
# user is an ordinary Linux user, and what matters is that user's rights.
# Root steps (install, creating and chowning the agent's directories) are
# all in this file, so every later start (register, run, restart) is
# done by the unprivileged user alone.
FROM ubuntu:24.04
ARG TARGETARCH
ARG SSM_AGENT_VERSION=3.3.5828.0
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl python3 iproute2 procps \
 && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /tmp/agent.deb \
      "https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/${SSM_AGENT_VERSION}/debian_${TARGETARCH}/amazon-ssm-agent.deb" \
 && (dpkg -i /tmp/agent.deb || true) \
 && rm /tmp/agent.deb \
 && test -x /usr/bin/amazon-ssm-agent && test -x /usr/bin/ssm-session-worker
# An ordinary user: no sudo, no extra groups.
RUN useradd --create-home --uid 1500 --shell /bin/bash agentuser
# Root step: the agent's compiled-in paths. AGENT_OWNER decides who owns them
# when a volume is first filled from the image (named volumes copy ownership).
RUN mkdir -p /var/lib/amazon/ssm /var/log/amazon/ssm /etc/amazon/ssm \
 && cp -n /etc/amazon/ssm/amazon-ssm-agent.json.template /etc/amazon/ssm/amazon-ssm-agent.json 2>/dev/null || true
# THE root step for an unprivileged run: the agent's three compiled-in directories belong to the agent user.
# (Docker re-applies the image directory's owner to an empty named volume on every start, so this must be in the image.)
RUN chown -R agentuser:agentuser /var/lib/amazon/ssm /var/log/amazon/ssm /etc/amazon/ssm
COPY entrypoint.sh /entrypoint.sh
ENTRYPOINT ["/entrypoint.sh"]
