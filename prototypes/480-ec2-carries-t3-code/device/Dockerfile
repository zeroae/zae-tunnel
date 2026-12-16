# PROTOTYPE #480: the device. T3 Code, the test app, the probe app and zae-tunnel's agent, as a user
# with no rights, in a container of its own: no host mounts, no host network, nothing of the owner's.
FROM public.ecr.aws/docker/library/node:24-bookworm-slim AS node
FROM public.ecr.aws/ubuntu/ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git && rm -rf /var/lib/apt/lists/* && useradd -m -u 10001 dev
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY bin/ /opt/app/bin/
COPY probe/ /opt/app/probe/
COPY --chown=10001:10001 t3/ /opt/app/t3/
COPY entry.sh /opt/app/entry.sh
USER dev
WORKDIR /home/dev
CMD ["/opt/app/entry.sh"]
