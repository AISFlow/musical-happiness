#!/usr/bin/env bash
# Makes `.sqlx/` anew: what the store's checked reads (`checked_select!`,
# crates/store/src/db/checked.rs) are compiled from where no database is (`SQLX_OFFLINE`,
# .cargo/config.toml), the Docker image's build and every other. With `--check` it
# writes nothing and fails where the committed `.sqlx/` is not what the schema makes.
#
#   sqlx-prepare.sh [--check]
#
# It asks sqlx-cli 0.9.1 (`cargo install sqlx-cli --version 0.9.1 --locked
# --no-default-features --features postgres,rustls`) of the PostgreSQL that
# FVOCI_STORE_TEST_SUPERUSER_CONN_STRING names, as test-services.sh writes it or a
# developer's machine has it for xtask: in a database of its own, `fvoci_sqlx`, made
# with the migrations of the store before and dropped after. `.sqlx/` is made on 18,
# what xtask runs; ci.yml checks it on 17 and 19, which describe the reads alike.
set -euo pipefail

check=()
case ${1-} in
  '') ;;
  --check) check=(--check) ;;
  *)
    echo "usage: $0 [--check]" >&2
    exit 2
    ;;
esac

superuser=${FVOCI_STORE_TEST_SUPERUSER_CONN_STRING:?the address of a PostgreSQL as its superuser, as test-services.sh writes it}
if [[ $superuser != */fvoci\?* ]]; then
  echo "FVOCI_STORE_TEST_SUPERUSER_CONN_STRING names no database fvoci: $superuser" >&2
  exit 2
fi
url=${superuser/\/fvoci\?//fvoci_sqlx?}

cargo sqlx database drop -y --database-url "$url"
cargo sqlx database create --database-url "$url"
trap 'cargo sqlx database drop -y --database-url "$url"' EXIT
cargo sqlx migrate run --source crates/store/schema/postgres --database-url "$url"
cargo sqlx prepare --workspace "${check[@]}" --database-url "$url" -- --locked
