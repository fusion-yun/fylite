---
title: 数据层参考 (Data Layer Reference · `fy data`)
---

# 数据层参考（`fy data`）

FyLite 的统一数据层由嵌入在 `fy` 中的 **`sp-data`**（当前报告为 `sp-data 0.4.1+3e249618 (API contract v1)`）与内置 **IMAS Data Dictionary `4.1.1`** 生成表（共 82 个 IDS）驱动，为所有前向计算、平衡反演与离线工具提供格式无关的内存数据树与透明审计转换。

## 1. 支持格式与构筑差异

输入与输出均支持按**文件内容**自动嗅探格式（不强依赖文件名后缀，这对无扩展名的 EFIT g-file 如 `g133221.01150` 以及目录形态的 `IMAS HDF5` 尤为重要），显式指定时使用 `--to`。

| 格式 | `--to` 标识 | 典型输入扩展/形式 | 默认构建（`cli,static`） | 极简静态（`cli_static`） |
| :--- | :--- | :--- | :---: | :---: |
| JSON / JSON-LD | `json` | `.json` / `.jsonld` | 读 · 写 | 读 · 写 |
| YAML | — | `.yaml` / `.yml` | 读 | 读 |
| EFIT g-file | `geqdsk` | `.geqdsk` / `.eqdsk` / `g<shot>.<ms>` | 读 · 写 | 读 · 写 |
| EFIT a-file | — | `.aeqdsk` / `.afile` / `a<shot>.<ms>` | 读 | 读 |
| HDF5 | `hdf5` | `.h5` / `.hdf5` | 读 · 写 | ✗ |
| netCDF | `netcdf` | `.nc` / `.nc4` | 读 · 写 | ✗ |
| IMAS HDF5（目录） | `imas-hdf5` | 含 `master.h5` 及 `<ids>.h5` 的目录 | 读 · 写 | ✗ |
| Zarr | `zarr` | `.zarr` | 写（`convert --to zarr`） | ✗ |
| `http://` / `https://` | — | 远程 URL（可带 `#sha256=<hex>` 钉死） | 读（下载缓存后本地读取） | ✗ |
| MDSplus（`mdsip`） | — | 只读节点表达式（仅限 `verb+node+int`） | 读 | 读 |

:::{note}
`cli,static` 默认构建将 HDF5、netCDF 与 zlib 全部静态编入单一 `fy` 可执行文件中，无需目标系统预装 `libhdf5.so` 或 `libnetcdf.so`；而极简模式 `--no-default-features --features cli_static` 则完全剔除所有 C/C++ 库依赖。
:::

## 2. 两种文档布局：`fyo` vs. `imas`

| 特性 | `fyo` 布局（默认） | `imas` 布局（`--layout imas` 或 `--to imas-hdf5`） |
| :--- | :--- | :--- |
| 目标定位 | 语义 JSON-LD / HDF5 / netCDF 文档树 | 供 `imas-python` / `imas-core` 原生读取与校验的 DD 4.1.1 树 |
| `fylite:` 扩展字段 | **完整保留**（如 g-file 限制器、头文件信息、`trust_badge` 等） | **不兼容 DD 字段全部丢弃**，并在 stderr 逐条列出被丢弃路径 |
| g-file 限制器处理 | 随 `equilibrium` 保存在 `fylite:` 扩展下 | 自动映射并提升写入独立 `wall` IDS |
| DD 版本处理 | 透明保留扩展树结构 | 按 DD 4.1.1 定义写出；老版本 DD3 数据需先用外部工具升版至 DD 4.1.1 |

### g-file 读/写约定

- **读入 g-file**：映射到 `equilibrium` IDS（`profiles_1d` 含 `psi`、`f`、`pressure`、`f_df_dpsi`、`dpressure_dpsi`、`q`；`profiles_2d/psi`；边界、磁轴、`ip` 与真空场），**数值原样保留，不做隐式 COCOS 换算**。
- **写出 g-file**（`--to geqdsk`）：由 `equilibrium` 的第 `0` 个时间片导出，要求 `profiles_1d/f` 等一维剖面点数与 `R` 网格点数（`nw`）严格一致；若缺失或长度不匹配，**当场按名拒绝而不重采样**。限制器外形优先从同批输入的 `wall` IDS 读取。

## 3. 子命令规范与路径语法

文档内部路径一律写作 `<ids>[_<occurrence>]/<field>/...`，结构数组无显式索引时按第 `0` 个元素访问（例如 `equilibrium/time_slice/0/profiles_1d/q` 或多副本 `equilibrium_1/...`）。

### `info` 与 `dump`

```bash
fy --nobanner data info shot.h5 --json
fy --nobanner data dump shot.h5 --ids equilibrium --path equilibrium/time_slice/0/global_quantities
fy --nobanner data dump device.jsonld --raw --compact
```

### `convert`（含装置信息补全与严格审计）

```bash
fy data convert <input> <output> [--to FMT] [--layout fyo|imas] [--ids a,b] [options]
```

常用审计与装置补全参数（对应内部 `data_ops` 契约）：
- `--device-data auto|all|none|IDS-list`：导出前补全静态装置描述 IDS（默认 `auto`：`wall` 加 `--required-ids`）。
- `--device <ID>`：显式外部 `facts` 装置标识（严禁从炮号自动猜测）。
- `--shot <N>`、`--measurement-chain <CHAIN>`、`--design <VERSION>`、`--scenario <ID>`：匹配外部配置索引中的装置/通道/设计版本。
- `--required-ids a,b`、`--exclude-device-ids a,b`：显式要求或排除特定装置 IDS。
- `--device-contexts <JSON>`、`--device-report <PATH>`（默认 `OUTPUT.device.json`）：按 `@id` 指定上下文并写出装置补全审计报告。
- `--device-strict`：必需装置描述缺失、冲突或仅含参考数据时直接拒绝产出科学文件。
- `--dry-run`：仅输出确定性补全计划 JSON 而不落盘科学文件或报告。
- `--reference-time <SECONDS>`：显式给出时间依赖几何的参考时间坐标（不捏造时间轴）。

### `merge`、`assemble`、`fetch`、`fingerprint`、`tables`

- **`merge`**：按传入顺序覆盖（加 `--keep` 则保留先传入文档的值）；重复对象数组默认依据 `--merge-key name` 合并（设 `--merge-key none` 按下标合并）。
- **`assemble` / `fetch`**：MDSplus 访问经由只读 `mdsip` 客户端执行；时间选择 `--time` 支持单点（`4.5`）、区间窗（`4:5`，在服务端按原始时基裁窗）与列表（`4,4.5,5`），`--max-points N` 支持等步长抽稀。
- **`fingerprint`**：通过 MDSplus `getnci` 散列相关节点最近写入时间戳（`TIME_INSERTED`），不传输信号配列，可用于高效缓存校验；摘要不绑定服务器主机名或别名。
- **`tables`**：打印内建 IMAS DD 版本行（`DD 4.1.1`）及其全部 82 个 IDS 名称。
