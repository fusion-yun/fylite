---
title: 离线统一工作台 (Offline Unified Workbench)
---

# 离线统一工作台

FyLite 为单机、集群登录节点及内网工作站提供完全离线化的 **统一 HTTP 工作台**（位于 [`delivery/`](../../delivery/)），由纯 Python 标准库宿主 [`tools/eq_delivery.py`](../../tools/eq_delivery.py) 驱动后台原生 `fy` 可执行文件，前端依赖本地 vendored 资源（含 `delivery/ui/assets/vendor/` 下的离线绘图库），零公网与 CDN 依赖。

## 1. 四条统一工作区路由

统一门户入口为 [`delivery/portal/index.html`](../../delivery/portal/index.html)，提供四条功能路由：

| 路由 | 页面文件 | 主要用途 |
| :--- | :--- | :--- |
| `/fylite/` | [`delivery/portal/index.html`](../../delivery/portal/index.html) | 统一门户导航，集中跳转脉冲设计、磁平衡工作流与诊断同化页面 |
| `/fylite/pulse/` | [`delivery/pulse.html`](../../delivery/pulse.html) | 0D 设计与 1.5D 演化工作台：交互调节 `[plasma]` / `[heating]` / `[fidelity]` 参数，查看标量与 `fylite:trust_badge` |
| `/fylite/eq/` 与 `/fylite/eq/workflow.html` | [`delivery/index.html`](../../delivery/index.html)、[`delivery/workflow.html`](../../delivery/workflow.html) | 磁平衡与计算工作流台：内置 `EQ-B0-SOLOVEV` 固定边界算例与参数计算视图 |
| `/fylite/dida/` | [`delivery/dida_workbench.html`](../../delivery/dida_workbench.html) | 综合诊断同化（DIDA）工作台：消费 `fydida.door_record/1` 记录，查看 2D 等值面、观测残差与 UQ 后验不确定度带 |

## 2. 启动离线工作台服务

在 Release 解压目录或本仓库根目录准备好个人工作区目录后，使用纯 Python 3.14 标准库宿主启动单用户回环服务：

### 第一步：以单用户回环服务启动工作台

```bash
python3.14 tools/eq_delivery.py serve \
  --personal-root ~/fylite-personal-runs \
  --port 8765 \
  --backend direct
```

- `--personal-root`（必需）：指定当前 Unix 用户独享的运行记录工作区目录。
- `--backend`：支持 `direct`（本机直跑）与 `slurm`（按集群作业环境调度）。
- `--port`：监听端口，服务端默认仅绑定回环地址 `127.0.0.1`。

### 第二步：通过 SSH 隧道在本地浏览器访问

```bash
ssh -N -L 8765:127.0.0.1:8765 <user>@<remote-host>
```

保持隧道开启，随后在本地桌面浏览器打开：

```text
http://127.0.0.1:8765/fylite/
```

:::{warning}
**安全部署约束**：工作台服务设计为**单 Unix 用户本机回环运行**，不内置外部认证网关。切勿把未鉴权的端口直接暴露至公共网卡；远程访问请统一经由 SSH 端口转发或受控反向代理（更多部署细节见 [`delivery/docs/DEPLOY.md`](../../delivery/docs/DEPLOY.md)）。
:::
