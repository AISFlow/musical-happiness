#!/usr/bin/env bash
# Starts the containers of the tests where `cargo xtask test` does not start them (it
# makes PostgreSQL 18 and S3 only when no address is given), and writes their addresses
# to the job's environment, where xtask and the other tests take them.
#
#   test-services.sh postgres [s3]
#   test-services.sh postgres-17 | postgres-19
#   test-services.sh stock-18
#
# It makes what xtask/src/containers/ makes (`prepare_postgres` and
# `prepare_object_store` in prepare.rs, the images in images.rs, the names and ports in
# containers.rs above it): the same images, names, ports, credentials and role. Change
# one with the other. FVOCI_TEST_PG_CONTAINER and FVOCI_TEST_PG_PORT name another
# PostgreSQL container and port, as they do for xtask. `postgres-17` and `postgres-19`
# make the same PostgreSQL from the image of that major, where xtask makes 18 only: the
# other majors the server supports (docs/configuration.md), for the store's tests on
# them (ci.yml's `rust-postgres-versions`). Each image is `pgvector/pgvector`'s: the
# official `postgres` of its major, on the same Debian (trixie), with pgvector's
# extension `vector` available. A digest names the image and Docker reads no tag beside
# it, so each start checks the image itself: that the pin is an index for linux/amd64
# and linux/arm64 (asking the registry), then in the container the major, `vector` of
# the tag's version, the Debian and glibc collation of the stock images, and the host's
# machine. It creates no extension. Like xtask's, it keeps nothing durable: the
# databases live for one job. Each has a name and a port of its own, so that no run of
# xtask takes it for its own. The addresses of the PostgreSQL started last are the ones
# the job's later steps see. The credentials are the tests' own, of a database that
# lives for one job on the runner's loopback interface.
set -euo pipefail

POSTGRES=fvoci-test-postgres
POSTGRES_PORT=15434
POSTGRES_IMAGE='pgvector/pgvector:1.0.0-pg18-trixie@sha256:63e9cea029fb69c2afb405eadc3e39e40d0619028d7745d203c04fd3352d3f2d'
POSTGRES_17_IMAGE='pgvector/pgvector:1.0.0-pg17-trixie@sha256:5b07d56d9dff59b4dcfa6bb385f1870c9c4a2f30389bab4444e8d361e0739061'
POSTGRES_19_IMAGE='pgvector/pgvector:1.0.0-pg19-trixie@sha256:982950097fbc56a7e66f3e2a064d767c7421bd58cf879d9ea1e4be403e2bb837'
# The stock image of 18 that every PostgreSQL here ran before pgvector's: what `stock-18`
# shows the schema is refused on, for want of `vector`.
POSTGRES_STOCK_18_IMAGE='postgres:18@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328'
# The Debian of the stock `postgres` images and the version of its glibc's collation,
# which docker/compose.yaml's volumes were made with: an image of another glibc orders
# text otherwise, and an index over text it opens is misordered. Changing them is a
# change of how text sorts, never part of a bump.
POSTGRES_DEBIAN=trixie
POSTGRES_COLLATION=2.41
S3=fvoci-test-s3
S3_PORT=18333
S3_BUCKET=fvoci-test
S3_IMAGE='chrislusf/seaweedfs:4.57@sha256:ac75168c58bd25cb9a01ae7e41647373c53a20894ed5696f3aa2d17f12a29e6f'

# Tries a command every half second until it succeeds, for 90 seconds by the clock.
wait_for() {
  local what=$1
  shift
  SECONDS=0
  while ((SECONDS < 90)); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 0.5
  done
  echo "$what was not ready after 90 seconds" >&2
  return 1
}

