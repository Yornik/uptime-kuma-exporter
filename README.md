<div align="center">

# uptime-kuma-exporter

**Serves the metrics of an Uptime Kuma instance as plain HTTP, so a cluster can scrape them without TLS in the path.**

[![CI](https://github.com/Yornik/uptime-kuma-exporter/actions/workflows/ci.yml/badge.svg)](https://github.com/Yornik/uptime-kuma-exporter/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.88+-orange.svg)](rust-toolchain.toml)

[What you get](#what-you-get) · [Why serve stays out](#why-serve-stays-out) · [Quick start](#quick-start) · [Configuration](#configuration) · [Security model](#security-model)

</div>

## What you get

| Piece | Effect |
| --- | --- |
| One Rust binary | Reads the metrics endpoint of Kuma over the loopback interface. |
| Plain HTTP listener | Serves the metrics verbatim on the address you choose. No TLS, no certificate check. |
| Kuma API key on the host | The key never leaves the host that runs Kuma. A scraper sends no credentials. |
| A health point | `GET /healthz` answers `ok`, so a scheduler can watch the exporter itself. |

## Why serve stays out

Uptime Kuma binds its web interface to the loopback interface. `tailscale serve` publishes that interface behind TLS, and the TLS layer checks the name the client presents. A workload in a Kubernetes cluster presents its own service name, not the tailnet name, so a scrape through serve fails the check.

This exporter moves the metrics away from serve:

```mermaid
flowchart LR
    K[Uptime Kuma\nloopback only] -->|read, key auth| E[exporter\nplain HTTP :9108]
    E -->|tailnet| O[tailscale operator\negress proxy]
    O -->|scrape, no credentials| P[Prometheus]
    P --> G[Grafana]
```

The exporter reads from the loopback interface, where no certificate exists to mismatch. It serves to the tailnet, where the operator egress proxy carries the scrape. The alerting path of Kuma does not use this exporter at all: Kuma sends its own notifications, so the alerts live outside every failure domain of the cluster that this exporter serves.

## Prerequisites

1. Rust 1.85 or newer.
2. An Uptime Kuma instance that runs on the same host.
3. An API key of that instance. Kuma disables basic authentication with the admin account as soon as any API key exists, so the key is the only credential that works.

## Quick start

```sh
cargo build --release
UKE_KUMA_URL=http://127.0.0.1:3001 \
UKE_KUMA_API_KEY=uk1_your_key \
UKE_LISTEN_ADDR=127.0.0.1:9108 \
./target/release/uptime-kuma-exporter
```

Check the two routes:

```sh
curl http://127.0.0.1:9108/healthz   # ok
curl http://127.0.0.1:9108/metrics   # the metrics, verbatim
```

## Configuration

The exporter reads its whole configuration from the environment. It keeps no state on disk.

| Variable | Meaning | Default |
| --- | --- | --- |
| `UKE_KUMA_URL` | The base URL of Kuma. | none, required |
| `UKE_KUMA_API_KEY` | The API key of Kuma. | none, required |
| `UKE_LISTEN_ADDR` | The address this exporter binds. | `127.0.0.1:9108` |

> [!CAUTION]
> The API key can read the monitor list and the metrics of your Kuma instance. If the key leaks, delete it in Kuma under Settings, API Keys, and make a new one. The leak steps: revoke the key, check the monitor history for unknown reads, rotate the key. Do not put the key in a command line of a shared host: pass it through the environment of a service unit.

Bind the listener to the tailnet address of the host when a cluster scrapes it. A listener on the loopback interface works for a scraper on the same host.

## Security model

- The exporter adds no metrics and changes none. It moves the output of Kuma to a second listener.
- The exporter holds the Kuma API key. A scraper sends no credentials, so no secret rides the cluster.
- The listener speaks plain HTTP by design. The tailnet already encrypts the transport, and a certificate check would bring back the exact failure this exporter exists to avoid.
- Anyone who can reach the listener can read the metrics. Restrict reach with the tailnet policy, or bind the loopback interface and keep the scraper on the host.
