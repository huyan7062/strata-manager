# Strata Manager Server (headless Web panel)

For **Ubuntu Server** and other headless hosts: a resident process plus a browser panel to start/stop the local Strata inference service, view status/logs, and edit inference parameters. No desktop AppImage or Xvfb required. [Documentation index](README.en.md) · [Download](DOWNLOAD.en.md) · [Mirrors and proxies](MIRRORS.en.md) · [简体中文](SERVER.md)

## Quick try

```bash
git clone https://github.com/hongfaqiu/strata-manager.git && cd strata-manager
pnpm -w build
export STRATA_MANAGER_DATA_DIR=/tmp/strata-manager-server-data
export STRATA_MANAGER_WEB_ROOT="$(pwd)/apps/desktop/dist"
export STRATA_MANAGER_BIND=127.0.0.1:8787
cargo run -p strata-manager-server
```

On first start the process prints a **Bearer token** and writes `$STRATA_MANAGER_DATA_DIR/server-token` (mode 0600). Open `http://127.0.0.1:8787/`, paste the token, or use a one-shot `?token=` query.

## Deployment prerequisites (what is still missing after the app itself)

The quick try above only covers the source-tree path. **A clean rented or cloud host still needs system packages**, otherwise the Manager process starts fine but preparing the Strata runtime, installing Python dependencies or downloading models fails halfway.

### 1. System packages (Ubuntu 22.04 / 24.04; measured on 24.04.4)

```bash
apt-get update
apt-get install -y build-essential pkg-config curl git \
  python3 python3-venv python3-pip libssl-dev libdbus-1-dev
```

