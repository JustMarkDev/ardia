FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS build
WORKDIR /app
RUN npm install -g pnpm@12.21.0
COPY app/package.json app/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile --ignore-workspace
COPY app/ ./
COPY site/ /site/
COPY core/ /packages/core/src/
RUN pnpm build && pnpm prune --prod --ignore-workspace

FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33
WORKDIR /app
ENV NODE_ENV=production PORT=3000 HOST=0.0.0.0
COPY --from=build /app/package.json /app/server.mjs ./
COPY --from=build /app/node_modules ./node_modules
COPY --from=build /app/dist ./dist
USER node
EXPOSE 3000
CMD ["node", "server.mjs"]
