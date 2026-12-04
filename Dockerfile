FROM rust:1.100-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86 AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 summaly
WORKDIR /app
COPY --from=builder /build/target/release/summaly-rs /usr/local/bin/summaly-rs
COPY summaly.example.yml ./summaly.yml
ENV SUMMALY_CONFIG=/app/summaly.yml \
    SUMMALY_HOST=0.0.0.0
EXPOSE 3000
USER summaly
CMD ["summaly-rs"]
