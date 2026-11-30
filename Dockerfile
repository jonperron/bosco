# syntax=docker/dockerfile:1
# The one bosco image: the API, which serves the built web app and migrates
# its database at startup. Secrets (master key, Google client) are mounted
# or passed at run time, never baked in. See docker-compose.yml.

# Pinned by digest: moving the base image is a deliberate, reviewed change.
ARG NODE_IMAGE=node:24-alpine@sha256:116b800c3754b440ee0aa3ed2f20f5bf3d99a554bfd9adeea09ea8017f6e85f5

FROM ${NODE_IMAGE} AS build
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
WORKDIR /src
# Dependencies first, from the lockfile alone, so a source change keeps this layer.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN pnpm fetch --frozen-lockfile
COPY . .
RUN pnpm install --offline --frozen-lockfile
RUN pnpm turbo run build --filter=@bosco/api... --filter=@bosco/web
# Production dependencies only; workspace packages ship their "files" (dist, migrations).
RUN pnpm --filter @bosco/api deploy --prod /out

FROM ${NODE_IMAGE} AS runtime
ENV NODE_ENV=production
# The runtime needs node alone: no package managers to run or exploit.
RUN rm -rf /usr/local/lib/node_modules /usr/local/bin/npm /usr/local/bin/npx \
  /usr/local/bin/corepack /usr/local/bin/yarn /usr/local/bin/yarnpkg /opt/yarn-*
WORKDIR /app
# Owned by root: the node user runs the code but cannot change it.
# apps/api/dist/../../web/dist is where resolveWebDist finds the web app.
COPY --from=build /out/package.json apps/api/package.json
COPY --from=build /out/node_modules apps/api/node_modules
COPY --from=build /src/apps/api/dist apps/api/dist
COPY --from=build /src/apps/web/dist apps/web/dist
USER node
EXPOSE 3000
# The health route; 0.0.0.0 and :: reach the local listener on Linux.
HEALTHCHECK --interval=10s --timeout=5s --start-period=60s --retries=3 \
  CMD ["node", "-e", "const h=process.env.HOST||'127.0.0.1';fetch(`http://${h.includes(':')?`[${h}]`:h}:${process.env.PORT||3000}/api/health`).then(r=>process.exit(r.ok?0:1),()=>process.exit(1))"]
CMD ["node", "apps/api/dist/main.js"]
