# 镜像源与代理（国内租赁主机 / 离线部署）

[文档目录](README.md) · [Server 说明](SERVER.md) · [下载与体验](DOWNLOAD.md) · [English](MIRRORS.en.md)

Strata Manager 在准备运行环境、安装 Python 依赖和下载模型时会访问境外站点。国内租赁主机、Kubernetes/Docker 容器经常连不通或极慢。本页列出**已经在本项目实测过的连通性数据**、可用的镜像源，以及要让 Manager 使用它们的环境变量。

## 实测连通性

测量环境：Ubuntu 24.04 无头租赁容器（Kubernetes Pod，中国大陆出口，2026-12 测量），命令为 `curl -w` 与 `git ls-remote`。同一台机器上做了两轮，结论是**境外源的连通性随时间波动**：

| 目标 | 第一轮 | 第二轮 |
| --- | --- | --- |
| `https://pypi.org/simple` | TCP 建连 4.28 s，TLS 请求超时（`curl rc=28`） | `http=200`，总耗时 2.58 s |
| `https://files.pythonhosted.org` | 建连成功，下载无法持续（吞吐探测失败） | 建连 1.13 s（根路径 `http=404`） |
| `https://huggingface.co` | 不可达（`http=000`，`curl rc=28`） | 仍然超时（`curl rc=28`，12 s 上限） |
| `https://mirrors.aliyun.com/pypi/simple/` | 建连 0.124 s | `http=301`，建连 0.040 s |
| `https://pypi.tuna.tsinghua.edu.cn/simple/` | 建连 0.332 s（当轮探测的是 `mirrors.tuna.tsinghua.edu.cn`） | `http=302`，建连 0.233 s |
| `https://mirrors.huaweicloud.com/repository/pypi/simple/` | 未测 | `http=200`，建连 0.070 s |
| `https://mirrors.cloud.tencent.com/pypi/simple` | 未测 | `http=200`，建连 0.052 s |
| `https://pypi.mirrors.ustc.edu.cn/simple/` | 未测 | `http=301`，建连 0.109 s |
| `https://hf-mirror.com` | 建连 0.457 s（API 探测返回 429，站点可达） | `http=200`，建连 0.217 s |
| `https://github.com` | 建连 0.307 s；`git ls-remote https://github.com/ggml-org/llama.cpp HEAD` 成功 | 间歇失败：`git fetch` 报 `Failed to connect to github.com port 443 after 133167 ms` |
| `https://rsproxy.cn` | 建连 0.074 s（`http=200`）；用它装出 `rustc 1.100.1` / `cargo 1.100.1` | 未复测 |

两轮里所有 pip 镜像都在 0.04–0.33 s 内建连，`huggingface.co` 两轮都不通。所以默认源在这类机器上不可靠，镜像源可靠。**换源不需要改代码，只需要设置环境变量。**

## 取代码与 GitHub 加速

两台租赁 Pod 的实测差别很大（机器 A 就是上节那张表里的机器），先判断自己属于哪一种再动手（2026-12，`curl -w` 与 `git ls-remote`）：

| 目标 | 机器 A（配额 8 核 / 35 GiB） | 机器 B（配额 21 核 / 123 GiB，3× P40） |
| --- | --- | --- |
| `git ls-remote https://github.com/…` | 0.97 s 成功 | 90 s 超时 |
| `curl https://github.com/` | 0.77 s | 三次全部 `Connection timed out`，`connect=0.000`（TCP 建不上） |
| `curl --resolve github.com:443:<候选 IP>` | 0.76 s，与系统 DNS 无差别 | 建连 0.10 s，但 25 s 只收到 16 KB ≈ 0.65 KiB/s |
| `codeload.github.com`（tarball） | 12.9 MB/s | 12.6 MB/s |
| `api.github.com` | 0.32 s | 0.32 s |
| `objects.githubusercontent.com` | 0.49–0.64 s | 0.60–0.76 s |
| `github.com:22` / `ssh.github.com:443` | 握手 1.8 s / 1.8 s | 建连 0.273 s / 0.138 s |
| `https://gh-proxy.org` 前缀浅克隆 | 6.5 s 拿到正确 tip | 6.6 s 拿到正确 tip |
| `https://ghproxy.net` | 可达但慢，12.48 s | 可达但慢，13.85 s |
| `https://gitclone.com` | `http=200`（根路径） | `http=502` |

