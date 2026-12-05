# syntax=docker/dockerfile:1
# The one bosco image: the Rust API (`bosco-api`), which serves the built web app and migrates
# its database at startup. Secrets (master key, Google client) are mounted or passed at run
# time, never baked in. See docker-compose.yml.

# Pinned by digest: moving a base image is a deliberate, reviewed change.
ARG NODE_IMAGE=node:24-alpine@sha256:116b800c3754b440ee0aa3ed2f20f5bf3d99a554bfd9adeea09ea8017f6e85f5
# The toolchain of rust-toolchain.toml, on the Debian release of the runtime image (glibc).
ARG RUST_IMAGE=rust:1.94.1-slim-bookworm@sha256:cf9dd0ec73e75f827fe59123fff9dc65af1a1c8363c3c31ee8d7f8ad0b6a5fb2
ARG RUNTIME_IMAGE=gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f

# The web app only: the API is the Rust binary below.
FROM ${NODE_IMAGE} AS web
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
WORKDIR /src
# Dependencies first, from the lockfile alone, so a source change keeps this layer.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN pnpm fetch --frozen-lockfile
COPY . .
RUN pnpm install --offline --frozen-lockfile --filter @bosco/web...
RUN pnpm turbo run build --filter=@bosco/web

FROM ${RUST_IMAGE} AS api
WORKDIR /src
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
# A toolchain bump must move RUST_IMAGE too: fail rather than build with another compiler.
RUN grep -qx "channel = \"$(rustc --version | cut -d' ' -f2)\"" rust-toolchain.toml \
  && rm rust-toolchain.toml
COPY .sqlx .sqlx
COPY crates crates
COPY modules modules
COPY packages/db/migrations packages/db/migrations
# sqlx::query! checks against the committed .sqlx/ cache; no database at build time.
# The release binary has no dev-dependencies (the test-only fixture module) and no
# test-issuer feature.
ENV SQLX_OFFLINE=true CARGO_PROFILE_RELEASE_STRIP=symbols
RUN --mount=type=cache,target=/usr/local/cargo/registry \
  --mount=type=cache,target=/src/target \
  cargo build --release --locked -p bosco-api \
  && cp target/release/bosco-api /bosco-api

# No shell, no package manager: the binary, its C runtime and CA certificates.
FROM ${RUNTIME_IMAGE} AS runtime
WORKDIR /app
# Owned by root: the API user runs them but cannot change them.
COPY --from=api /bosco-api /usr/local/bin/bosco-api
COPY --from=web /src/apps/web/dist /app/web
ENV WEB_DIST=/app/web
# uid 1000, as the previous (Node) image: the documented owner of the master key file.
USER 1000:1000
EXPOSE 3000
# The health route on HOST and PORT; 0.0.0.0 and :: reach the local listener on Linux.
HEALTHCHECK --interval=10s --timeout=5s --start-period=60s --retries=3 \
  CMD ["/usr/local/bin/bosco-api", "healthcheck"]
# No arguments: serve. `rotate-master-key ...` and `healthcheck` are the other commands.
ENTRYPOINT ["/usr/local/bin/bosco-api"]
