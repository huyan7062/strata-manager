# Strata Manager Server（无头 Web 面板）

[文档目录](README.md) · [下载与体验](DOWNLOAD.md) · [镜像与代理](MIRRORS.md) · [English](SERVER.en.md)

面向 **Ubuntu Server** 等无图形环境：常驻进程 + 浏览器管理面板，启停本机 Strata 推理服务、查看状态/日志、编辑推理参数。不依赖桌面 AppImage / Xvfb。

## 快速试用

```bash
git clone https://github.com/hongfaqiu/strata-manager.git && cd strata-manager
pnpm -w build
export STRATA_MANAGER_DATA_DIR=/tmp/strata-manager-server-data
export STRATA_MANAGER_WEB_ROOT="$(pwd)/apps/desktop/dist"
export STRATA_MANAGER_BIND=127.0.0.1:8787
cargo run -p strata-manager-server
```

首次启动会在终端打印 **Bearer 令牌**，并写入 `$STRATA_MANAGER_DATA_DIR/server-token`（0600）。打开 `http://127.0.0.1:8787/` 粘贴令牌，或使用 `?token=` 一次。

## 部署前置依赖（装完本体还要装的东西）

上面的“快速试用”只覆盖源码开发路径。**从安装包部署到一台干净的租赁/云主机时，还需要补齐系统依赖**，否则 Manager 本体能起，但准备 Strata 运行环境、装 Python 依赖、下模型会在中途失败。

### 1. 系统包（Ubuntu 22.04 / 24.04，实测环境为 24.04.4）

```bash
apt-get update
apt-get install -y build-essential pkg-config curl git \
  python3 python3-venv python3-pip libssl-dev libdbus-1-dev
```

- `libdbus-1-dev`：**从源码构建时必需**，实测漏装会让 `cargo test -p strata-runtime-core` 在 `libdbus-sys` 的 build script 上失败（`Package dbus-1 was not found in the pkg-config search path`）。凭据存储走系统 keyring（`secret-service`），源码编译需要链接 dbus。

