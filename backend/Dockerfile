# The stand-alone server, for Kubernetes. Build from the repository root:
#   docker build -f backend/Dockerfile -t unopod .
FROM node:24-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web ./
RUN npm run build
FROM rust:1-slim-trixie AS build
WORKDIR /app
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src
RUN cargo build --release --locked --bin unopod

# Just enough to run a compiled program: no shell, no package manager.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /app/target/release/unopod /unopod
COPY --from=web /web/dist /web
ENV STATIC_DIR=/web
EXPOSE 8787
ENTRYPOINT ["/unopod"]
