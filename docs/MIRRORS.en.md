# Mirrors and proxies (rented hosts in China / offline installs)

[Docs index](README.en.md) · [Server guide](SERVER.en.md) · [Download and try](DOWNLOAD.en.md) · [中文](MIRRORS.md)

Preparing the Strata runtime, installing Python packages and downloading models all reach sites outside mainland China, where rented hosts and Kubernetes/Docker containers commonly time out or crawl. This page records the connectivity numbers this project measured, the mirrors that worked, and the environment variables that make the Manager use them.

## Measured connectivity

Measured from an Ubuntu 24.04 headless rental container (Kubernetes pod, mainland-China egress) with `curl -w` and `git ls-remote`. The same box was probed twice, because **reachability of the western hosts drifts over time**:

| Target | Run 1 | Run 2 |
| --- | --- | --- |
| `https://pypi.org/simple` | TCP connect 4.28 s, then the request timed out (`curl rc=28`) | `http=200`, 2.58 s total |
| `https://files.pythonhosted.org` | Connects, but a download never sustains (throughput probe failed) | Connect 1.13 s (`http=404` on the root path) |
| `https://huggingface.co` | Unreachable (`http=000`, `curl rc=28`) | Still timed out (`curl rc=28` at a 12 s cap) |
| `https://mirrors.aliyun.com/pypi/simple/` | Connect 0.124 s | `http=301`, connect 0.040 s |
| `https://pypi.tuna.tsinghua.edu.cn/simple/` | Connect 0.332 s (this run probed `mirrors.tuna.tsinghua.edu.cn`) | `http=302`, connect 0.233 s |
| `https://mirrors.huaweicloud.com/repository/pypi/simple/` | Not probed | `http=200`, connect 0.070 s |
| `https://mirrors.cloud.tencent.com/pypi/simple` | Not probed | `http=200`, connect 0.052 s |
| `https://pypi.mirrors.ustc.edu.cn/simple/` | Not probed | `http=301`, connect 0.109 s |
| `https://hf-mirror.com` | Connect 0.457 s (API probe returned 429, host reachable) | `http=200`, connect 0.217 s |
| `https://github.com` | Connect 0.307 s; `git ls-remote https://github.com/ggml-org/llama.cpp HEAD` succeeded | Flaky: `git fetch` failed with `Failed to connect to github.com port 443 after 133167 ms` |
| `https://rsproxy.cn` | Connect 0.074 s (`http=200`); installed `rustc 1.100.1` / `cargo 1.100.1` through it | Not re-probed |

Every pip index answered within 0.04–0.33 s in both runs; `huggingface.co` never answered. So the default sources are unreliable on such a host and the mirrors are not. Switching needs environment variables, not code changes.

## Python packages (pip)

Most dependency installs the Manager runs pass `--isolated`, so a user's `pip.conf` cannot change a managed install. The cost is that pip then also ignores `PIP_INDEX_URL`, `PIP_PROXY` and config files, which used to leave official PyPI as the only route. The Manager now resolves the index itself and passes `--index-url` / `--proxy` / `--timeout` explicitly, in this order:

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

**Exception:** the Python repair path (`python_repair`) runs pip **without** `--isolated`. It already honours `PIP_INDEX_URL` and `pip.conf`, and `STRATA_*` deliberately does not reach it — forcing an index there would override a config the operator wrote on purpose.

## Proxy

Any one of these works, highest priority first: `STRATA_PROXY`, `https_proxy` / `HTTPS_PROXY`, `http_proxy` / `HTTP_PROXY`, `all_proxy` / `ALL_PROXY`.

- Accepts `127.0.0.1:7897` (`http://` is added for you) or a qualified `http://…` / `socks5://…`.
- `STRATA_PROXY` is resolved by the Manager and passed to pip explicitly (`pip --proxy`). pip only speaks HTTP(S) proxies, so give it `http://…` or a bare `host:port` (that is what `http://` gets prepended to); a `socks5://…` URL only works once `PySocks` is installed in the environment pip runs from, and the Manager never feeds pip `ALL_PROXY` precisely because that variable usually holds one. The Manager's own HTTP downloads use reqwest, which only reads `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`, so export those as well if engine-package downloads must go through the proxy.
- The proxy is used for the Manager's own downloads and pip calls. It is **not injected into the inference service processes**, so local API traffic stays local.

```bash
export STRATA_PROXY=127.0.0.1:7897
```

Inside a container `127.0.0.1` is the container itself: point at the host address (for example `172.17.0.1:7897`), or run Docker with `--network host`.

## Model download source

Model downloads go through the upstream Strata installer, with the source and endpoint passed by the Manager:

- UI: “Models → Download model” offers the source (official / mirror / ModelScope). Choosing “mirror” takes a Hugging Face endpoint such as `https://hf-mirror.com`.
- Environment: export `HF_ENDPOINT=https://hf-mirror.com` on the background process — that is the variable the upstream installer and the model-import Python actually read. `STRATA_HF_MIRROR` (preset name or full URL) is the Manager-side alias echoed in the diagnostics line; it does not change the download endpoint. A setup task started with explicit Advanced options sets `HF_ENDPOINT` (or clears it, for “official”) for that process only.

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
