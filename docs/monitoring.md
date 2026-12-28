# Watching litegen: one request, the log, the metrics and the traces

What litegen says of itself, how to find out why one request failed, and how to be told when something is wrong. What to
do about it is in the [runbook](RUNBOOK.md).

- [One request](#one-request)
- [The log](#the-log)
- [The metrics](#the-metrics), with ready [rules and a dashboard](#rules-and-a-dashboard)
- [Traces](#traces)

## One request

Every answer has the header `X-Request-Id`. It is the id the request came with in that header, if that is 1 to 128
visible ASCII characters, else a new one, `req-` and a UUID. Every line that litegen logs about the request has it, and
so has its trace.

A generation that failed also names its row in the request log, as `generation_id` in the error:

```json
{ "error": { "code": "vendor_error", "message": "openai failed for model …", "retryable": true, "generation_id": "litegen-img-6750dc61-…" } }
```

So when somebody asks why a request failed, ask for either id, and:

- `GET /v1/logs/{generation_id}` shows the row: the model, the vendor, how long it took, and what the vendor said;
- `docker logs litegen | grep <id>`, or a search in whatever collects the log, shows what litegen did about it. Search
  for the request's id found there to see all of it.

## The log

litegen writes its log to its standard output. In a file, with Docker or behind a pipe it is one plain line an event:

```
2026-12-27T14:03:11.204513Z  WARN request{request_id=req-6b1f… method=POST route=/v1/images/generations key_id=8f14…}: litegen::api::handlers::submit::record: Image generation failed generation_id=litegen-img-6750dc61-… model=openai/gpt-image-2.6-flare provider=openai code=vendor_error error=openai failed for model …
```

Nobody else writes a line of it: what a caller or a vendor said stands in the line it belongs to, a line break in it as `\n`.

What stands in `request{…}` is the request the line belongs to: its id, method and route, and once they are known
whose it is (`org_id`, `key_id` or `user_id`) and the generation it made or failed at (`generation_id`). The route is
as litegen declares it, `/v1/generations/{id}`, and never the address itself, which may hold a secret.

- **On a terminal** the log is for whoever sits there: several lines an event, in colours. `NO_COLOR=1` leaves the
  colours out.
- **As JSON**, one object a line, with `observability.json_logs: true` (`LITEGEN__OBSERVABILITY__JSON_LOGS=true`). The
  request is the first of an event's `spans`. To read it by eye:
  `docker logs litegen | jq -r '[.timestamp, .level, .fields.message, .spans[0].request_id // ""] | @tsv'`.
- **How much it says** is `observability.log_level`, or `RUST_LOG`, which beats it: `info` (the default), `warn`, or a
  filter such as `info,litegen=debug`. A `RUST_LOG` that is none of them (`WARNING`, `verbose`) is passed over, and the
  log's first lines say so.

What the levels mean:

| Level | What it is for |
|---|---|
| `ERROR` | A fault of litegen's own, or a part of it that can't work. Look at each. |
| `WARN` | A vendor failed, or refused the gateway's key; something was slow, given up or tried again. Look when they pile up. |
| `INFO` | What happened. A vendor that refuses a prompt is here: that is its caller's matter. |

A request that was refused, or failed, leaves one line with its status, its error's [code](errors.md) and how long it took
in milliseconds, so "all our calls got a 401 since two o'clock" can be looked up:

```
2026-12-27T14:03:11.204513Z  INFO request{request_id=req-0c5e… method=GET route=/v1/keys}: litegen::api::requests: a request was refused, or failed status=401 code=authentication_error ms=2
```

There is none for an address litegen doesn't have, which is mostly somebody trying for holes. A caller who hangs up
before the answer leaves `a caller hung up before the answer`; what they asked a vendor for goes on, and is billed. An
agent's tool call that fails is a 200 to HTTP, so it has a line of its own: `an MCP tool call was refused, or failed`,
with the `tool` and the `code`.

litegen puts no key, password or prompt into its log at any level, and of a webhook's address no more than the host. What a
vendor says of a failure is there in the vendor's own words.

## The metrics

`GET /metrics` has litegen's numbers in the form Prometheus reads. `observability.metrics_path` moves it,
`observability.metrics_enabled: false` turns it off. Every replica has its own: have Prometheus read each of them, not the
balancer in front.

### Who may read them

As litegen comes, anybody who can reach them. They name no customer, but they say how much is made and with whom.
Set `observability.metrics_token` (`LITEGEN__OBSERVABILITY__METRICS_TOKEN`) to a secret of your own
(`openssl rand -hex 32`), and only whoever sends it reads them. It opens nothing else, so Prometheus' configuration
doesn't have to hold a key that can do more:

```yaml
scrape_configs:
  - job_name: litegen
    authorization:
      credentials_file: /etc/prometheus/litegen-metrics-token
    static_configs:
      - targets: ["litegen:4000"]
```

With the token set, or with `observability.metrics_require_auth: true`, the master key opens them too, and in a
single-tenant deployment a key with the `read` scope. Then they also say what was spent.

### What there is

| Series | Labels | What it says |
|---|---|---|
| `litegen_generations_total` | `media`, `provider`, `model`, `status` | Generations that ended: `completed`, `failed`, `cancelled`, or `cached` for one the cache answered. A clip or a 3D job counts when it ends, not when it is sent. |
| `litegen_generation_seconds` | `media`, `provider` | A histogram of how long the completed ones took, from the request to the result. |
| `litegen_spend_usd_total` | `provider` | What generations were charged, in USD. Only where the metrics need a credential. |
| `litegen_vendor_calls_total` | `provider`, `media`, `key`, `outcome` | Calls that ask a vendor for a generation, each try by itself. `key` is `gateway`, or `own` for an organization's own key. `outcome` is `ok` or one of those below. |
| `litegen_vendor_call_seconds` | `provider`, `media` | A histogram of how long the vendor took to answer such a call. |
| `litegen_circuit_open` | `provider`, `model` | 1 while litegen leaves the model alone at this vendor, since it kept failing; 0 once it asks there again. The model `*` is every one there, for requests on the gateway's own key. |
| `litegen_http_requests_total` | `route`, `method`, `status` | Every request, by the status of its answer, or `hung_up` for a caller who didn't wait for one. An address litegen doesn't have is the route `none`. |
| `litegen_http_request_seconds` | `route`, `method` | A histogram of how long the answer took. |
| `litegen_jobs_active` | `media` | Jobs under way, in the whole deployment. |
| `litegen_jobs_oldest_seconds` | `media` | How old the oldest of them is. litegen gives a job up after two hours. |
| `litegen_webhooks_waiting` | | Webhook deliveries that have yet to arrive, in the whole deployment. |
| `litegen_webhooks_overdue_seconds` | | How long the next attempt at one of them has been overdue. Some seconds are usual. |
| `litegen_requests_in_flight` | | Generations, quotes and conversions this replica is working on. |
| `litegen_requests_in_flight_limit` | | How many it takes at once (`backpressure.max_in_flight`). One more gets a 503 `server_at_capacity`. |
| `litegen_database_connections` | `state` | This replica's connections to the database: `used` or `idle`. |
| `litegen_database_connections_limit` | | How many it opens at the most. |
| `litegen_redis_up` | | Whether Redis answers this replica, 1 or 0. Only where one is set. |
| `litegen_loop_last_round_timestamp_seconds` | `loop` | When each of this replica's loops last finished a round ([scaling.md](scaling.md#statement-and-lock-timeouts)). |
| `litegen_cache_requests_total` | `result` | Lookups in the generation cache: `hit` or `miss`. |
| `litegen_mcp_requests_total` | `surface`, `method` | MCP requests on `/mcp` (`ai`) and `/admin/mcp` (`admin`). |
| `litegen_mcp_tool_calls_total` | `tool`, `surface`, `outcome` | MCP tool calls: `ok` or `error`. |
| `litegen_build_info` | `version`, `commit` | Always 1: which litegen this replica is. |

What a vendor's call came to, when it isn't `ok`:

| `outcome` | What it says |
|---|---|
| `refused_key` | The vendor refused the key, or its account may not use the model (401, 403, or the vendor's own code for it). |
| `no_credit` | The account there can't pay (402, or the vendor's own code: OpenAI says it with a 429). |
| `429` | The vendor takes no more requests on that key for now. |
| `4xx` | It refused this one request: a prompt it won't take, say. Nothing is wrong with the vendor. |
| `5xx`, `no_answer`, `timeout` | It failed, couldn't be reached or broke off, or took too long. |
| `failed` | It took the job and says itself that it came to nothing. |

What waits, what is left alone, the connections and Redis are counted every 15 seconds. The jobs and webhooks are the whole deployment's, so
every replica says the same: take the `max` of them, not the `sum`.

### Rules and a dashboard

[`deploy/monitoring/`](../deploy/monitoring) has the scrape configuration above (`prometheus.yml`), rules that say when to
wake somebody, each with a link to what to do then (`alerts.yml`), and a dashboard for Grafana (`grafana.json`, under **Dashboards → New → Import**).

Without Prometheus, litegen tells you the most urgent of it itself, in Slack, in Discord or wherever a webhook goes: a
vendor that refuses your key, has no credit for it or keeps failing, a store that takes no files. Set an
[alert webhook](management-api.md#alerts).

## Traces

With `OTEL_EXPORTER_OTLP_ENDPOINT` set to an OpenTelemetry collector (`http://localhost:4317`, gRPC), each request is
one trace: the span `request`, with the same fields as in the log and the `status` it ended with, and in it what was done:
reading the images it names, the call to the vendor, storing the result.

- A caller that sends `traceparent` ([W3C Trace Context](https://www.w3.org/TR/trace-context/)) finds the request in
  the caller's own trace. litegen sends the header on to vendors.
- Each names the version it is from (`service.version`), so that with two serving side by side you see which it was. The
  service is `litegen`; `OTEL_SERVICE_NAME` and `OTEL_RESOURCE_ATTRIBUTES` (`deployment.environment=staging`) tell your
  deployments apart.
- The traces don't hang on the log's level: `RUST_LOG=warn` leaves them whole.
- What a balancer and Prometheus ask every few seconds (`/health/live`, `/health/ready` and the metrics) has none.
