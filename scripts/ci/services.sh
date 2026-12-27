#!/usr/bin/env bash
# services.sh up|down: the databases that some of the server's tests need, in Docker, on ports of their
# own: Postgres, a Redis and an S3 server. `up` prints the variables that name them, which
# `npm run ci -- core` and `npm run check -- --rust` take by themselves. For your own shell:
#   eval "$(scripts/ci/services.sh up)"
# Never point the tests at a database that serves anything: they fill and empty it.
set -euo pipefail
case ${1:-} in
  up)
    # The images are CI's, and the ports CI's with a 5 before them (.github/workflows/ci.yml, `services`):
    # run-job.mjs goes by that.
    docker rm -fv litegen-test-pg litegen-test-redis litegen-test-s3 > /dev/null 2>&1 || true
    docker run -d --name litegen-test-pg -p 127.0.0.1:55432:5432 -e POSTGRES_PASSWORD=pw -e POSTGRES_DB=litegen_test postgres:16-alpine > /dev/null
    docker run -d --name litegen-test-redis -p 127.0.0.1:56379:6379 redis:7-alpine > /dev/null
    docker run -d --name litegen-test-s3 -p 127.0.0.1:59000:8000 -e REMOTE_MANAGEMENT_DISABLE=1 zenko/cloudserver > /dev/null
    for _ in $(seq "${WAIT:-60}"); do
      if docker exec litegen-test-pg pg_isready -h 127.0.0.1 -U postgres > /dev/null 2>&1 && [[ $(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:59000/) != 000 ]]; then break; fi
      sleep 1
    done
    mkdir -p "${TMPDIR:-/tmp}/litegen-ci"
    tee "${TMPDIR:-/tmp}/litegen-ci/services.env" << 'ENV'
export LITEGEN_PG_TEST_URL=postgres://postgres:pw@127.0.0.1:55432/litegen_test
export LITEGEN_REDIS_TEST_URL=redis://127.0.0.1:56379
export LITEGEN_S3_TEST_ENDPOINT=http://127.0.0.1:59000
export LITEGEN_S3_TEST_KEY=accessKey1
export LITEGEN_S3_TEST_SECRET=verySecretKey1
ENV
    ;;
  down)
    docker rm -fv litegen-test-pg litegen-test-redis litegen-test-s3 > /dev/null
    rm -f "${TMPDIR:-/tmp}/litegen-ci/services.env"
    ;;
  *) echo 'usage: scripts/ci/services.sh up|down' >&2; exit 2 ;;
esac
