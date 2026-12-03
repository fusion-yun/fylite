# 离线统一工作台部署说明 (`v0.0.1-alpha.1`)

FyLite 的 Web 工作台面向单机或集群登录节点私有部署，核心特点：

1. **单文件内核宿主**：Release 包内的 `bin/fy` 已静态内置 `fylite_kernel` 与静态数据层库，不依赖外部 `.so`。
2. **纯标准库 HTTP 服务**：[`tools/eq_delivery.py`](../../tools/eq_delivery.py) 仅绑定 `127.0.0.1`，所有前端 JS 与 Plotly 资源均已本地化（`delivery/ui/assets/`）。
3. **启动命令**：

```bash
mkdir -p "$HOME/fylite-cases"
python3.14 tools/eq_delivery.py serve --personal-root "$HOME/fylite-cases" --backend direct --port 8765
```

若工作台部署在远端主机，请通过 SSH 本地端口转发访问：

```bash
ssh -N -L 8765:127.0.0.1:8765 <user>@<host>
# 本机浏览器打开 http://127.0.0.1:8765/fylite/
```