- `build-essential`、`pkg-config`：源码构建与 `rusqlite`（bundled SQLite）编译需要 C 编译器。
- `python3` + `python3-venv`：Manager 为 Strata 建私有 `.venv` 并 `pip install -r requirements.txt`；缺 `venv` 模块时安装直接失败（Ubuntu 的 `python3-venv` 是分开的包）。
- `git`、`curl`：运行时依赖检查与下载都会调用。
- 桌面 AppImage/DEB 还需要 [Tauri 的 Linux 依赖](https://v2.tauri.app/start/prerequisites/)（`libwebkit2gtk-4.1-dev` 等）；Server 面板不需要。
- 只装安装包（AppImage/DEB/Server tarball）时不需要 `libdbus-1-dev`；但要自己 `cargo build` 就必须装，否则会卡在依赖编译阶段。

### 2. 从源码构建时的工具链

需要 Node.js 22.13+、pnpm（版本按根目录 `package.json` 的 `packageManager` 锁定，当前 `pnpm@11.21.0`）、Rust stable。**裸租赁容器里这三样通常一个都没有**，`npm: command not found` 就是缺 Node；不要用 apt 装 Node，Ubuntu 22.04/24.04 源里是 12.x / 18.x，低于 22.13。

```bash
# Rust（本项目在租赁机上实测：rsproxy.cn 建连 0.074 s，装出 rustc 1.100.1）
export RUSTUP_DIST_SERVER=https://rsproxy.cn
export RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup
curl -sSf https://rsproxy.cn/rustup-init.sh | sh -s -- -y --profile minimal
source "$HOME/.cargo/env" && rustc -V

# Node.js：解 npmmirror 上的官方二进制（实测 latest-v22.x 里有 node-v22.20.0-linux-x64.tar.xz）
cd /tmp
ARCH=$(uname -m); case "$ARCH" in x86_64) NA=linux-x64;; aarch64) NA=linux-arm64;; *) echo "架构不支持: $ARCH"; exit 1;; esac
curl -fsSLO "https://registry.npmmirror.com/-/binary/node/latest-v22.x/node-v22.20.0-${NA}.tar.xz"
mkdir -p /usr/local/lib/nodejs
tar -xJf "node-v22.20.0-${NA}.tar.xz" -C /usr/local/lib/nodejs
# 只加 PATH，不覆盖已有链接；确认没有旧 node 残留：ls -l "$(command -v node)" 2>/dev/null
printf 'export PATH="/usr/local/lib/nodejs/node-v22.20.0-%s/bin:$PATH"\n' "$NA" > /etc/profile.d/nodejs.sh
chmod 644 /etc/profile.d/nodejs.sh && source /etc/profile.d/nodejs.sh && node -v

# pnpm（版本对齐 package.json 的 packageManager，否则 corepack 会拦）
npm config set registry https://registry.npmmirror.com
npm install -g pnpm@11.21.0 && pnpm -v

# 备选：Node 自带的 corepack 能自动读 packageManager
# export COREPACK_NPM_REGISTRY=https://registry.npmmirror.com
# corepack enable pnpm && corepack prepare pnpm@11.21.0 --enable && pnpm -v

# Manager 自身的 pip 调用（Manager 用 --isolated 跑 pip，不读 pip.conf）
export STRATA_PIP_MIRROR=aliyun
```

**取代码**这一步最容易卡：同一时刻不同租赁机差别很大——一台实测 `git clone` 直连几秒完成，另一台只有几十 KiB/s 甚至 90 s 超时，而 `codeload.github.com` 一直是 10–12.6 MB/s。判断方法和两条免配置替代通道（前缀代理 / tarball）见 [镜像与代理 → 取代码与 GitHub 加速](MIRRORS.md#取代码与-github-加速)。

### 3. GPU 驱动假设

无头机器上 Manager 不做显示，只读驱动：

- NVIDIA：需要驱动栈与 `/dev/nvidia*` 节点；有 `nvidia-smi` 时按它列卡。若镜像只带驱动库不带 CLI，Manager 会退回读 `/proc/driver/nvidia/gpus` 并只保留本容器真正拥有的卡。
- AMD（Linux）：走 `/sys/class/drm` + `/sys/class/kfd`，同样只统计 `/dev/dri` 里存在的卡。
- 只有 vGPU / 虚拟化直通、没有任何驱动时，面板会显示“未检测到 GPU”，此时只能按 CPU 推理规划。

## 无头租赁机与容器：为什么硬件数字不一样

容器和 cgroup 切片看到的是**宿主机的** `/proc/meminfo` 与 CPU 列表，但进程实际能用的是配额。Manager 现在按配额上报和调度。本项目在一台租赁 Pod（Ubuntu 24.04，Kubernetes）上的实测：

| 项 | 系统报告 | 配额 / 实际可用 |
| --- | --- | --- |
| CPU | `nproc` = 64（Xeon E5-2683 v4） | `/sys/fs/cgroup/cpu.max = 800000 100000` → 8 核 |
| 内存 | `/proc/meminfo` ≈ 251 GiB | `/sys/fs/cgroup/memory.max = 37580963840` → 35 GiB |
| GPU | `/proc/driver/nvidia/gpus` 列出 7 张宿主卡；`/sys/class/drm` 8 个 card（含 ASPEED BMC） | 只有 `/dev/nvidia0` 与 `/dev/dri/card1`，即 1 张 RTX 3070 8 GiB |

因此 `environment_info` 里 `totalMemory` / `availableMemory` 是**配额内**的数字，并额外给出 `memoryQuotaBytes`、`cpuCores`、`cpuVisibleCores`、`container`；显存/内存限制、重启准入检查（`check_restart_ram`）和磁盘规划都用配额值，不会再把 251 GiB 当作可用内存。`nvidia-smi` 探测带 5 秒超时，驱动栈卡死不会挂住面板。诊断文本里会打印“可用核心 / 容器内存配额”，提工单时请带上。

## 无头环境的凭据库（D-Bus / Secret Service）

模型 API Key 等凭据存在系统钥匙环里（`keyring`，Linux 走 D-Bus 上的 `org.freedesktop.secrets`）。裸租赁容器一般既没有 session bus 也没有密钥环服务，这时保存或读取凭据会失败，面板显示：

```text
凭据库读取失败: Platform secure storage failure: DBus error: Unable to autolaunch a dbus-daemon without a $DISPLAY for X11
```

硬件识别不受影响，只有凭据落盘这一步需要它。补上服务即可（以下在同一台租赁 Pod 上实测）：

```bash
apt-get install -y gnome-keyring dbus-x11
# 临时：先给自己一条 session bus，再在其上起密钥环（空口令）
dbus-run-session -- bash -c 'printf "\n" | gnome-keyring-daemon --unlock --components=secrets; exec ./strata-manager-server'
# 长期：把后台进程挂在已有的 session bus 上
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
```

效果对照（同一台机器上 `cargo test -p strata-runtime-core` 的两个模块，格式为「通过 / 失败」）：

| 环境 | `tuning::restart::tests` | `idle_model::tests` |
| --- | --- | --- |
| 无 session bus | 12 / 20 | 0 / 16 |
| 只补 session bus（`dbus-run-session`） | 12 / 20 | 0 / 16 |
| `dbus-run-session` + `gnome-keyring-daemon --unlock` | 24 / 8 | 14 / 2 |

只补总线不装密钥环时，错误会变成 `The name org.freedesktop.secrets was not provided by any .service files`，说明光有总线不够。临时总线上的 gnome-keyring-daemon 偶尔会掉线，个别用例还会看到 `Message recipient disconnected from message bus without replying`；建议在常驻的用户会话里启动密钥环，而不是每次新建一条一次性总线。

## 预下载模型与离线导入

默认流程是选定模型后才开始拉权重，国内机器经常超时。可以先离线准备：

1. 在有网机器上下载（示例用镜像端点）：
   ```bash
   HF_ENDPOINT=https://hf-mirror.com pip install -U "huggingface_hub[cli]"
   hf download <仓库> <文件名>.gguf --local-dir /data/models
   # 或 ModelScope： modelscope download --model <仓库> --local_dir /data/models
   ```
2. 把整个目录放到 Strata 的模型/数据目录下（租赁机建议放数据盘，本项目实测 `/data` 独立挂载 60 G）。
3. 打开「模型 → 我的模型」：已存在的受支持模型会被直接展示，不需要重新下载；检测遗漏时添加 Strata 搜索目录。导入已有模型不要求整套权重的下载空间。
4. Manager 内的下载也能换源：「模型 → 下载模型」的来源选「镜像」并填 `https://hf-mirror.com`，或选 ModelScope；要在进程级别全局生效，导出 `HF_ENDPOINT=https://hf-mirror.com`（上游安装器与模型导入脚本读的就是它）。`STRATA_HF_MIRROR` 是 Manager 侧别名，只在诊断信息那一行回显。

## 镜像与代理

见 [镜像与代理](MIRRORS.md)：pip 索引（`STRATA_PIP_MIRROR` / `STRATA_PIP_INDEX_URL` / `PIP_INDEX_URL`）、超时（`STRATA_PIP_TIMEOUT`）、代理（`STRATA_PROXY`，会显式传给 pip；pip 只认 HTTP(S) 代理）、模型端点（`HF_ENDPOINT` 实际生效，`STRATA_HF_MIRROR` 为 Manager 侧别名）。改动后重启后台进程生效。

## 环境变量

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `STRATA_MANAGER_BIND` | `127.0.0.1:8787` | 监听地址 |
| `STRATA_MANAGER_DATA_DIR` | `~/.local/share/strata-manager-server` | 状态与令牌 |
| `STRATA_MANAGER_WEB_ROOT` | （占位页） | `apps/desktop/dist` |
| `STRATA_MANAGER_TOKEN` | （读文件） | 覆盖 token 文件 |
| `STRATA_PIP_MIRROR` / `STRATA_PIP_INDEX_URL` | 官方 PyPI | Python 依赖索引 |
| `STRATA_PIP_TIMEOUT` | pip 默认（15 s） | pip 单次请求超时秒数，取值 1–600 |
| `STRATA_PROXY` | （无） | pip 调用的代理，显式传给 `pip --proxy`；pip 只认 HTTP(S) 代理。Manager 的 HTTP 下载读标准 `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` |
| `HF_ENDPOINT` | `https://huggingface.co` | 模型下载端点：上游安装器与模型导入脚本读它 |
| `STRATA_HF_MIRROR` | （无） | Manager 侧端点别名（预设名或完整 URL），只在诊断输出里回显，不改变下载端点 |

## API

- `GET /api/v1/health` — 公开
- `POST /api/v1/rpc` — Bearer 鉴权，方法对齐桌面 invoke / `dispatch`
- `WS /api/v1/events` — 状态推送

## 打包

`packaging/systemd/strata-manager-server.service`，`scripts/package-server.sh`。

systemd 里可以直接把镜像写进服务环境：

```ini
[Service]
Environment=STRATA_PIP_MIRROR=aliyun
Environment=HF_ENDPOINT=https://hf-mirror.com
```

## 参数即时 vs 重启

配置页模型启动参数保存后需**重启服务**（徽章「保存后重启生效」）。引擎 `/settings` 即时项经 `strata_request`。
