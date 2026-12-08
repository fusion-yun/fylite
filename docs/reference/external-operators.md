---
title: 外部物理模块接口规范 (External Operators via `fyo/spo`)
---

# 外部物理模块接口规范 (`fyo/spo`)

`fy run` 支持在自定义 `spo:Workflow`（`@graph`）DAG 中调用外部物理模块，也支持在 `builtin:*` 内置工作流中通过 `--replace-op` 显式替换可插拔计算节点。

外部模块以 **SpO (`spo`) 计算与溯源语义** 和 **FyO (`fyo`) 领域数据集** 作为统一接口规范，不引入私有 IR，从而保证 `workflow.jsonld` 与 `workflow_record.jsonld` 可直接迁移到上层 `FyTok` / `SpHarness` 编排器。

---

## 1. 适用范围与安全边界

- **适用范围**：
  - 自定义 `spo:Workflow` DAG 中的节点调用（在纯引擎 `cli_core`/`cli_static` 下可与内置 `code/spdata_*` 自由混排；在启用 `builtin-kernel`/`diag` 时也可与 `fy_kernel` `code/*`、`code/dida_*` 自由混排，支持 `--param` 扫描与 `--resume-from` 断点续算）。
  - `builtin:*` 多步工作流与独立单步工作流（如 `builtin:eq/solve-and-analyze`、`builtin:eq/solve`、`builtin:pulse/hcd`、`builtin:pulse/edge` 等）中的算子替换。
- **内层紧耦合求解环与适用方式**：
  - `code/universal_pulse`、`code/core_edge`、`code/graph_transport`、`code/scenario_design` 内部黑盒时间步不直接接受 `cli` 子进程回调；需要微秒级 JFNK/Picard 内环耦合时，使用基于 `sp_doc::tree` / `sp_doc::coupling` 的进程内回调与匿名共享内存传输，详见 [零拷贝紧耦合与共享内存交换](tight-coupling.md)。
- **命名与安全边界**：
  - 外部算子必须使用 `ext/<pkg>/<op>` 命名空间，禁止清单声明 `code/*` 或 `dida_*` 来静默劫持内部算子。
  - `workflow.jsonld` 中不允许直接内嵌 shell 命令；可执行命令只能来自用户显式加载的清单（`--plugin <manifest|dir>` 或环境变量 `FYLITE_EXTERNAL_OPS`）。
  - `fy workbench` 本地 HTTP 服务默认禁止执行外部算子并会剥离 `FYLITE_EXTERNAL_OPS`。

---

## 2. 外部算子清单 (`spo:CapabilityDeclaration`)

通过 `--plugin <file|dir>`（可重复）或 `FYLITE_EXTERNAL_OPS=<path1>:<path2>` 加载清单。传入目录时自动扫描 `*.op.jsonld`、`*.op.json`、`*.manifest.jsonld`、`*.manifest.json`。

```json
{
  "@context": {
    "@vocab": "https://fusion-yun.github.io/fyo/latest/",
    "fyo": "https://fusion-yun.github.io/fyo/latest/",
    "spo": "https://fusion-yun.github.io/spo/latest/"
  },
  "@type": "spo:CapabilityDeclaration",
  "capability_id": "ext/demo/solovev_gs",
  "capability_version": "0.1.0",
  "declared_by_code": {
    "@type": "spo:Code",
    "id": "ext/demo/solovev_gs",
    "name": "demo-gs",
    "version": "0.1.0",
    "commit": "abc1234",
    "license": "Apache-2.0"
  },
  "exposed_port": [
    {
      "@type": "spo:PortDefinition",
      "port_name": "equilibrium",
      "port_direction": "input",
      "expects_kind": "fyo:equilibrium",
      "required": true
    },
    {
      "@type": "spo:PortDefinition",
      "port_name": "equilibrium",
      "port_direction": "output",
      "expects_kind": "fyo:equilibrium",
      "required": true
    }
  ],
  "exposed_parameter": [
    {
      "@type": "spo:ParameterDefinition",
      "parameter_name": "nr",
      "value_type": "integer",
      "default_value": "33",
      "has_unit": "1"
    }
  ],
  "execution": {
    "transport": "cli",
    "command": ["python3", "solver.py"],
    "timeout_s": 120,
    "deterministic": true,
    "digest_files": ["solver.py"]
  }
}
```

### 清单字段要点

