# Mirrors and proxies (rented hosts in China / offline installs)

[Docs index](README.en.md) · [Server guide](SERVER.en.md) · [Download and try](DOWNLOAD.en.md) · [中文](MIRRORS.md)

Preparing the Strata runtime, installing Python packages and downloading models all reach sites outside mainland China, where rented hosts and Kubernetes/Docker containers commonly time out or crawl. This page records the connectivity numbers this project measured, the mirrors that worked, and the environment variables that make the Manager use them.

## Measured connectivity

Measured from an Ubuntu 24.04 headless rental container (Kubernetes pod, mainland-China egress) with `curl -w` and `git ls-remote`:

| Target | Result |
| --- | --- |
| `https://pypi.org/simple` | TCP connect 4.28 s, then the TLS request timed out (`curl rc=28`) |
| `https://files.pythonhosted.org` | Connects, but a download never sustains (throughput probe failed) |
| `https://huggingface.co` | Unreachable (`http=000`, `curl rc=28`) |
| `https://mirrors.aliyun.com/pypi/simple/` | Connect 0.124 s |
| `https://pypi.tuna.tsinghua.edu.cn/simple/` | Connect 0.332 s |
| `https://hf-mirror.com` | Connect 0.457 s (API probe returned 429, host reachable) |
| `https://github.com` | Connect 0.307 s; `git ls-remote https://github.com/ggml-org/llama.cpp HEAD` succeeded |
| `https://rsproxy.cn` | Connect 0.074 s (`http=200`); installed `rustc 1.100.1` / `cargo 1.100.1` through it |

So the default sources do not work on such a machine and the mirrors do. Switching needs environment variables, not code changes.

## Python packages (pip)

Every dependency install the Manager runs passes `--isolated`, so a user's `pip.conf` cannot change a managed install. The cost is that pip then also ignores `PIP_INDEX_URL`, `PIP_PROXY` and config files, which used to leave official PyPI as the only route. The Manager now resolves the index itself and passes `--index-url` / `--proxy` / `--timeout` explicitly, in this order:

1. `STRATA_PIP_INDEX_URL` — a full index URL (use this for an internal Nexus/Artifactory).
2. `STRATA_PIP_MIRROR` — a preset name or a full URL. An unknown name falls back to the official index instead of being handed to pip.
3. `PIP_INDEX_URL` — the standard pip variable, adopted here precisely because `--isolated` would drop it.
4. Official `https://pypi.org/simple`.

| Preset | Index URL |
| --- | --- |
| `official` | `https://pypi.org/simple` |
| `aliyun` | `https://mirrors.aliyun.com/pypi/simple/` |
| `tuna` | `https://pypi.tuna.tsinghua.edu.cn/simple/` |
| `huawei` | `https://mirrors.huaweicloud.com/repository/pypi/simple/` |
| `tencent` | `https://mirrors.cloud.tencent.com/pypi/simple` |
| `ustc` | `https://pypi.mirrors.ustc.edu.cn/simple/` |

```bash
export STRATA_PIP_MIRROR=aliyun   # on a slow link also:
export STRATA_PIP_TIMEOUT=60      # pip request timeout in seconds (1–600)
```

`aliyun` and `tuna` are the two verified reachable from the test box; the rest are the usual mainland mirrors and are worth checking yourself.

## Proxy

Any one of these works, highest priority first: `STRATA_PROXY`, `https_proxy` / `HTTPS_PROXY`, `http_proxy` / `HTTP_PROXY`, `all_proxy` / `ALL_PROXY`.

- Accepts `127.0.0.1:7897` (`http://` is added for you) or a qualified `http://…` / `socks5://…`.
- `STRATA_PROXY` is resolved by the Manager and passed to pip explicitly (`pip --proxy`). The Manager's own HTTP downloads use reqwest, which only reads `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`, so export those as well if engine-package downloads must go through the proxy.
- The proxy is used for the Manager's own downloads and pip calls. It is **not injected into the inference service processes**, so local API traffic stays local.

```bash
export STRATA_PROXY=127.0.0.1:7897
```

Inside a container `127.0.0.1` is the container itself: point at the host address (for example `172.17.0.1:7897`), or run Docker with `--network host`.

## Model download source

Model downloads go through the upstream Strata installer, with the source and endpoint passed by the Manager:

- UI: “Models → Download model” offers the source (official / mirror / ModelScope). Choosing “mirror” takes a Hugging Face endpoint such as `https://hf-mirror.com`.
- Environment: `STRATA_HF_MIRROR=hf-mirror` (preset name or full URL); an existing `HF_ENDPOINT` is shown verbatim in the diagnostics.

## Pre-download and offline import

When no route works, fetch the weights elsewhere and let the Manager discover them (see [Server guide](SERVER.en.md#pre-downloading-models-and-offline-import)). Importing existing weights does not download them again and does not require the full download budget.

## Confirm what took effect

“Settings → Diagnostics” (`support_diagnostics`) now prints the sources actually in use:

```
Usable cores: 8 (the kernel lists 64; a cgroup quota is in force)
Container memory limit: 35.0 GB (scheduling uses this)
PyPI index: https://mirrors.aliyun.com/pypi/simple/ (proxy http://127.0.0.1:7897)
Hugging Face endpoint: https://hf-mirror.com
```

Attach this text to a bug report to separate a network problem from a configuration problem.

## Extra mirrors when building from source

- Rust toolchain: point `RUSTUP_DIST_SERVER` / `RUSTUP_UPDATE_ROOT` at a domestic mirror (this project installed rustup from `https://rsproxy.cn` on the rental box).
- crates.io: set the source in `~/.cargo/config.toml`. This is the exact block used on the rental box (rsproxy sparse index); the dependency download ran through without a single timeout:
  ```toml
  [source.crates-io]
  replace-with = "rsproxy-sparse"

  [source.rsproxy-sparse]
  registry = "sparse+https://rsproxy.cn/index/"

  [registries.rsproxy]
  index = "https://rsproxy.cn/crates.io-index"

  [net]
  git-fetch-with-cli = true
  ```
- pnpm: `npm config set registry https://registry.npmmirror.com`.
