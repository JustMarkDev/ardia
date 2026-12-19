FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33
WORKDIR /app
ENV NODE_ENV=production PORT=4319
COPY package.json server.mjs ./
COPY lib/ ./lib/
COPY core/ ./core/
RUN test -f core/anonymousIdentity.ts && test -f core/ingestKeys.ts
USER node
EXPOSE 4319
CMD ["node", "server.mjs"]