- `build-essential`, `pkg-config`: a C compiler is needed for source builds and for `rusqlite` (bundled SQLite).
- `libdbus-1-dev`: **required for source builds**. Skipping it makes `cargo test -p strata-runtime-core` fail in the `libdbus-sys` build script (`Package dbus-1 was not found in the pkg-config search path`) — the credential store links the system keyring through `secret-service`.
- `python3` + `python3-venv`: the Manager creates a private `.venv` per Strata runtime and runs `pip install -r requirements.txt`; without the `venv` module that install fails outright (on Ubuntu `python3-venv` is a separate package).
- `git`, `curl`: used by the runtime dependency checks and by every download.
- The desktop AppImage/DEB additionally needs the [Tauri Linux prerequisites](https://v2.tauri.app/start/prerequisites/) (`libwebkit2gtk-4.1-dev`, etc.); the Server panel does not. Installed packages (AppImage/DEB/Server tarball) never need `libdbus-1-dev` — only a `cargo build` does.

### 2. Toolchain for source builds

Node.js 22.13+, pnpm (pinned by `packageManager` in the root `package.json`, currently `pnpm@11.21.0`) and stable Rust. **A bare rental container usually has none of the three**; `npm: command not found` means Node is missing. Do not install Node from apt: Ubuntu 22.04/24.04 ship 12.x / 18.x, below 22.13.

```bash
# Rust (measured on the rented box: rsproxy.cn connected in 0.074 s, installed rustc 1.100.1)
export RUSTUP_DIST_SERVER=https://rsproxy.cn
export RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup
curl -sSf https://rsproxy.cn/rustup-init.sh | sh -s -- -y --profile minimal
source "$HOME/.cargo/env" && rustc -V

# Node.js: unpack the official binary from npmmirror (latest-v22.x carries node-v22.20.0-linux-x64.tar.xz)
cd /tmp
ARCH=$(uname -m); case "$ARCH" in x86_64) NA=linux-x64;; aarch64) NA=linux-arm64;; *) echo "unsupported arch: $ARCH"; exit 1;; esac
curl -fsSLO "https://registry.npmmirror.com/-/binary/node/latest-v22.x/node-v22.20.0-${NA}.tar.xz"
mkdir -p /usr/local/lib/nodejs
tar -xJf "node-v22.20.0-${NA}.tar.xz" -C /usr/local/lib/nodejs
# only extend PATH, never overwrite an existing link; check first: ls -l "$(command -v node)" 2>/dev/null
printf 'export PATH="/usr/local/lib/nodejs/node-v22.20.0-%s/bin:$PATH"\n' "$NA" > /etc/profile.d/nodejs.sh
chmod 644 /etc/profile.d/nodejs.sh && source /etc/profile.d/nodejs.sh && node -v

# pnpm (match packageManager, otherwise corepack complains)
npm config set registry https://registry.npmmirror.com
npm install -g pnpm@11.21.0 && pnpm -v

# Alternative: the corepack bundled with Node reads packageManager for you
# export COREPACK_NPM_REGISTRY=https://registry.npmmirror.com
# corepack enable pnpm && corepack prepare pnpm@11.21.0 --enable && pnpm -v

# the Manager's own pip calls (the Manager runs pip with --isolated, so pip.conf is ignored)
export STRATA_PIP_MIRROR=aliyun
```

**Fetching the source** is where people stall, and the boxes differ: on one a direct `git clone` finished in seconds, on another it managed a few tens of KiB/s or timed out at 90 s, while `codeload.github.com` stayed at 10–12.6 MB/s on both. How to tell which case you have, plus the two configuration-free routes (prefix proxy / tarball), is in [Mirrors and proxies → fetching the source and GitHub acceleration](MIRRORS.en.md#fetching-the-source-and-github-acceleration).

### 3. GPU driver assumptions

The Manager draws nothing on a headless machine; it only reads the driver stack:

- NVIDIA: the driver plus `/dev/nvidia*` nodes are required; when `nvidia-smi` exists, its listing wins. If the image ships driver libraries without the CLI, the Manager falls back to `/proc/driver/nvidia/gpus` and keeps only the cards this container actually owns.
- AMD on Linux: `/sys/class/drm` plus `/sys/class/kfd`, again counting only cards present under `/dev/dri`.
- With only vGPU or virtual passthrough and no driver at all, the panel reports “no GPU detected” and planning is CPU-only.

## Headless rentals and containers: why the hardware numbers differ

A container or cgroup slice sees the **host's** `/proc/meminfo` and CPU list, but the process may only use its quota. The Manager now reports and schedules against the quota. Measured on one rented Kubernetes pod (Ubuntu 24.04):

| Item | Reported by the OS | Quota / actually usable |
| --- | --- | --- |
| CPU | `nproc` = 64 (Xeon E5-2683 v4) | `/sys/fs/cgroup/cpu.max = 800000 100000` → 8 cores |
| Memory | `/proc/meminfo` ≈ 251 GiB | `/sys/fs/cgroup/memory.max = 37580963840` → 35 GiB |
| GPU | `/proc/driver/nvidia/gpus` lists 7 host cards; `/sys/class/drm` lists 8 cards (including an ASPEED BMC) | only `/dev/nvidia0` and `/dev/dri/card1`, i.e. one RTX 3070 with 8 GiB |

So `totalMemory` / `availableMemory` in `environment_info` are the **within-quota** figures, with `memoryQuotaBytes`, `cpuCores`, `cpuVisibleCores` and `container` sent as well; VRAM/RAM limits, the restart admission check (`check_restart_ram`) and disk planning all use the quota, so 251 GiB is never treated as available memory. The `nvidia-smi` probe carries a 5-second timeout, so a wedged driver stack cannot hang the panel. The diagnostics text prints the usable core count and the container memory quota — please include it when reporting an issue.

## The credential store on a headless box (D-Bus / Secret Service)

Model API keys and similar secrets go to the OS keyring (`keyring`; on Linux that means `org.freedesktop.secrets` over D-Bus). A bare rental container usually has neither a session bus nor a secret service, so saving or reading a credential fails and the panel shows:

```text
凭据库读取失败: Platform secure storage failure: DBus error: Unable to autolaunch a dbus-daemon without a $DISPLAY for X11
```

Hardware detection is unaffected — only the credential write needs it. Install the service and it works (measured on the same rented pod):

```bash
apt-get install -y gnome-keyring dbus-x11
# Throwaway session: create a session bus, then start the keyring on it (empty password)
dbus-run-session -- bash -c 'printf "\n" | gnome-keyring-daemon --unlock --components=secrets; exec ./strata-manager-server'
# Permanent: point the background process at an existing session bus
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
```

Measured effect (`cargo test -p strata-runtime-core`, two modules on that box, shown as “passed / failed”):

| Environment | `tuning::restart::tests` | `idle_model::tests` |
| --- | --- | --- |
| No session bus | 12 / 20 | 0 / 16 |
| Session bus only (`dbus-run-session`) | 12 / 20 | 0 / 16 |
| `dbus-run-session` + `gnome-keyring-daemon --unlock` | 24 / 8 | 14 / 2 |

With a bus but no secret service the error changes to `The name org.freedesktop.secrets was not provided by any .service files`, so a bus alone is not enough. A keyring daemon started on a throwaway bus occasionally drops out, and individual cases then report `Message recipient disconnected from message bus without replying`; prefer starting the keyring in a persistent user session rather than creating a one-off bus each time.

## Pre-downloading models and offline import

By default weights are fetched only after a model is chosen, which frequently times out on restricted networks. Prepare them offline instead:

1. Download on a machine with better connectivity (mirror endpoint shown):
   ```bash
   HF_ENDPOINT=https://hf-mirror.com pip install -U "huggingface_hub[cli]"
   hf download <repo> <file>.gguf --local-dir /data/models
   # or ModelScope: modelscope download --model <repo> --local_dir /data/models
   ```
2. Put the whole directory under the Strata model/data directory. On a rented box, use the data disk (measured: `/data` is a separate 60 G mount).
3. Open Models → My models: existing supported models are listed directly with no re-download; add a Strata search directory if one is missed. Importing an existing model does not require space for a full download.
4. Downloads inside the Manager can switch source too: pick “mirror” in Models → Download model and enter `https://hf-mirror.com`, or pick ModelScope. For a process-wide default, export `HF_ENDPOINT=https://hf-mirror.com` — that is the variable the upstream installer and the model-import Python read. `STRATA_HF_MIRROR` is the Manager-side alias, echoed in the diagnostics line only.

## Mirrors and proxies

See [Mirrors and proxies](MIRRORS.en.md): the pip index (`STRATA_PIP_MIRROR` / `STRATA_PIP_INDEX_URL` / `PIP_INDEX_URL`), timeout (`STRATA_PIP_TIMEOUT`), proxy (`STRATA_PROXY`, passed to pip explicitly; pip only speaks HTTP(S) proxies) and model endpoint (`HF_ENDPOINT` is what the downloads follow, `STRATA_HF_MIRROR` is the Manager-side alias). Restart the background process for changes to apply.

## Environment

| Variable | Default | Meaning |
| --- | --- | --- |
| `STRATA_MANAGER_BIND` | `127.0.0.1:8787` | Listen address (loopback by default) |
| `STRATA_MANAGER_DATA_DIR` | `~/.local/share/strata-manager-server` | State + token file |
| `STRATA_MANAGER_WEB_ROOT` | (placeholder page) | Point at `apps/desktop/dist` |
| `STRATA_MANAGER_TOKEN` | (from file) | Override the token file |
| `STRATA_PIP_MIRROR` / `STRATA_PIP_INDEX_URL` | official PyPI | Python dependency index |
| `STRATA_PIP_TIMEOUT` | pip's own (15 s) | Per-request pip timeout in seconds, 1–600 |
| `STRATA_PROXY` | (none) | Proxy for pip calls, passed explicitly as `pip --proxy`; pip only speaks HTTP(S) proxies. The Manager's own downloads read the standard `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` |
| `HF_ENDPOINT` | `https://huggingface.co` | Model download endpoint: the upstream installer and model-import Python read it |
| `STRATA_HF_MIRROR` | (none) | Manager-side endpoint alias (preset name or full URL), echoed in the diagnostics output only; it does not change the download endpoint |

## API

- `GET /api/v1/health` — public
- `POST /api/v1/rpc` — Bearer auth; methods mirror desktop invoke / `RuntimeState::dispatch`
- `WS /api/v1/events` — status push

Desktop-only commands (tray, floating monitor, updater, native dialogs) are rejected with a clear error.

## Packaging

- systemd unit: `packaging/systemd/strata-manager-server.service`
- tarball / `.deb` helper: `scripts/package-server.sh`

The unit can carry the mirror settings directly:

```ini
[Service]
Environment=STRATA_PIP_MIRROR=aliyun
Environment=HF_ENDPOINT=https://hf-mirror.com
```

## Immediate vs restart parameters

Model launch / service config fields saved from the config page apply after a **service restart** (badge: “takes effect after save + restart”). Engine `/settings` live knobs go through `strata_request` and apply immediately when the service is up.
