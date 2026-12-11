# 플랫폼의 임베딩 서비스 (OCI Ampere A1)

fvoci의 의미 검색이 쓰는 벡터를 만드는 서버 한 대다. 모델은 [BAAI/bge-m3](https://huggingface.co/BAAI/bge-m3)(MIT, 1,024차원, 한국어와 영어를 같은 공간에 놓는다)이고, [llama.cpp](https://github.com/ggml-org/llama.cpp)의 `llama-server`(MIT)가 OpenAI와 같은 모양의 `POST /v1/embeddings`로 답한다. 요금제가 플랫폼의 임베딩을 허락하는 조직의 글만 여기로 온다. 개인 공간과 일기의 글은 어떤 요금제에서도 오지 않는다. 키와 조직의 선택은 [`docs/configuration.md`](../../docs/configuration.md)의 "키: 본문 검색"이 말한다.

## 무엇이 도는가

`compose.yaml`의 컨테이너 셋:

| 컨테이너 | 하는 일 | 코어 | 동시 요청 | 문맥 | 배치 |
|---|---|---|---|---|---|
| `embed-query` | 검색이 기다리는 질문 (포트 443) | `cpuset "0"`, `cpu_shares` 2048 | 2 | 1,024 | `-b 512 -ub 256` |
| `embed-index` | 임베딩 작업의 묶음 (포트 8443) | `cpuset "1-3"`, `cpu_shares` 512, `nice 10` | 1 | 2,048 | `-b 2048 -ub 512` |
| `proxy` | Caddy: TLS, Bearer 토큰, 본문 256 KiB까지 | 나머지 | | | |

- 두 llama-server는 같은 GGUF 파일을 읽기 전용으로 `mmap`한다(llama-server의 기본값). 커널이 그 파일을 메모리에 한 벌만 두므로 Q8_0(약 0.6 GiB)일 때 세 컨테이너를 합쳐 3 GiB 아래다(`mem_limit` 1 GiB, 1 GiB, 256 MiB).
- `--pooling cls --embd-normalize 2`: bge-m3의 CLS 벡터를 L2로 정규화해 돌려준다. 서버는 받은 벡터가 1,024차원이고 모든 성분이 유한한 수인지 다시 확인한다.
- arm64 이미지에는 ARM의 기능 수준마다 CPU 백엔드가 들어 있고, llama.cpp가 시작할 때 그 기계에 맞는 것을 고른다. A1(Neoverse N1)에서는 NEON, dotprod, fp16을 쓰는 것이다.
- 이미지는 태그와 다이제스트로 고정한다: `ghcr.io/ggml-org/llama.cpp:server-b13151@sha256:a43f…444b`, `caddy:2.10-alpine@sha256:4c6e…530d`. 올릴 때는 두 값을 함께 바꾼다.

## 디스크에 남기지 않는 것

- llama-server는 `--log-disable`로 아무것도 적지 않고, Docker의 로그 드라이버도 `none`이다.
- Caddy는 요청을 적지 않는다(접근 로그 없음, 자기 오류만 `ERROR` 수준으로). 오류에는 요청 본문이 들어가지 않는다.
- 컨테이너의 파일 시스템은 읽기 전용이고 `/tmp`는 메모리(tmpfs)다. 모델 디렉터리도 읽기 전용으로 붙는다.
- Caddy의 볼륨 `caddy-data`·`caddy-config`에는 인증서와 그 설정만 있다.

## 세우는 법

1. A1 인스턴스(4 OCPU, 24 GB, Ubuntu 24.04 arm64)에 Docker Engine과 Compose 플러그인을 설치한다. VCN의 보안 목록과 호스트의 방화벽에서 TCP 80, 443, 8443을 연다(80은 Let's Encrypt 인증서를 받을 때만 쓴다).
2. 쓸 이름(예: `embed.example.com`)의 DNS A 레코드가 인스턴스의 공인 주소를 가리키게 한다.
3. 모델을 받고 해시를 확인한다. 파일은 [gpustack/bge-m3-GGUF](https://huggingface.co/gpustack/bge-m3-GGUF)의 커밋 `2d48f17`에 있는 것이다:

   ```sh
   sudo mkdir -p /srv/fvoci-embed/models
   sudo curl -fL -o /srv/fvoci-embed/models/bge-m3-Q8_0.gguf \
     https://huggingface.co/gpustack/bge-m3-GGUF/resolve/2d48f1737679ad900d5c26c5aad5410e9c70fdca/bge-m3-Q8_0.gguf
   echo "950f4a8e5e19477a6d3c26d2f162233c20002c601f75e4b002e3239997821167  /srv/fvoci-embed/models/bge-m3-Q8_0.gguf" | sha256sum -c
   ```

   같은 커밋의 `bge-m3-FP16.gguf`(약 1.2 GiB)를 쓰려면 `.env`의 `EMBED_MODEL_FILE`을 바꾸고 해시는 그 페이지에서 확인한다.
4. 이 디렉터리를 서버에 두고 `.env`를 만든다:

   ```sh
   cp .env.example .env
   openssl rand -hex 32     # 이 값을 EMBED_API_KEY에
   docker compose up -d --wait
   ```

5. 확인한다:

   ```sh
   EMBED_API_KEY=$(sed -n 's/^EMBED_API_KEY=//p' .env)   # Compose가 읽은 값은 셸에 없다
   curl -fsS https://embed.example.com/health
   curl -fsS https://embed.example.com:8443/v1/embeddings \
     -H "Authorization: Bearer $EMBED_API_KEY" -H 'Content-Type: application/json' \
     -d '{"model":"BAAI/bge-m3","input":["검색 시험"]}' | head -c 200
   ```

   토큰이 없거나 다르면, 또는 `/v1/embeddings`와 `/health` 밖의 경로면 404다.

## fvoci를 이어 붙이기

fvoci 서버의 환경에 넣는다(`docs/configuration.md`의 "키: 본문 검색"):

```sh
FVOCI_EMBED_QUERY_URL=https://embed.example.com
FVOCI_EMBED_INDEX_URL=https://embed.example.com:8443
FVOCI_EMBED_API_KEY=<EMBED_API_KEY와 같은 값>
FVOCI_EMBED_MODEL=BAAI/bge-m3
```

주소에는 경로를 붙이지 않는다: 서버가 `/v1/embeddings`를 붙인다. 두 주소가 같으면 `FVOCI_EMBED_URL` 하나로 줄 수 있다. 서버는 시작할 때 주소와 키의 모양을 확인하고, 질문 차선은 1초 안에 답하지 않거나 잇달아 실패하면 그 검색을 낱말로만 돌려준다.
