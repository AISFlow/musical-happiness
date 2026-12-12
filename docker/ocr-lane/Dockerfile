# syntax=docker/dockerfile:1
#
# Self-hosted Tier 1 CJK scanned-paper OCR lane (`fvoci-ocr-lane`).
# Build context is the repository root; see Dockerfile.dockerignore.
#
#   docker build -f docker/ocr-lane/Dockerfile -t fvoci-ocr-lane .
#
# Runtime contract:
#   - Non-root user (`fvoci`, uid/gid 10001).
#   - Read-only root filesystem (`--read-only`), no capabilities (`--cap-drop=ALL`),
#     no new privileges (`--security-opt=no-new-privileges:true`).
#   - No network egress: none of the flags above blocks it, so run the container on a
#     network without an outside route (`docker network create --internal`) that only
#     the calling server joins. No deployment file in this repository starts it yet.
#   - Bearer API key mounted as a read-only file (`--api-key-file` / `OCR_LANE_API_KEY_FILE`).
#   - Works natively on both linux/amd64 and linux/arm64 (Ampere A1).

ARG RUST_VERSION=1

# Stage 1: Fetch and verify pinned ONNX Runtime library and Tier 1 ONNX models by SHA-256.
FROM debian:trixie-slim AS models
ARG TARGETARCH
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

RUN set -eu; \
    mkdir -p /out/lib /out/models /tmp/dl; \
    case "${TARGETARCH}" in \
      amd64) \
        ort_file="onnxruntime-linux-x64-1.31.1.tgz"; \
        ort_sha="c849e36a1ef3e22d4ff217b9d1ce4a3cf5b9467b975610913ae959ad5b16bdc9"; \
        ort_dir="onnxruntime-linux-x64-1.31.1" ;; \
      arm64) \
        ort_file="onnxruntime-linux-aarch64-1.31.1.tgz"; \
        ort_sha="5317505e2da99be65f8e2775ba3c2afd6d2961fd78aba1bd8f56159f48820c78"; \
        ort_dir="onnxruntime-linux-aarch64-1.31.1" ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL --retry 3 \
      "https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/${ort_file}" \
      -o "/tmp/dl/${ort_file}"; \
    echo "${ort_sha}  /tmp/dl/${ort_file}" | sha256sum --check --strict; \
    tar -xzf "/tmp/dl/${ort_file}" -C /out/lib --strip-components=2 \
      "${ort_dir}/lib/libonnxruntime.so.1.31.1"; \
    ln -s libonnxruntime.so.1.31.1 /out/lib/libonnxruntime.so; \
    rm -f "/tmp/dl/${ort_file}"

RUN set -eu; \
    fetch_pinned() { \
      local url="$1" sha="$2" dest="$3"; \
      curl -fsSL --retry 3 "$url" -o "$dest"; \
      echo "${sha}  ${dest}" | sha256sum --check --strict; \
    }; \
    fetch_pinned \
      "https://huggingface.co/PaddlePaddle/PP-DocLayoutV3_onnx/resolve/46bbdf188bb0a772c08aed74882ce7e51a8f1ea6/inference.onnx" \
      "45bf71750b00739a41fc209f132eb104a4d6b5bb29483c9078164d8b87cf28ba" \
      "/out/models/pp-doclayoutv3.onnx"; \
    fetch_pinned \
      "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx" \
      "4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae" \
      "/out/models/det.onnx"; \
    fetch_pinned \
      "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/korean_PP-OCRv5_rec_mobile.onnx" \
      "cd6e2ea50f6943ca7271eb8c56a877a5a90720b7047fe9c41a2e541a25773c9b" \
      "/out/models/rec-ko.onnx"; \
    fetch_pinned \
      "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx" \
      "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884" \
      "/out/models/rec-cjk.onnx"

# Stage 2: Build the release Rust binary (no C++ compilation or runtime downloads).
FROM rust:${RUST_VERSION}-trixie AS build
ARG TARGETARCH
ARG FVOCI_CARGO_TARGET_CACHE=fvoci-ocr-lane-cargo-target
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
COPY xtask ./xtask
RUN --mount=type=cache,id=fvoci-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=${FVOCI_CARGO_TARGET_CACHE}-${TARGETARCH},target=/src/target,sharing=locked \
    find Cargo.toml Cargo.lock clippy.toml crates xtask -exec touch -c -d @4102444800 {} + \
    && cargo build --release --locked -p fvoci-ocr-lane \
    && cp target/release/fvoci-ocr-lane /fvoci-ocr-lane

# Stage 3: Minimal non-root runtime image (read-only rootfs safe, no curl/certs/egress).
FROM debian:trixie-slim
RUN useradd --system --uid 10001 --no-create-home --shell /usr/sbin/nologin fvoci
COPY --from=build --chmod=0555 /fvoci-ocr-lane /opt/fvoci/fvoci-ocr-lane
COPY --from=models /out/lib/ /opt/fvoci/lib/
COPY --from=models /out/models/ /opt/fvoci/models/

ENV OCR_LANE_BIND=0.0.0.0:8090 \
    OCR_LANE_MODELS_DIR=/opt/fvoci/models \
    OCR_LANE_ORT_LIB_PATH=/opt/fvoci/lib/libonnxruntime.so \
    OCR_LANE_THREADS=3 \
    OMP_NUM_THREADS=3

USER 10001:10001
WORKDIR /opt/fvoci
EXPOSE 8090

HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=2s --retries=3 \
    CMD ["/opt/fvoci/fvoci-ocr-lane", "--check-ready"]

ENTRYPOINT ["/opt/fvoci/fvoci-ocr-lane"]

LABEL org.opencontainers.image.title="fvoci-ocr-lane" \
      org.opencontainers.image.description="Self-hosted Tier 1 CJK scanned-paper OCR lane" \
      org.opencontainers.image.source="https://github.com/AISFlow/fvoci" \
      org.opencontainers.image.licenses="MIT"
