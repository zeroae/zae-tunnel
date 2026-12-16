FROM public.ecr.aws/ubuntu/ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY opt/edge /opt/edge
COPY edge.env /etc/edge.env
EXPOSE 8080
CMD ["/opt/edge/start.sh"]
