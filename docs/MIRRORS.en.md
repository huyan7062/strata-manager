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

## Fetching the source and GitHub acceleration

The two rented pods measured very differently (Box A is the one in the table above), so identify your case before changing anything (December 2026, `curl -w` and `git ls-remote`):

| Target | Box A (quota 8 cores / 35 GiB) | Box B (quota 21 cores / 123 GiB, 3× P40) |
| --- | --- | --- |
| `git ls-remote https://github.com/…` | 0.97 s, worked | 90 s timeout |
| `curl https://github.com/` | 0.77 s | three samples all `Connection timed out`, `connect=0.000` (no TCP) |
| `curl --resolve github.com:443:<candidate IP>` | 0.76 s, no different from system DNS | connect 0.10 s, but only 16 KB in 25 s ≈ 0.65 KiB/s |
| `codeload.github.com` (tarball) | 12.9 MB/s | 12.6 MB/s |
| `api.github.com` | 0.32 s | 0.32 s |
| `objects.githubusercontent.com` | 0.49–0.64 s | 0.60–0.76 s |
| `github.com:22` / `ssh.github.com:443` | handshake 1.8 s / 1.8 s | connect 0.273 s / 0.138 s |
| `https://gh-proxy.org` prefix, shallow clone | 6.5 s, correct tip | 6.6 s, correct tip |
| `https://ghproxy.net` | reachable but slow, 12.48 s | reachable but slow, 13.85 s |
| `https://gitclone.com` | `http=200` (root path) | `http=502` |

Box A was intermittent congestion, where a different IP buys nothing. Box B was **`github.com:443` being rate-limited while `codeload`, `api`, `objects` and SSH stayed healthy on the same host** — clones crawl at a few tens of KiB/s there, and DNS is not the cause.

How to tell, read-only, without touching any configuration:

```bash
python3 -c "import socket;print(sorted({a[4][0] for a in socket.getaddrinfo('github.com',443,proto=socket.IPPROTO_TCP)}))"
curl -sS -m 20 -o /dev/null -w 'sysdns  HTTP=%{http_code} connect=%{time_connect} total=%{time_total}\n' https://github.com/
curl -sS -m 20 -o /dev/null -w 'hostsip HTTP=%{http_code} connect=%{time_connect} total=%{time_total}\n' \
  --resolve github.com:443:CANDIDATE_IP https://github.com/
```

- `sysdns` slow and `hostsip` clearly faster → a DNS-layer problem, where rewriting hosts is meaningful (tools like `fetch-github-hosts` simply write `https://hosts.gitcdn.top/hosts.txt` into `/etc/hosts`).
- Both slow or both timing out (Box B: 0.65 KiB/s even with a pinned IP) → **do not touch hosts**, change the route instead.

 Two routes that need no configuration and delivered the source in seconds on both boxes:

 ```bash
 # 1) third-party prefix proxy: keeps .git, traffic goes through a stranger, so verify HEAD
 git clone --depth 1 -b BRANCH https://gh-proxy.org/https://github.com/OWNER/REPO.git
 git -C REPO rev-parse --short HEAD
 #    run `git -C REPO fetch --unshallow` afterwards if you want the full history

 # 2) tarball: fastest (measured 36 MB / 2.90 s = 12.6 MB/s, 10.5 MB/s on a re-run),
 #    no .git, enough for a one-off build; --strip-components=1 puts Cargo.toml / apps / crates at the top
 curl -fL -sS -o src.tar.gz https://codeload.github.com/OWNER/REPO/tar.gz/refs/heads/BRANCH
 mkdir REPO && tar -xzf src.tar.gz -C REPO --strip-components=1
 ```

 A third route is `ssh.github.com:443` (it connected in 0.138 s on Box B), but it costs more setup than the
 two above: a generated key, a Deploy key entry and a `~/.ssh/config` block. Only pay that if you intend to
 keep pulling over SSH:

 ```bash
 ssh-keygen -t ed25519 -f ~/.ssh/github_deploy -N ''
 cat ~/.ssh/github_deploy.pub      # add it under the repo's Settings → Deploy keys
 cat >> ~/.ssh/config <<'EOF'      # first check `cat ~/.ssh/config` for an existing Host github.com block
 Host github.com
   HostName ssh.github.com
   User git
   Port 443
   IdentityFile ~/.ssh/github_deploy
 EOF
 git clone -b BRANCH git@github.com:OWNER/REPO.git
 ```

