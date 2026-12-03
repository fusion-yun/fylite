---
title: 快速上手 (Quick Start)
---

# 快速上手

FyLite 内置 3 套零版权障碍的标准合成托卡马克装置（`generic-d`、`generic-st`、`generic-iter`）与 L0 / L1 / L2 三层建模入口，不依赖任何外部实验数据集即可完成环境体检与端到端物理运行。

## 第一步：体检与装置预检

解压 Release 分发包（见 [安装与运行](install.md)）后，将 `./bin/fy`（或全局 `$PATH` 中的 `fy`）指向可执行文件并执行自检与装置预检：

```bash
./bin/fy --nobanner doctor
./bin/fy --nobanner validate --device generic-d --require-circuit --require-magnetics
./bin/fy --nobanner list devices
```

内置合成装置规格：
- **`generic-d`**：常规纵横比 D 形位形（`R0=1.85 m`、`a=0.45 m`、`B0=-2.5 T`，含 14 组 PF 线圈、被动真空室段、磁通环与极向磁探针）。
- **`generic-st`**：紧凑低纵横比球形托卡马克（`R0=0.85 m`、`a=0.55 m`、`B0=-0.8 T`）。
- **`generic-iter`**：大型高场堆级位形（`R0=6.20 m`、`a=2.00 m`、`B0=-5.3 T`）。

## 第二步：L0 零配置首次运行

`fy run` 支持 `0d-design`（0D 工况设计）、`1.5d-evolve`（1.5D 输运演化）与 `reconstruct`（平衡重构）：

```bash
# 0D 脉冲设计（亚秒级完成，写出完整运行记录与 6 个 IMAS IDS 文档）
./bin/fy --nobanner run 0d-design \
  --device generic-d --ip_a 600000 --t_end_s 0.2 \
  --record /tmp/fy-out-0d --quiet

# 查看生成的摘要等离子体电流序列
./bin/fy --nobanner data dump /tmp/fy-out-0d/summary.fyo.jsonld --path global_quantities/ip

# 1.5D 芯部输运 + 电路耦合演化
./bin/fy --nobanner run 1.5d-evolve \
  --device generic-d --ip_a 600000 --t_end_s 0.1 \
  --record /tmp/fy-out-15d --quiet
```

可用 `--dry-run` 在求解前检查解析后的完整输入计划（不写出记录目录、不加载求解器）。

## 第三步：L1 强校验 TOML 配置

L1 配置文件严格要求带 SI 单位后缀的参数名（如 `ip_a`、`te0_ev`、`ne0_m3`、`p_ec_w`、`t_end_s`），在进入求解器前完成静态检查：

```toml
# pulse.toml
mode = "0d-design"
device = "generic-d"

[plasma]
ip_a = 600000.0
te0_ev = 3200.0
ne0_m3 = 5.0e19

[heating]
p_ec_w = 2.0e6

[time]
t_start_s = 0.0
t_end_s = 0.2
dt_s = 0.02
```

```bash
./bin/fy --nobanner validate --plan pulse.toml --json
./bin/fy --nobanner run pulse.toml --record /tmp/fy-out-l1 --quiet
```

## 第四步：Python 3.14 SDK 五行调用

```python
import fylite as fy

print(fy.doctor()["ok"])
v = fy.validate(device="generic-d", require_circuit=True, require_magnetics=True)
res = fy.design_0d("generic-d", ip_a=600_000, t_end_s=0.2)
print(res.run_state, res.ids_names)
print(res.trust_summary())
```

更多 SDK 接口（`evolve_15d`、`run_config`、`assimilate`、`uq` 与持久化 `FyClient`）见 [Python 用法](python.md)。

## 第五步：打开离线统一工作台

从仓库根目录直接启动内置工作台服务（开发/本地体验模式）：

```bash
mkdir -p /tmp/fy-personal
python3.14 tools/eq_delivery.py serve --personal-root /tmp/fy-personal --backend direct --port 8765
```

浏览器访问 `http://127.0.0.1:8765/fylite/`，即可切换 **0D/1.5D 脉冲设计工作台**（`/fylite/pulse/`）、**磁平衡工作台**（`/fylite/eq/workflow.html`）与 **反演/UQ 视图**（`/fylite/dida/`），详见 [离线统一工作台](browser.md)。
