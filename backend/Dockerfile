# The stand-alone server, for Kubernetes. Build from this folder:
#   docker build -t unopod .
FROM rust:1-slim-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked --bin unopod

# Just enough to run a compiled program: no shell, no package manager.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /app/target/release/unopod /unopod
EXPOSE 8787
ENTRYPOINT ["/unopod"]