机器 A 属于「间歇拥塞」，换 IP 无意义；机器 B 属于 **`github.com:443` 这一条链路被限速**，而同一台机器上 `codeload`、`api`、`objects`、SSH 全部健康 —— 这种机器的 clone 只有几十 KiB/s，与 DNS 无关。

判断方法（只读，不改任何配置）：

```bash
python3 -c "import socket;print(sorted({a[4][0] for a in socket.getaddrinfo('github.com',443,proto=socket.IPPROTO_TCP)}))"
curl -sS -m 20 -o /dev/null -w 'sysdns  HTTP=%{http_code} connect=%{time_connect} total=%{time_total}\n' https://github.com/
curl -sS -m 20 -o /dev/null -w 'hostsip HTTP=%{http_code} connect=%{time_connect} total=%{time_total}\n' \
  --resolve github.com:443:CANDIDATE_IP https://github.com/
```

- `sysdns` 慢、`hostsip` 明显快 → DNS 层问题，hosts 改写才有意义（`fetch-github-hosts` 这类工具做的事就是把 `https://hosts.gitcdn.top/hosts.txt` 写进 `/etc/hosts`）。
- 两者一样慢或都超时（机器 B 就是这样，钉 IP 后仍 0.65 KiB/s）→ **别改 hosts**，换通道。

 两条免配置的替代通道（两台机器实测都能在几秒内拿到源码）：

 ```bash
 # 1) 第三方前缀代理：免配置、有 .git，代码经第三方，取完核对 HEAD
 git clone --depth 1 -b BRANCH https://gh-proxy.org/https://github.com/OWNER/REPO.git
 git -C REPO rev-parse --short HEAD
 #    要完整历史再补一次：git -C REPO fetch --unshallow

 # 2) tarball：最快（实测 36 MB / 2.90 s = 12.6 MB/s，复测 10.5 MB/s），
 #    但没有 .git，够一次性构建用；--strip-components=1 让顶层直接是 Cargo.toml / apps / crates
 curl -fL -sS -o src.tar.gz https://codeload.github.com/OWNER/REPO/tar.gz/refs/heads/BRANCH
 mkdir REPO && tar -xzf src.tar.gz -C REPO --strip-components=1
 ```

 还有一条可选通道是 `ssh.github.com:443`（机器 B 上建连 0.138 s），它比上面两条麻烦：要生成密钥、
 把公钥加进 Deploy keys、再改 `~/.ssh/config`。只有在你本来就打算长期用 SSH 拉取时才值得：

 ```bash
 ssh-keygen -t ed25519 -f ~/.ssh/github_deploy -N ''
 cat ~/.ssh/github_deploy.pub      # 加到仓库 Settings → Deploy keys
 cat >> ~/.ssh/config <<'EOF'      # 先 cat ~/.ssh/config 确认没有重复的 Host github.com 段
 Host github.com
   HostName ssh.github.com
   User git
   Port 443
   IdentityFile ~/.ssh/github_deploy
 EOF
 git clone -b BRANCH git@github.com:OWNER/REPO.git
 ```

真要用 hosts 工具，注意三件事：

- 它的安装包同样放在被限速的 GitHub Releases 上；不必装客户端，直接取源即可（`https://hosts.gitcdn.top/hosts.txt` 在两台机器上 0.99 s / 1.27 s 可达）。
- README 给的一键命令 `sed -i "/# fetch-github-hosts begin/Q" /etc/hosts && curl … >> /etc/hosts` 会在 `begin` 标记处退出，**`begin` 之后的原有内容（包括你自己加的条目）会被丢掉**。先 `cp -a /etc/hosts /root/etc-hosts.bak.$(date +%s)`，再只追加自己实测通的那几行，然后刷新解析缓存（`systemd-resolve --flush-caches` 或 `resolvectl flush-caches`）。
- 整表导入有反例：某源给 `raw.githubusercontent.com` 钉的 IP 在机器 A 上 25 s 超时，而机器 A 的系统 DNS 只要 0.51 s；同一 IP 在机器 B 上反而 0.45 s 通、机器 B 的系统 DNS 超时。逐域名测，别批量贴。
 - 写 `/etc/hosts` 等于把「域名→IP」的选择权交给第三方源（TLS 仍校验证书，但信任面扩大）。内网机器或存放凭据的机器优先用 tarball；要走 git 协议再考虑前缀代理或 SSH。

