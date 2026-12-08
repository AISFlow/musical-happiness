# Builds the official litmus 0.18 WebDAV compliance suite from the upstream release
# tarball verified by SHA-256 (never vendored in this repository).
FROM debian:bookworm-slim AS build

ARG LITMUS_VERSION=0.18
ARG LITMUS_SHA256=efb3a1b91472760f66f2fcb4ca2b58af19c024fb0263ca725f1f1b44182fd8ca
ARG LITMUS_URL=https://notroj.github.io/litmus/litmus-${LITMUS_VERSION}.tar.gz

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        gcc \
        libc6-dev \
        libexpat1-dev \
        make \
        zlib1g-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /tmp/build
RUN curl -fsSL "${LITMUS_URL}" -o "litmus-${LITMUS_VERSION}.tar.gz" \
    && echo "${LITMUS_SHA256}  litmus-${LITMUS_VERSION}.tar.gz" | sha256sum -c - \
    && tar -xzf "litmus-${LITMUS_VERSION}.tar.gz" \
    && cd "litmus-${LITMUS_VERSION}" \
    && ./configure --prefix=/usr/local \
    && make -j"$(nproc)" \
    && make install

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        libexpat1 \
        zlib1g \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /usr/local /usr/local
WORKDIR /tmp
ENTRYPOINT ["/usr/local/bin/litmus"]
