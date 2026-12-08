# 内置装置 facts

`fylite/facts/` 仅随仓分发零依赖的内置合成装置（`facts/builtin/`）：

- [generic-d](builtin/generic-d/device.jsonld)：通用 D 形截面合成 tokamak 装置；
- [generic-st](builtin/generic-st/device.jsonld)：通用球形环（low-$A$）合成装置；
- [generic-iter](builtin/generic-iter/device.jsonld)：通用 ITER 尺度合成装置。

其余具体装置与实验设计 facts（`cfedr-15ma`、`cfedr-20ma`、`iter-15ma`、`jt60sa-5p5ma`、`mast-u-st`、`sparc-12t`）统一维护在私有 `fyFACTS` 数据仓并通过 `spdata` facts 包管理（`fy data facts`）与 `--facts` / `FY_FACTS_PATH` / `$SP_FACTS_PATH` 显式挂载，例如：

```bash
fy run <plan> --facts /path/to/fyFACTS/sources
# 或
export FY_FACTS_PATH=/path/to/fyFACTS/sources
```

时序、输运设置、初态和工作流配置归 [`scenario/`](../scenario/README.md)。

> **数据转换边界**：`fyo`／IMAS DD 格式转换与遗留字段迁移由 `spdata` 唯一负责；`fy` 内核通过 `code/device_check` 对 canonical `fyo`／DD v4 硬件结构做原生校验，不提供格式转换脚本或兼容别名回退。
