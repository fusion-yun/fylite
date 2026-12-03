# 场景与算例

`scenario/` 收录 FyLite 的基础场景模板与公开计算预设：

- [含时演化示例说明](evolve/evolve.md)：多通道 1.5D 输运与脉冲演化算例说明（例如 `evolve-default`、`evolve-iter-15ma` 与通用脉冲预设 `iter-15ma-univ`、`jt60sa-5p5ma-univ`、`mast-u-st-univ`、`sparc-12t-univ`）。
- [重构与层析示例说明](reconstruction/reconstruction.md)：含解析弦层析示例 [`reconstruction/tomography-native.jsonld`](reconstruction/tomography-native.jsonld)。
- [装置事实目录](../facts/README.md)：内置合成装置与公开文献装置几何。
- [算例语料目录](catalogue.jsonld) · [JSON-LD 上下文](context.jsonld) · [演化模板](_templates/evolve.jsonld) · [场景目录模板](_templates/lines.jsonld) · [重构模板](_templates/reconstruction.jsonld)

可通过 CLI 直接列出并dry-run检查预设：

```bash
fy --nobanner list scenarios
fy --nobanner list presets
fy --nobanner run 1.5d-evolve --preset iter-15ma-univ --dry-run
```