## Python 依赖（pip）

Manager 多数安装 Python 依赖的调用都带 `--isolated`，目的是不让用户的 `pip.conf` 影响受管安装。代价是 pip 同时忽略 `PIP_INDEX_URL`、`PIP_PROXY` 和配置文件，所以以前只有官方 PyPI 一条路。现在 Manager 自己按下面的优先级解析，并把 `--index-url` / `--proxy` / `--timeout` 显式写进命令行：

1. `STRATA_PIP_INDEX_URL`：完整的索引 URL（内网 Nexus/Artifactory 用这个）。
2. `STRATA_PIP_MIRROR`：预设名或完整 URL。预设名不认（拼错）时回退官方源，不会把乱串传给 pip。
3. `PIP_INDEX_URL`：标准 pip 变量；因为 `--isolated` 会丢掉它，Manager 这里主动采纳。
4. 官方 `https://pypi.org/simple`。

| 预设名 | 索引 URL |
| --- | --- |
| `official` | `https://pypi.org/simple` |
| `aliyun` | `https://mirrors.aliyun.com/pypi/simple/` |
| `tuna` | `https://pypi.tuna.tsinghua.edu.cn/simple/` |
| `huawei` | `https://mirrors.huaweicloud.com/repository/pypi/simple/` |
| `tencent` | `https://mirrors.cloud.tencent.com/pypi/simple` |
| `ustc` | `https://pypi.mirrors.ustc.edu.cn/simple/` |

```bash
export STRATA_PIP_MIRROR=aliyun   # 慢链路可再加：
export STRATA_PIP_TIMEOUT=60      # pip 单次请求超时秒数（1–600）
```

`aliyun` 与 `tuna` 是上表中实测可达的两家；其余按国内常用列出，请自行确认。

**例外：** Python 修复路径（`python_repair`）跑 pip 时**不带** `--isolated`。它本来就会遵守 `PIP_INDEX_URL` 和 `pip.conf`，`STRATA_*` 也不生效——这是有意的：在那儿强行指定索引会覆盖运维自己写好的配置。

## 代理

设置任一变量即可（优先级从高到低）：`STRATA_PROXY`、`https_proxy` / `HTTPS_PROXY`、`http_proxy` / `HTTP_PROXY`、`all_proxy` / `ALL_PROXY`。

- 写法可以是 `127.0.0.1:7897`（自动补 `http://`），也可以是 `http://…`、`socks5://…`。
- `STRATA_PROXY` 由 Manager 解析后显式传给 pip（`pip --proxy`）。pip 只认 HTTP(S) 代理，所以给它 `http://…` 或裸 `host:port`（会自动补 `http://`）；`socks5://…` 只有在使用该 pip 的环境里装了 `PySocks` 才能用，而 Manager 恰恰因为 `ALL_PROXY` 常是 SOCKS 地址而不把 pip 指向它。Manager 自身的 HTTP 下载用 reqwest，它只认 `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`，要让引擎包下载也走代理，请把这几个标准变量一起设置。
- 代理只作用于 Manager 自身的下载与 pip 调用，**不会注入推理服务进程的环境**，避免把本机 API 流量转出去。

```bash
export STRATA_PROXY=127.0.0.1:7897
```

注意：租赁容器里的 `127.0.0.1` 指容器自身。代理跑在宿主机时要用宿主机地址（例如 `172.17.0.1:7897`），或在 Docker 用 `--network host`。

## 模型下载源

模型下载走上游 Strata 安装器，Manager 传入来源与端点：

- 界面：「模型 → 下载模型」里选择来源（官方 / 镜像 / ModelScope）。选「镜像」时填 Hugging Face 端点，例如 `https://hf-mirror.com`。
- 环境变量：在后台进程上导出 `HF_ENDPOINT=https://hf-mirror.com` —— 上游安装器和模型导入脚本真正读的是这个变量。`STRATA_HF_MIRROR`（预设名或完整 URL）是 Manager 侧的别名，只在诊断信息那一行回显，不会改变下载端点。带「高级选项」显式选项的 setup 任务只在该进程里设置（选「官方」时清空）`HF_ENDPOINT`。

### 实测下载速度（同一台租赁 Pod，2×Tesla P40，境内出口）

用安装器自带的下载器（`setup.py` 的 `download()`，32 MiB 分段、断点续传、分片重试）实测，每个来源跑 45 秒窗口：

