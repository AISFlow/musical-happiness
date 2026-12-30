# 플랫폼 임베딩 서비스 (OCI Ampere A1)

이 디렉터리는 FVOCI 의미 검색용 벡터를 생성하는 전용 임베딩 서버 구성(`oci-embed`)입니다.
모델은 MIT 라이선스의 [BAAI/bge-m3](https://huggingface.co/BAAI/bge-m3)(1,024차원, 한국어·영어 다국어 지원)이며, [llama.cpp](https://github.com/ggml-org/llama.cpp)의 `llama-server`(MIT)가 OpenAI 호환 `POST /v1/embeddings`로 응답합니다.
요금제가 플랫폼 호스팅 임베딩을 허용하는 공유 조직의 글만 이 서버로 전송합니다.
개인 공간(`내 공간`)과 일기의 글은 어떤 요금제에서도 이 서버로 전송하지 않습니다.
관련 서버 키와 조직 설정은 [`docs/configuration.md`](../../docs/configuration.md)의 "키: 본문 검색" 절을 확인하십시오.

## 구성 컨테이너

기본 모드(`docker compose up -d --wait`)는 루프백 전용 `llama-server` 컨테이너 두 개를 띄웁니다.
독립 호스트에서 HTTPS `:443` 종단이 필요하면 `--profile proxy`로 Traefik v3 컨테이너를 함께 실행하십시오.

| 컨테이너 | 역할 | CPU 코어 및 우선순위 | 동시 요청 | 문맥 길이 | 배치 크기 |
|---|---|---|---|---|---|
| `embed-query` | 실시간 검색 질문 처리 (`127.0.0.1:18081`, `EMBED_QUERY_HOST` `:443`) | `cpuset "0"`, `cpu_shares` 2048 | 2 | 1,024 | `-b 512 -ub 256` |
| `embed-index` | 백그라운드 색인 묶음 처리 (`127.0.0.1:18082`, `EMBED_INDEX_HOST` `:443`) | `cpuset "1-3"`, `cpu_shares` 512, `nice 10` | 1 | 2,048 | `-b 2048 -ub 512` |
| `proxy` (`--profile proxy`, 선택) | Traefik v3 리버스 프록시: HTTPS `:443` 단일 포트 TLS-ALPN-01, 본문 256 KiB 상한, 속도 제한 | 공용 | — | — | — |

- 두 `llama-server` 컨테이너는 같은 GGUF 파일을 읽기 전용 `mmap`으로 공유합니다. Q8_0 모델(약 0.6 GiB) 기준으로 세 컨테이너 합계 메모리는 3 GiB 미만입니다(`mem_limit`·`memswap_limit` 각각 1 GiB, 1 GiB, 256 MiB).
- 두 `llama-server` 컨테이너는 Docker secret(`embed_api_key` → `/run/secrets/embed_api_key`)을 `--api-key-file`로 읽어 `POST /v1/embeddings`의 Bearer 토큰을 직접 검증합니다. `EMBED_API_KEY`가 비어 있거나 주석만 있으면 `llama-server`가 인증을 비활성화할 수 있습니다. `llama-server`는 `std::getline`으로 빈 줄과 0열 `#` 주석만 건너뜁니다. CRLF(`\r`), 공백만 있는 줄, 들여쓴 `#` 주석은 그대로 API 키로 취급할 수 있습니다.
- 두 컨테이너의 시작 엔트리포인트는 `llama-server`를 실행하기 전에 `/run/secrets/embed_api_key`를 검증합니다. 파일에는 NUL·CR(`\r`) 바이트가 없어야 합니다. 빈 줄·0열 `#` 주석 외의 모든 줄은 공백·제어 문자 없는 출력 가능 ASCII 토큰이어야 합니다(최소 1개 이상). 검증에 실패하면 토큰 값을 출력하지 않고 즉시 종료합니다(`compose.yaml`에는 비밀을 보간하지 않아 `docker compose config`에도 값이 노출되지 않습니다).
- `--pooling cls --embd-normalize 2` 옵션은 `bge-m3` CLS 벡터를 L2 정규화해 반환합니다. `fvoci-server`는 받은 벡터가 1,024차원이고 모든 성분이 유한한 수인지 다시 검증합니다.
- arm64 이미지는 시작 시 CPU 기능(A1 Neoverse N1의 NEON, dotprod, fp16)에 맞는 백엔드를 자동 선택합니다.
- 이미지는 태그와 SHA-256 다이제스트로 고정합니다(`ghcr.io/ggml-org/llama.cpp:server-b13258@sha256:9547…84b0`, `traefik:v3.8.2@sha256:2726…f267`). 버전을 올릴 때는 태그와 다이제스트를 함께 바꾸십시오.

## 디스크 비보존 설계

- `llama-server`는 `--log-disable`로 로그를 쓰지 않으며, Docker 로그 드라이버도 `none`으로 설정합니다.
- Traefik은 접근 로그(`accessLog`)를 켜지 않고 자체 오류만 `ERROR` 수준으로 기록합니다. 오류 로그에는 요청 본문과 헤더를 남기지 않습니다. `fvoci-embed-body` 미들웨어는 `maxRequestBodyBytes: 262144`, `memRequestBodyBytes: 262144`, `disableResponseBuffer: true`를 설정해 응답 버퍼링을 끄고 256 KiB 미만 요청을 메모리에서 처리합니다.
  - Traefik `buffering` 미들웨어(`vulcand/oxy` `multibuf`)는 요청 본문이 정확히 `262144`바이트에 도달하거나 스트리밍 본문이 상한을 넘을 때 중단하기 전에 `os.TempDir()`에 임시 파일을 생성(`os.CreateTemp`)합니다. Compose `--profile proxy`의 `proxy` 컨테이너는 `/tmp`를 메모리 `tmpfs`(`size=8m`)로 마운트하고 `memswap_limit: 256m`을 걸어 이를 RAM 안에 가둡니다.
  - 기존 네이티브·공용 호스트 Traefik(`traefik/host-dynamic/fvoci-embed.yaml`)을 쓸 때는 **반드시 스왑을 끈 호스트(`swapoff -a`)에서 호스트 Traefik이 RAM 기반 임시 저장소(`TMPDIR=/dev/shm` 또는 `tmpfs` 마운트 `/tmp`)를 쓰도록 설정**해야 합니다. 호스트 Traefik의 `/tmp`가 디스크 기반이면 `--profile proxy` 사용을 권장합니다.
- `llama-server` 컨테이너는 `cap_drop: [ALL]`, `no-new-privileges:true`, 메모리 `/tmp`(`tmpfs`), 읽기 전용 모델 마운트로 실행합니다(Docker Compose가 환경 변수 기반 secret을 `/run/secrets`에 복사하므로 `llama-server` 컨테이너에는 `read_only: true`를 걸지 않습니다).
- Traefik(`proxy`) 컨테이너는 루트 파일시스템을 읽기 전용(`read_only: true`)으로 잠그고 `/tmp`는 메모리(`tmpfs`)를 씁니다. Traefik 볼륨(`traefik-acme`)의 `/acme/acme.json`에는 ACME(`letsencrypt`)의 비공개 상태를 보관합니다. 이 파일에는 TLS 인증서, ACME 계정 개인 키, TLS 인증서 개인 키가 들어 있습니다. 볼륨 백업은 비밀 자료로 보호하십시오.
- 세 컨테이너(`embed-query`, `embed-index`, `proxy`) 모두 `memswap_limit`을 `mem_limit`과 같게 고정해 컨테이너 스왑을 막습니다. 다만 호스트 스왑이 켜져 있으면 커널이 `tmpfs`나 프로세스 메모리(특히 컨테이너 cgroup 바깥에서 도는 공용 호스트 Traefik)를 디스크 스왑으로 내보낼 수 있습니다. 디스크 비보존 불변식을 지키려면 **반드시 스왑을 끈 호스트(`swapoff -a`, `/etc/fstab`의 swap 항목 제거)** 에서 실행하십시오.

## 설치 절차

1. OCI Ampere A1 인스턴스(4 OCPU, 24 GB RAM, Ubuntu 24.04 arm64)에 Docker Engine과 Compose 플러그인을 설치하십시오. VCN 보안 목록과 호스트 방화벽에서는 **TCP 443 포트만** 여십시오(Traefik이 TLS-ALPN-01 챌린지를 `:443`에서 처리하므로 포트 80은 필요 없습니다).
2. 질문 차선 호스트(`EMBED_QUERY_HOST`, 예: `embed.example.com`)와 색인 차선 호스트(`EMBED_INDEX_HOST`, 예: `embed-index.example.com`)의 DNS A 레코드를 인스턴스 공인 IP에 연결하십시오.
3. [gpustack/bge-m3-GGUF](https://huggingface.co/gpustack/bge-m3-GGUF)(커밋 `2d48f17`)에서 모델을 내려받고 SHA-256 해시를 검증하십시오:

   ```sh
   sudo mkdir -p /srv/fvoci-embed/models
   sudo curl -fL -o /srv/fvoci-embed/models/bge-m3-Q8_0.gguf \
     https://huggingface.co/gpustack/bge-m3-GGUF/resolve/2d48f1737679ad900d5c26c5aad5410e9c70fdca/bge-m3-Q8_0.gguf
   echo "950f4a8e5e19477a6d3c26d2f162233c20002c601f75e4b002e3239997821167  /srv/fvoci-embed/models/bge-m3-Q8_0.gguf" | sha256sum -c
   ```

   같은 커밋의 `bge-m3-FP16.gguf`(약 1.2 GiB)를 쓰려면 `.env`의 `EMBED_MODEL_FILE`을 바꾸고 해당 페이지의 해시로 검증하십시오.

4. 이 디렉터리를 서버에 복사한 뒤 `.env`를 만들고 값을 채우십시오(`EMBED_QUERY_HOST`, `EMBED_INDEX_HOST`, `EMBED_ACME_EMAIL`, `EMBED_API_KEY`):

   ```sh
   cp .env.example .env
   openssl rand -hex 32     # 생성한 값을 .env의 EMBED_API_KEY에 입력
   ```

5. 호스트 구성에 따라 두 가지 방식 중 하나로 실행하십시오:
   - **기존 호스트 공용 Traefik 사용(기본값, 포트 443 충돌 방지)**: `embed-query`(`127.0.0.1:18081`)와 `embed-index`(`127.0.0.1:18082`)만 띄운 뒤 `traefik/host-dynamic/fvoci-embed.yaml`을 호스트 Traefik의 동적 설정 디렉터리에 복사하십시오. 디스크 비보존 불변식을 위해 호스트 스왑을 끄고(`swapoff -a`) 호스트 Traefik이 RAM 기반 임시 저장소(`TMPDIR=/dev/shm` 또는 `tmpfs` 마운트 `/tmp`)를 쓰도록 반드시 설정하십시오(호스트 `/tmp`가 디스크 기반이면 아래 `--profile proxy`를 권장합니다).

     ```sh
     docker compose up -d --wait
     ```

   - **독립 Traefik v3 프록시 포함(`--profile proxy`)**: 이 호스트에 별도 프록시가 없으면 내장 Traefik v3를 TCP `:443` 단일 포트로 함께 띄우십시오(`traefik/dynamic/fvoci-embed.yaml` 자동 로드).

     ```sh
     docker compose --profile proxy up -d --wait
     ```

6. 상태 확인과 시험 임베딩 요청을 실행하십시오:

   ```sh
   EMBED_API_KEY=$(sed -n 's/^EMBED_API_KEY=//p' .env)
   curl -fsS https://embed.example.com/health
   curl -fsS https://embed-index.example.com/v1/embeddings \
     -H "Authorization: Bearer $EMBED_API_KEY" -H 'Content-Type: application/json' \
     -d '{"model":"BAAI/bge-m3","input":["검색 시험"]}' | head -c 200
   ```

   - `POST /v1/embeddings`는 `llama-server`가 Bearer 토큰을 검사하며 토큰이 없거나 틀리면 `401`로 응답합니다.
   - `GET /health`는 상태 점검용으로 의도적으로 인증 없이 `200 OK`를 반환합니다.
   - 그 밖의 모든 경로와 메서드는 Traefik 라우터가 일치하지 않아 `404`로 응답합니다.

## FVOCI 서버 연결

`fvoci-server` 환경 변수에 아래 값을 설정하십시오(`docs/configuration.md`의 "키: 본문 검색" 참고):

```sh
FVOCI_EMBED_QUERY_URL=https://embed.example.com
FVOCI_EMBED_INDEX_URL=https://embed-index.example.com
FVOCI_EMBED_API_KEY=<EMBED_API_KEY와 같은 값>
FVOCI_EMBED_MODEL=BAAI/bge-m3
```

두 차선 모두 표준 HTTPS `:443` 포트를 사용하며 주소 끝에 경로를 붙이지 마십시오.
서버가 `/v1/embeddings`를 자동으로 붙입니다.
질문 차선과 색인 차선의 주소가 같으면 `FVOCI_EMBED_URL` 하나만 설정할 수 있습니다.
질문 차선이 1초 안에 응답하지 않거나 연속으로 실패하면 서버는 오류 대신 낱말 검색 결과를 그대로 반환합니다.
