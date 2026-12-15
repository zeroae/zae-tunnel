FROM public.ecr.aws/docker/library/node:24-slim
WORKDIR /srv
RUN npm install --no-audit --no-fund ws@8.18.0
COPY server.js .
EXPOSE 8080
CMD ["node", "/srv/server.js"]