| 来源 | 连接数 16（默认） | 连接数 4 | 单流 |
| --- | --- | --- | --- |
| `https://hf-mirror.com` | 46 MB/s | 24 MB/s | 7.3 MB/s |
| `https://www.modelscope.cn` | 47 MB/s | 25 MB/s | 26 MB/s |
| 不设镜像（`https://huggingface.co`） | 40 秒内 0 字节：建连超时，只在重试 | | |

两台机器上 `huggingface.co` 本身不可达（25 秒超时），但 hf-mirror 只是发一个 302，真正的字节来自 Hugging Face 自己的 `cas-bridge.xethub.hf.co`，那个域名在容器里是能连的。所以"下载卡在 0%"几乎都是**没设镜像**，不是磁盘或配额问题。

用 `curl` 手工切几段测速会明显低估：每条 32 MiB 的连接要把 TCP 慢启动跑完，测出来只有 4–13 MB/s，而安装器每请求要 4 段（128 MiB），实测能到 46 MB/s。要判断真实速度，请用安装器本身跑一个窗口。

- 连接数由 `STRATA_DL_CONNECTIONS` 控制（1–32，默认 16）。Manager 不覆写这个变量，也不清空环境，所以在启动后台进程之前 `export` 就会生效；实测 16 比 4 快约一倍，不建议往下调。
- ModelScope 只覆盖上游安装器里 pin 过 revision 的官方仓库，且要求文件路径形态一致：实测 `ukisai/Swift-1.5-…`、`unsloth/Qwen3.6-35B-A3B-MTP`、`agentionai/…-Gyro` 命中；`ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO`、`…-Coder`、`unsloth/Qwen3.8-Flash-Next-GGUF` 不命中（pin 是扁平文件名，ModelScope 按 `IQ2_XS/…` 目录存放），安装器会打印一句回落提示再走 Hugging Face。**社区条目永远走 Hugging Face**：`SC117/…`、`alesha-pro/…`、`orcarouter/…` 在 ModelScope 上都不存在（API 与 `resolve` 都是 404，模型页返回 200 只是前端兜底页）。
- ModelScope 给的是仓库当前版本而不是 pin 的 revision，但校验不变：`download()` 在 ModelScope 分支同样按 `REPO_PINS` 里的上游 size + SHA-256 校验。实测官方 GSQ-RCO 仓库 9 个文件的 ModelScope 自报 SHA-256 与上游 pin **9/9 一致**，所以走这个源并不会放松完整性检查，只是"当前版恰好等于 pin 版"。
- 社区模型里与官方分片字节相同的文件不会重复下载：`community_model.rs` 的 `reuse_official()` 按 (size, SHA-256) 在官方数据目录里找同名文件并**硬链接**。实测 `alesha-pro` 的四个量化分片与官方 GSQ-RCO 完全一致 → 先装官方、再装它，只额外下载控制向量和 projector；`SC117` 是自己重量化的（size/SHA 都不同），必须整份下载。

## 预下载与离线导入

网络实在不通时，先在别的机器上把权重拿过来，再让 Manager 发现（见 [Server 说明](SERVER.md#预下载模型与离线导入)）。导入已有模型不会重新下载权重，也不要求整套权重的下载空间。

## 确认生效

「设置 → 诊断信息」（`support_diagnostics`）现在会打印实际生效的源：

```
可用核心 / Usable cores: 8（内核列出 64 核，cgroup 配额生效）
容器内存配额 / Container memory limit: 35.0 GB（调度按此计算）
Python 源 / PyPI index: https://mirrors.aliyun.com/pypi/simple/（代理 / proxy http://127.0.0.1:7897）
模型源 / Hugging Face endpoint: https://hf-mirror.com
```

提工单时把这段贴出来，可直接判断是网络问题还是配置问题。

## 从源码构建时的额外镜像

- Rust 工具链：`RUSTUP_DIST_SERVER` / `RUSTUP_UPDATE_ROOT` 指向国内镜像（本项目在租赁机上用 `https://rsproxy.cn` 验证过 rustup 与 crates.io 镜像）。
- crates.io：在 `~/.cargo/config.toml` 换源。本项目在租赁机上实测用下面这段（`rsproxy` 稀疏索引），依赖下载全程无超时：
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
- pnpm：`npm config set registry https://registry.npmmirror.com`。