# PostgreSQL of the major $1 from the image $2, named $3 on the port $4 unless the
# environment names another.
postgres() {
  local major=$1 image=$2
  local name=${FVOCI_TEST_PG_CONTAINER:-$3} port=${FVOCI_TEST_PG_PORT:-$4}
  local platforms version vector wanted machine host codename collation
  if ! [[ $port =~ ^[1-9][0-9]{0,4}$ ]] || ((port > 65535)); then
    echo "FVOCI_TEST_PG_PORT is no port: $port" >&2
    return 2
  fi
  # The pin is the index of both machines' images, not one machine's manifest: CI runs
  # amd64, the test server arm64. Asked of the registry, before anything runs.
  if ! platforms=$(docker buildx imagetools inspect --raw "$image" | jq --raw-output \
    '[.manifests[]?.platform | select(.os == "linux") | .architecture] | unique | join(",")'); then
    echo "$name: the registry did not describe $image" >&2
    return 1
  fi
  if [[ ,$platforms, != *,amd64,* || ,$platforms, != *,arm64,* ]]; then
    echo "$name: $image is no index of linux/amd64 and linux/arm64 (${platforms:-one manifest})" >&2
    return 1
  fi
  docker run --detach --name "$name" \
    --env POSTGRES_USER=postgres --env POSTGRES_PASSWORD=fvoci-test --env POSTGRES_DB=fvoci \
    --shm-size 1073741824 --publish "127.0.0.1:$port:5432" \
    "$image" -c max_connections=300 \
    -c fsync=off -c synchronous_commit=off -c full_page_writes=off
  # Over TCP: while the image makes a new database it answers on the socket only.
  wait_for "$name" docker exec "$name" \
    pg_isready --host 127.0.0.1 --username postgres --dbname fvoci
  # The server the image runs, which the tests take for the major asked for.
  version=$(docker exec "$name" psql --username postgres --dbname fvoci \
    --tuples-only --no-align --command 'SHOW server_version_num')
  if ! [[ $version =~ ^[0-9]+$ ]] || ((version / 10000 != major)); then
    echo "$name runs PostgreSQL $version, not $major" >&2
    return 1
  fi
  # pgvector's `vector`, which the schema is to create: asked after, never created here.
  vector=$(docker exec "$name" psql --username postgres --dbname fvoci \
    --tuples-only --no-align --command \
    "SELECT default_version FROM pg_available_extensions WHERE name = 'vector'")
  if [[ -z $vector ]]; then
    echo "$name: the image $image has no extension vector (pgvector)" >&2
    return 1
  fi
  # The version of pgvector the tag names (`pgvector/pgvector:<version>-pg<major>-…`).
  wanted=${image#pgvector/pgvector:}
  wanted=${wanted%%-pg*}
  if [[ $vector != "$wanted" ]]; then
    echo "$name: the image $image has vector $vector, not $wanted" >&2
    return 1
  fi
  # The machine of the image that runs: the host's, not another's under emulation.
  machine=$(docker exec "$name" uname -m)
  host=$(docker info --format '{{.Architecture}}')
  if [[ $machine != "$host" ]]; then
    echo "$name: the image $image runs for $machine on a $host host" >&2
    return 1
  fi
  # The Debian and the collation of text the stock images have, whatever the tag says.
  codename=$(docker exec "$name" sh -c '. /etc/os-release && echo "$VERSION_CODENAME"')
  collation=$(docker exec "$name" psql --username postgres --dbname fvoci \
    --tuples-only --no-align --command \
    "SELECT pg_database_collation_actual_version(oid) FROM pg_database WHERE datname = 'fvoci'")
  if [[ $codename != "$POSTGRES_DEBIAN" || $collation != "$POSTGRES_COLLATION" ]]; then
    echo "$name: the image $image is Debian $codename with collation $collation," \
      "not $POSTGRES_DEBIAN with $POSTGRES_COLLATION" >&2
    return 1
  fi
  echo "$name: PostgreSQL $version with vector $vector available, Debian $codename," \
    "collation $collation, $machine, on port $port"
  # The role the tests connect as, as the server does: no superuser, held by row-level
  # security, and the owner of nothing. The superuser makes the tests' databases and
  # owns their tables.
  docker exec "$name" psql --username postgres --dbname fvoci \
    --set ON_ERROR_STOP=1 --quiet --command "
      CREATE ROLE fvoci LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE
        PASSWORD 'fvoci-test';"
  local at="localhost:$port/fvoci?sslmode=disable"
  {
    echo "FVOCI_STORE_TEST_CONN_STRING=postgres://fvoci:fvoci-test@$at"
    echo "FVOCI_STORE_TEST_SUPERUSER_CONN_STRING=postgres://postgres:fvoci-test@$at"
  } >>"$GITHUB_ENV"
}

# 200: the bucket was made. 409: it was there already.
bucket_answers() {
  local status
  status=$(curl --silent --output /dev/null --write-out '%{http_code}' --max-time 2 \
    --request PUT "http://localhost:$S3_PORT/$S3_BUCKET")
  [[ $status == 200 || $status == 409 ]]
}

s3() {
  docker run --detach --name "$S3" --publish "127.0.0.1:$S3_PORT:8333" \
    "$S3_IMAGE" server -s3 -s3.port=8333
  wait_for "the bucket of $S3" bucket_answers
  {
    echo "FVOCI_S3_TEST_ENDPOINT=localhost:$S3_PORT"
    echo "FVOCI_S3_TEST_BUCKET=$S3_BUCKET"
  } >>"$GITHUB_ENV"
}

# The schema on the stock image of 18, which has no `vector`: it is to be refused at
# once, by the statement that makes the extension, and nothing of it left made. Nothing
# is written to the job's environment, and the container goes when it is done.
stock_18() {
  local name=${FVOCI_TEST_PG_CONTAINER:-$POSTGRES}-stock status=0
  docker run --detach --name "$name" \
    --env POSTGRES_USER=postgres --env POSTGRES_PASSWORD=fvoci-test --env POSTGRES_DB=fvoci \
    "$POSTGRES_STOCK_18_IMAGE" >/dev/null
  stock_18_refuses "$name" || status=$?
  docker rm --force --volumes "$name" >/dev/null
  return "$status"
}

stock_18_refuses() {
  local name=$1 out tables
  wait_for "$name" docker exec "$name" \
    pg_isready --host 127.0.0.1 --username postgres --dbname fvoci
  if out=$(docker exec --interactive "$name" psql --username postgres --dbname fvoci \
    --set ON_ERROR_STOP=1 --single-transaction --quiet \
    <crates/store/schema/postgres/0001_baseline.sql 2>&1); then
    echo "$name: the schema ran on $POSTGRES_STOCK_18_IMAGE, which has no vector" >&2
    return 1
  fi
  if [[ $out != *'extension "vector" is not available'* ]]; then
    echo "$name: the schema failed on the stock image otherwise than for vector:" >&2
    echo "$out" >&2
    return 1
  fi
  tables=$(docker exec "$name" psql --username postgres --dbname fvoci --tuples-only \
    --no-align --command "SELECT count(*) FROM pg_class WHERE relname = 'organizations'")
  if [[ $tables != 0 ]]; then
    echo "$name: the refused schema left tables behind" >&2
    return 1
  fi
  echo "$name: the schema is refused on stock PostgreSQL 18 for want of vector"
}

for service in "$@"; do
  case $service in
    postgres) postgres 18 "$POSTGRES_IMAGE" "$POSTGRES" "$POSTGRES_PORT" ;;
    postgres-17) postgres 17 "$POSTGRES_17_IMAGE" "$POSTGRES-17" 15417 ;;
    postgres-19) postgres 19 "$POSTGRES_19_IMAGE" "$POSTGRES-19" 15419 ;;
    s3) s3 ;;
    stock-18) stock_18 ;;
    *)
      echo "unknown service: $service" >&2
      exit 2
      ;;
  esac
done
