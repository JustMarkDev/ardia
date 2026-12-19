FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS build
WORKDIR /src
ENV NEXT_TELEMETRY_DISABLED=1 NEXT_PUBLIC_SITE_URL=https://ardia.dev/docs
COPY app/package.json app/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY app/ ./
RUN npx doccupine build && node scripts/prepare-subpath.mjs /docs
WORKDIR /src/nextjs-app
RUN npm install --no-audit --no-fund && npm run build

FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33
WORKDIR /app
ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PORT=3000 HOSTNAME=0.0.0.0
COPY --from=build /src/nextjs-app/.next/standalone ./
COPY --from=build /src/nextjs-app/.next/static ./.next/static
COPY --from=build /src/nextjs-app/public ./public
COPY --from=build /src/nextjs-app/services/mcp/docs-content.json /src/nextjs-app/services/mcp/docs-index.json ./services/mcp/
USER node
EXPOSE 3000
CMD ["node", "server.js"]
