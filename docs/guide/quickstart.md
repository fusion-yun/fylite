---
title: 快速上手 (Quick Start)
---

# 快速上手

FyLite 内置 3 套零版权障碍的标准合成托卡马克装置（`generic-d`、`generic-st`、`generic-iter`）与 L0 / L1 / L2 三层建模入口，不依赖任何外部实验数据集即可完成环境体检与端到端物理运行。

## 第一步：体检与装置预检

构建 `fy`（参考 [安装与运行](install.md)）后执行自检与装置检查：

```bash
./target/release/fy --nobanner doctor
./target/release/fy --nobanner validate --device generic-d --require-circuit --require-magnetics
./target/release/fy --nobanner list devices
```

内置合成装置规格：
- **`generic-d`**：常规纵横比 D 形位形（`R0=1.85 m`、`a=0.45 m`、`B0=-2.5 T`，含 14 组 PF 线圈、被动真空室段、磁通环与极向磁探针）。
- **`generic-st`**：紧凑低纵横比球形托卡马克（`R0=0.85 m`、`a=0.55 m`、`B0=-0.8 T`）。
- **`generic-iter`**：大型高场堆级位形（`R0=6.20 m`、`a=2.00 m`、`B0=-5.3 T`）。

## 第二步：L0 零配置首次运行

`fy run` 支持 `0d-design`（0D 工况设计）、`1.5d-evolve`（1.5D 输运演化）与 `reconstruct`（平衡重构）：

```bash
# 0D 脉冲设计（亚秒级完成，写出完整运行记录与 6 个 IMAS IDS 文档）
./target/release/fy --nobanner run 0d-design \
  --device generic-d --ip_a 600000 --t_end_s 0.2 \
  --record /tmp/fy-out-0d --quiet

# 查看生成的摘要等离子体电流序列
./target/release/fy --nobanner data /tmp/fy-out-0d/summary.fyo.jsonld --select summary/global_quantities/ip

# 1.5D 芯部输运 + 电路耦合演化
./target/release/fy --nobanner run 1.5d-evolve \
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
./target/release/fy --nobanner validate --plan pulse.toml --json
./target/release/fy --nobanner run pulse.toml --record /tmp/fy-out-l1 --quiet
```

## 第四步：Python 3.14 SDK 五行调用

```python
import fylite as fy

print(fy.doctor()["ok"])
v = fy.validate(device="generic-d", require_circuit=True, require_magnetics=True)
res = fy.run("0d-design", device="generic-d", ip_a=600_000, t_end_s=0.2)
print(res.run_state, res.ids_names)
print(res.trust_summary())
```

更多 SDK 接口（`run("1.5d-evolve", ...)`、`run("pulse.toml")`、`run("diag/uq", ...)` 与持久化 `FyClient`）见 [Python 用法](python.md)。

## 第五步：在 SpWorkbench 使用 FyLite 节点库

按[节点库集成指南](browser.md)构建带 `serve` 特性的 `fy`（默认特性已包含），并启动独立的 SpWorkbench 前端。打开终端给出的前端地址，在 **FyLite 工作流** 中查看算子、加载模板和打开运行产物。
