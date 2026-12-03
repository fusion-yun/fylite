# 安全问题的报告方式 · Reporting a security issue

**请不要**把安全问题写成公开 issue。

Please do **not** open a public issue for a security problem.

发邮件给维护者（见 [`ACKNOWLEDGEMENTS.md`](ACKNOWLEDGEMENTS.md)），标题带
`[fylite security]`。请附上：制品名、输出版本号（`fy --version`）、内核构建 sha256，
以及能让人复现的最小输入。

Email the maintainers listed in [`ACKNOWLEDGEMENTS.md`](ACKNOWLEDGEMENTS.md) with
`[fylite security]` in the subject. Include the artifact name, `fy --version`
output, binary `sha256`, and a minimal reproducing input.

★**报告里不要附未经脱敏的实验数据。** 复现用的输入请尽量使用内置合成装置（`generic-d`、
`generic-st`、`generic-iter`）或 `scenario/` 中的公开参考算例。真实装置细节、
未公开坐标或内网主机名都不必寄给我们。

★**Do not attach unrestricted experimental data to a report.** Reproduce with the
built-in synthetic devices (`generic-d`, `generic-st`, `generic-iter`) or a
synthetic case under `scenario/`. Private device geometry, restricted shot data
and internal hostnames should not be sent.

## 范围 · Scope

| 制品 Artifact | 网络 Network | 文件 Files |
| :--- | :--- | :--- |
| 原生静态二进制 `fy`（含内置内核、`fy data` 与 `fy diag`） | 仅在显式请求（`--mdsip HOST:PORT`、平台配置或远程 HTTPS 输入）时建立只读外连；`--offline` / `$FYLITE_OFFLINE=1` 禁止所有套接字 | 仅读写调用方点名的输入与 `-o/--record` 运行目录 |
| Python 3.14 SDK（`python/fylite/`） | 通过无横幅子进程或回环 stdio 桥驱动 `fy` | 仅操作显式传入路径与记录目录 |
| 离线统一工作台（`delivery/` + `tools/eq_delivery.py`） | 默认仅绑定回环地址 `127.0.0.1`（单 Unix 用户，经 SSH 隧道访问）；严禁无鉴权直接监听公网网卡 | 伺服静态离线资产并读写用户显式指定的 `--personal-root` |

因此这里的「安全问题」主要包括：**内存安全与未定义行为**、**恶意输入或损坏数据下的崩溃或挂死**、**文件/格式解析边界越界**，以及下面提到的工作台与文档信任边界。

Security issues here therefore cover **memory safety and undefined behavior**,
**denial of service on malformed inputs**, **parser boundary violations**, and the
document trust boundary below.

## 文档是数据，不是标记 · A document is data, never markup

工作台与命令工具打开用户或算例提供的 JSON / JSON-LD / YAML / TOML 文档时：
**文档中的任何描述字段都应以纯文本渲染，不得作为 HTML 标记解释。**

When the workbench or tooling opens user-supplied JSON / JSON-LD / YAML / TOML
documents: **every document field must land as plain text, never interpreted as
HTML markup.**

## 已发布制品里的信息 · What published artifacts may carry

已发布文件与构建二进制**不得**携带运营方内网地址、非公开实验数据和构建机本地绝对路径
（构建需配置 `--remap-path-prefix`；占位域名统一用 RFC 2606 保留名）。如果在任何公开仓库
文件或 GitHub Release 压缩包中发现此类残留字符串，请按安全问题报告给我们。

Published files and release binaries must carry **no** operator-internal
addresses, restricted experimental datasets or builder workstation paths. If
you find any such string in a published repository file or Release archive,
please report it as a security issue.

## 支持范围 · Supported versions

当前发布处于 **alpha** 阶段（`v0.0.1-alpha.1`），只针对**最新发布版本**提供安全修复；
公开分发对象为 Linux x86-64 静态二进制、`python/` SDK 与 `delivery/` 离线工作台。

The current series is **alpha** (`v0.0.1-alpha.1`). Security fixes target the
**latest** release only; supported release targets are Linux x86-64 static
binaries, the Python 3.14 SDK, and the `delivery/` offline workbench.

## 处置 · What happens next

收到报告后一周内回复确认。确认成立的问题将在下一发行版本修复并在 Release Notes 中致谢
（除非报告方要求匿名）。

You will receive an acknowledgement within a week. Confirmed issues are fixed
in the next release and credited in its release notes unless anonymity is
requested.