If you do use a hosts tool, three things matter:

- Its own installer lives on the same rate-limited GitHub Releases. Skip the client and fetch the source directly (`https://hosts.gitcdn.top/hosts.txt` answered in 0.99 s / 1.27 s on the two boxes).
- The README one-liner `sed -i "/# fetch-github-hosts begin/Q" /etc/hosts && curl … >> /etc/hosts` quits at the `begin` marker, **so everything after it — including entries you added yourself — is dropped**. Run `cp -a /etc/hosts /root/etc-hosts.bak.$(date +%s)` first, then append only the lines you measured as reachable, then flush the resolver (`systemd-resolve --flush-caches` or `resolvectl flush-caches`).
- Wholesale imports have counter-examples: the IP one source pins for `raw.githubusercontent.com` timed out after 25 s on Box A, whose system DNS answered in 0.51 s, while that same IP answered in 0.45 s on Box B, whose system DNS timed out. Measure per domain instead of pasting the whole table.
 - Writing `/etc/hosts` hands the domain-to-IP choice to a third party (TLS still validates the certificate, but the trust surface grows). On intranet or credential-bearing machines prefer the tarball; reach for the prefix proxy or SSH only when you need the git protocol.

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

### Measured download speed (one rented pod, 2×Tesla P40, mainland egress)

Measured with the installer's own downloader (`setup.py`'s `download()`: 32 MiB pieces, resume, per-piece retries), 45-second window per source:

| Source | 16 connections (default) | 4 connections | one stream |
| --- | --- | --- | --- |
| `https://hf-mirror.com` | 46 MB/s | 24 MB/s | 7.3 MB/s |
| `https://www.modelscope.cn` | 47 MB/s | 25 MB/s | 26 MB/s |
| no mirror at all (`https://huggingface.co`) | 0 bytes in 40 s: the connect times out and it only retries | | |

From that box `huggingface.co` itself is unreachable (25 s timeout), while hf-mirror only answers with a 302 and the bytes come from Hugging Face's own `cas-bridge.xethub.hf.co`, which the container can reach. A download stuck at 0% is therefore almost always **a missing mirror setting**, not a disk or quota problem.

Slicing the file into a few `curl` ranges under-reports it badly: each 32 MiB connection spends most of its time in TCP slow start and measures 4–13 MB/s, while the installer asks for four pieces (128 MiB) per request and measures 46 MB/s. Time the installer itself when judging real speed.

- The connection count is `STRATA_DL_CONNECTIONS` (1–32, default 16). The Manager neither overrides it nor clears the environment, so exporting it before starting the background process takes effect; 16 measured about twice 4, so do not tune it downwards.
- ModelScope only covers the official repositories whose revision the installer pins, and only while the file layout matches: measured hits are `ukisai/Swift-1.5-…`, `unsloth/Qwen3.6-35B-A3B-MTP` and `agentionai/…-Gyro`; `ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO`, `…-Coder` and `unsloth/Qwen3.8-Flash-Next-GGUF` miss (the pins hold flat file names, ModelScope stores them under `IQ2_XS/…`), and the installer prints a fallback line before using Hugging Face. **Community entries always go through Hugging Face**: `SC117/…`, `alesha-pro/…` and `orcarouter/…` do not exist on ModelScope (the API and `resolve` both 404; the model page returning 200 is only the front-end fallback).
- ModelScope serves the repository's current files rather than the pinned revision, but the check is the same: `download()` verifies a ModelScope copy against the upstream `REPO_PINS` size + SHA-256. Measured, the nine files of the official GSQ-RCO repository carry exactly the pinned SHA-256 on ModelScope (9/9), so this source does not relax verification — the current version simply equals the pinned one.
- A community file that is byte-for-byte an official shard is not downloaded again: `reuse_official()` in `community_model.rs` looks it up by (size, SHA-256) in the official data folder and **hard-links** it. Measured, all four quantized shard sets of `alesha-pro` match the official GSQ-RCO files — install the official model first and that community entry only adds the control vector and the projector. `SC117` re-quantizes on its own (different sizes and SHA-256s) and has to be downloaded in full.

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