- `capability_id`：必须符合 `ext/<pkg>/<op>` 格式。
- `exposed_port`：使用 `spo:PortDefinition` 声明输入/输出端口、`expects_kind`（如 `fyo:equilibrium`、`fyo:core_profiles`、`fyo:discharge`）与 `required`。
- `execution`：
  - `transport`：支持 `"cli"`（每步启动一次子进程通过 `plan.jsonld` / `record.jsonld` 交互）或 `"shm-worker"`（常驻子进程 + 匿名 `memfd`/`mmap` 共享内存与 UDS `SCM_RIGHTS` 32 字节帧直传四段 Flat Tree `sp_doc::tree::Buffers`，在同一 `capability_id` 的 `--param` 扫描期间复用同一 worker PID，零临时文件开销，详参 [零拷贝紧耦合与共享内存交换](tight-coupling.md)）。
  - `command`：直接通过 `argv` 执行的命令数组（不经过 shell 解释）；含路径分隔符的 `command[0]` 与 `cwd`、`digest_files` 均相对于清单所在目录解析。
  - `timeout_s`：超时秒数（默认 `120`），超时后终止进程并返回错误。
  - `deterministic` & `digest_files`：`deterministic: true`（默认）时，`fy` 会将清单、`command[0]`（若为本地文件）与 `digest_files` 的 SHA-256 纳入步骤指纹；任意文件修改均会自动使 `--resume-from` 缓存失效并重算。`deterministic: false` 时始终跳过缓存复用。

---

## 3. 运行时线级协议 (`spo:ComputationPlan` / `spo:ComputationRecord`)

`fy` 调用外部模块时会传入如下参数：

```text
<command...> --plan <work_dir>/plan.jsonld --out-dir <work_dir>/out
```

同时注入环境变量：`FY_STEP_ID`、`FY_WORKFLOW_ID`、`FY_OFFLINE`（`0|1`）、`FY_PLAN_PATH`、`FY_OUT_DIR`。

- **输入 (`plan.jsonld`)**：标准 `spo:ComputationPlan`。
  - `parameters`：`spo:ParameterSetting` 列表（已合并清单默认值与工作流 `settings` / CLI 覆盖值）。
  - `inputs`：`spo:PortBinding` 列表。字典/数组文档端口统一落盘至 `<work_dir>/inputs/<port>.fyo.jsonld`，通过 `bound_concretization.storage_uri` 引用；标量输入通过 `bound_to` 传递。
- **输出 (`<out_dir>/record.jsonld`)**：标准 `spo:ComputationRecord`。
  - `run_state`：`"succeeded"` | `"rejected"` | `"failed"`。当为 `"rejected"` 时，`fy` 保留 `comment` 中的拒绝说明并按 `spo:flows_to` 契约阻断下游步骤。
  - `inputs`（`port_direction: "output"`）：支持内联 `bound_to` 或相对 `<out_dir>` 的 `bound_concretization.storage_uri`（严禁 `..` 路径逃逸与绝对路径，支持 JSON-LD / EQDSK / HDF5 等 `sp_data` 可读格式）。
  - `fy` 会对照 `exposed_port` 校验必填输出端口是否存在以及文档 `@type` 是否与 `expects_kind` 一致。

### Python 快速接入 (`fylite.external`)

`python/fylite/external.py` 提供纯标准库辅助接口：

```python
from fylite import external


def solve(plan: external.ExternalPlan) -> dict:
    eq = dict(plan.inputs["equilibrium"])
    nr = int(plan.parameters.get("nr", 33))
    # ... 执行计算并返回端口字典 ...
    return {"equilibrium": eq}


if __name__ == "__main__":
    raise SystemExit(
        external.run_cli(
            solve,
            {"id": "ext/demo/solovev_gs", "name": "demo-gs", "version": "0.1.0"},
        )
    )
```

---

## 4. CLI 用法示例

```bash
# 1. 列出已加载的外部物理模块与 Schema
fy list ops --plugin ./my_plugin --domain external
fy run op ext/demo/solovev_gs --plugin ./my_plugin --template

# 2. 验证与规划（含端口类型兼容性检查）
fy run plan builtin:eq/solve-and-analyze \
  --plugin ./my_plugin \
  --replace-op step_1=ext/demo/solovev_gs

# 3. 在 builtin 多步工作流中替换第 1 步并串联内部 code/equilibrium_analyze
fy run builtin:eq/solve-and-analyze \
  --plugin ./my_plugin \
  --replace-op step_1=ext/demo/solovev_gs \
  --bind step_1.equilibrium=seed:solovev-eq \
  -o /tmp/ext_rec --json

# 4. 断点续算（未改动外部脚本时命中缓存；改动 digest_files 后自动重算）
fy run resume --plugin ./my_plugin --resume-from /tmp/ext_rec --json

# 5. 替换单步 builtin 工作流
fy run builtin:eq/solve \
  --plugin ./my_plugin \
  --replace-op ext/demo/solovev_gs \
  --bind equilibrium=seed:solovev-eq --json
```

---

## 5. 官方示范插件

仓内提供两个零 `fy-kernel` 依赖的 **Python >= 3.14** 官方示范插件（分别演示常驻 `shm-worker` 与进程内 PyO3 零拷贝紧耦合），可直接作为二开模板：参见 [官方外部物理插件示例总览](../../examples/plugins/README.md)。
