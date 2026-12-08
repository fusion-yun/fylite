---
title: 数据层参考 (Data Layer Reference · `fy data`)
---

# 数据层参考（`fy data`）

FyLite 的统一数据层与基础文档层由 **`sp-doc`** 与 **`sp-data`**（`sp-data 0.4.1 (API contract v1)`）以及内置 **IMAS Data Dictionary `4.1.1`** 生成表（共 82 个 IDS）驱动，为所有工作流引擎、正反演物理模块与离线工具提供格式无关的内存数据树、`sp_data::cli::App` 命令行框架及透明审计转换。

## 1. 下沉至 `sp-doc` / `sp-data` 的共享基础设施

此前分散在物理核中的领域无关底层原语已统一下沉至 `sp-doc`（保持 `#![forbid(unsafe_code)]`，不增加任何强制外部依赖）：
- **`sp_doc::vocab`**：结构数组（AoS）查找表 `AOS`、`AOS_BY_IDS`、`is_aos_owner`、`is_aos`。
- **`sp_doc::checkpoint`**：无损四段十六进制检查点封装与摘要校验（`FORMAT_V2`、`segments`、`digest`、`content_sha`、`canonical_node_sha256`、`pack` / `unpack`）。
- **`sp_doc::tree`**：四段无指针扁平树（Flat Tree）二进制编解码（`TREE_FORMAT = 1`）。
- **`sp_doc::door` / `sp_doc::dispatch`**：中性 `RawOutcome` / `KernelError` / `Door` trait 与 FYO 文档门协议（`ERR_*`、`Request`、`Outcome`、`Refusal`、`flatten_inputs_with`、`run_doc_with` 等）。
- **`sp_doc::coupling`**（可选 Cargo 特性 `coupling`）：通用矩阵无关耦合求解原语（`residual`、`linalg` 实数 LU、`Graph` 凝聚与收缩、`iteration` 安全 Anderson 加速、`newton`、`jfnk`）。
- **`sp_data::cli::App` & 内置数据算子**：`App::from_spec` + `.before_parse(...)` 为 `fy` 提供命令行解析、横幅调度与环境变量前缀；`spdata_read`、`spdata_convert`、`spdata_merge`、`spdata_write` 作为默认内置数据算子无需 `fyKernel` 即可运行。

## 2. 支持格式与构建档位差异

输入与输出均支持按**文件内容**自动嗅探格式（不强依赖文件名后缀，这对无扩展名的 EFIT g-file 如 `g133221.01150` 以及目录形态的 `IMAS HDF5` 尤为重要），显式指定时输入用 `--from`、输出用 `--format`（按扩展名自动推断时可省略）。

| 格式 | `--format` 标识 | 典型输入扩展/形式 | 默认构建（`cli,static`） | 极简静态（`cli_static`） |
| :--- | :--- | :--- | :---: | :---: |
| JSON / JSON-LD | `json` | `.json` / `.jsonld` | 读 · 写 | 读 · 写 |
| YAML | — | `.yaml` / `.yml` | 读 | 读 |
| EFIT g-file | `geqdsk` | `.geqdsk` / `.eqdsk` / `g<shot>.<ms>` | 读 · 写 | 读 · 写 |
| EFIT a-file | — | `.aeqdsk` / `.afile` / `a<shot>.<ms>` | 读 | 读 |
| HDF5 | `hdf5` | `.h5` / `.hdf5` | 读 · 写 | ✗ |
| netCDF | `netcdf` | `.nc` / `.nc4` | 读 · 写 | ✗ |
| IMAS HDF5（目录） | `imas-hdf5` | 含 `master.h5` 及 `<ids>.h5` 的目录 | 读 · 写 | ✗ |
| Zarr | `zarr` | `.zarr` | 读 · 写（`--from zarr` / `--format zarr`） | ✗ |
| `http://` / `https://` | — | 远程 URL（可带 `#sha256=<hex>` 钉死） | 读（下载缓存后本地读取） | ✗ |
| MDSplus（`mdsip`） | — | 只读节点表达式（仅限 `verb+node+int`） | 读 | 读 |

:::{note}
`cli,static` 默认构建与 `cli_core,static` 将 HDF5、netCDF 与 zlib 全部静态编入单一 `fy` 可执行文件中，无需目标系统预装 `libhdf5.so` 或 `libnetcdf.so`；其中 `cli_core`（完整数据 IO + 通用工作流）与极简模式 `cli_static`（仅纯 Rust 读写 + `mdsip`）**完全不依赖 `fy-kernel` 与 `fy-dida`**。
:::

## 3. 两种文档布局：`fyo` vs. `imas`

| 特性 | `fyo` 布局（默认） | `imas` 布局（`--layout imas` 或 `--format imas-hdf5`） |
| :--- | :--- | :--- |
| 目标定位 | 语义 JSON-LD / HDF5 / netCDF 文档树 | 供 `imas-python` / `imas-core` 原生读取与校验的 DD 4.1.1 树 |
| `fylite:` 扩展字段 | **完整保留**（如 g-file 限制器、头文件信息、`trust_badge` 等） | **不兼容 DD 字段全部丢弃**，并在 stderr 逐条列出被丢弃路径 |
| g-file 限制器处理 | 随 `equilibrium` 保存在 `fylite:` 扩展下 | 自动映射并提升写入独立 `wall` IDS |
| DD 版本处理 | 透明保留扩展树结构 | 按 DD 4.1.1 定义写出；老版本 DD3 数据需先用外部工具升版至 DD 4.1.1 |

