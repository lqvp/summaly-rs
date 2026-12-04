FROM rust:1.100-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86 AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM python:3.13-slim-bookworm@sha256:f0fa218d5b06f9b9235024fa061cde2cb141f726de52134471053d2d9b5324a3
RUN useradd --create-home --uid 10001 summaly
WORKDIR /app
COPY --from=builder /build/target/release/summaly-rs /usr/local/bin/summaly-rs
COPY plugins ./plugins
COPY summaly.example.yml ./summaly.yml
ENV SUMMALY_CONFIG=/app/summaly.yml \
    SUMMALY_HOST=0.0.0.0
EXPOSE 3000
USER summaly
CMD ["summaly-rs"]