### g-file 读/写约定

- **读入 g-file**：映射到 `equilibrium` IDS（`profiles_1d` 含 `psi`、`f`、`pressure`、`f_df_dpsi`、`dpressure_dpsi`、`q`；`profiles_2d/psi`；边界、磁轴、`ip` 与真空场），**数值原样保留，不做隐式 COCOS 换算**。
- **写出 g-file**（`--format geqdsk`）：由 `equilibrium` 的第 `0` 个时间片导出，要求 `profiles_1d/f` 等一维剖面点数与 `R` 网格点数（`nw`）严格一致；若缺失或长度不匹配，**当场按名拒绝而不重采样**。限制器外形优先从同批输入的 `wall` IDS 读取。

## 4. 统一数据工作流与路径语法

文档内部路径一律写作 `<ids>[_<occurrence>]/<field>/...`，结构数组无显式索引时按第 `0` 个元素访问（例如 `equilibrium/time_slice/0/profiles_1d/q` 或多副本 `equilibrium_1/...`）。

### `info` 与只读查询（`--select`）

```bash
fy --nobanner data info shot.h5 --json
fy --nobanner data info shot.h5 --format json --summary
fy --nobanner data shot.h5 --select equilibrium/time_slice/0/global_quantities
fy --nobanner data device.jsonld --raw
```

### 转换、合并、装配与装置补全

```bash
fy data <input>... [-o <output>] [--format FMT] [--layout fyo|imas] [--ids a,b] [options]
```

常用操作与参数（统一由 `sp_data::cli::data` 前端处理）：
- **格式转换 / 输出控制**：`-o <path>`（省略或 `-` 默认 JSON 输出至 stdout）、`--format json|geqdsk|hdf5|netcdf|imas-hdf5|zarr|onetwo`、`--layout fyo|imas`。
- **显式 COCOS 约定转换**：`--from-cocos <N>`（支持 Sauter & Medvedev 2013 全部 16 种标准约定 `1..8, 11..18`）、`--to-cocos <N>`（默认 `17`）与 `--cocos-q-abs`（将无符号 $|q|$ 按目标 COCOS 的 $\operatorname{sgn}(I_p B_0)\sigma_{\rho\theta\phi}$ 恢复符号）。拒绝未声明 `--from-cocos` 的转换请求，并按实测 $\operatorname{sgn}(\psi_{\text{boundary}}-\psi_{\text{axis}})\cdot\operatorname{sgn}(I_p)$ 对 `sigma_bp` 进行 Fail-Closed 一致性核查，同时写入 `spdata:cocos_transform` 审计记录（`--layout imas` 下自动剥离扩展键）。在 `spo:Workflow` 中 `code/spdata_convert` 同样支持 `from_cocos` / `to_cocos` / `cocos_q_abs` 参数。
- **跨装置模板脚手架**：`fy data facts init-device --from <gfile|imas> --name <device> [--from-cocos N] -o <dir|file>` 从平衡或 IMAS 入口提取 COCOS-17 `tf` 与 `wall` 限制器轮廓并生成带显式空占位（绝不伪造线圈或探针几何）的 `fyo:DeviceDescription`；`fy run diag init-request --device <name> --shot <N> --time <S> -o <file>` 生成可直接编辑并通过 `fy validate --observations` 预检的同化/反演请求模板。
- **多源汇总（merge）**：同时传入多个位置参数或 `--input` 源，使用 `--policy error|keep|overwrite` 与 `--merge-key name|none` 控制冲突策略。
- **装配与只读 MDSplus 读取（`--from assembly`）**：`fy data shot.yaml --from assembly --shot N --time T --max-points N -o out.jsonld`；时间选择 `--time` 支持单点（`4.5`）、区间窗（`4:5`，在服务端按原始时基裁窗）与列表（`4,4.5,5`），`--max-points N` 支持等步长抽稀。
- **装置信息补全与严格审计**：`--device-data auto|all|none|IDS-list`、`--device <ID>`、`--shot <N>`、`--measurement-chain <CHAIN>`、`--design <VERSION>`、`--scenario <ID>`、`--required-ids a,b`、`--exclude-device-ids a,b`、`--device-contexts <JSON>`、`--device-report <PATH>`、`--device-strict`、`--dry-try`、`--reference-time <SECONDS>`。

### `fingerprint`、`tables`、`verify-record`、`restore-record`

- **`fingerprint`**：通过 MDSplus `getnci` 散列相关节点最近写入时间戳（`TIME_INSERTED`），不传输信号配列，可用于高效缓存校验；摘要不绑定服务器主机名或别名。
- **`tables`**：打印内建 IMAS DD 版本行（`DD 4.1.1`）及其全部 82 个 IDS 名称（支持 `--json` / `--format json`）。
- **`verify-record` / `restore-record`**：离线校验工作流记录中的本地输入文件 SHA256，或将指定输入恢复到新文件。
