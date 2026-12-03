# 装置与设计 facts

`facts/` 集中保存内置合成托卡马克及公开文献聚变装置的 canonical `fyo` / IMAS DD v4 描述、线圈、第一壁、TF 与参考几何：

- **内置合成装置**（已编入 `fy` 二进制）：
  - [`builtin/generic-d/device.jsonld`](builtin/generic-d/device.jsonld)：常规纵横比 D 形位形参考装置（$R_0 = 1.85\,\mathrm{m}, a = 0.45\,\mathrm{m}, B_0 = -2.5\,\mathrm{T}$）
  - [`builtin/generic-st/device.jsonld`](builtin/generic-st/device.jsonld)：低纵横比球形环参考装置（$R_0 = 0.85\,\mathrm{m}, a = 0.55\,\mathrm{m}, B_0 = -0.8\,\mathrm{T}$）
  - [`builtin/generic-iter/device.jsonld`](builtin/generic-iter/device.jsonld)：大型高场堆级参考装置（$R_0 = 6.20\,\mathrm{m}, a = 2.00\,\mathrm{m}, B_0 = -5.3\,\mathrm{T}$）
- **公开文献装置（IMAS DD v4 / CC-BY-4.0 & 公开文献校准）**：
  - [ITER 15 MA](iter-15ma/provenance.json)
  - [SPARC 12 T](sparc-12t/device.jsonld)（[来源](sparc-12t/provenance.json)）
  - [MAST-U ST](mast-u-st/device.jsonld)（[来源](mast-u-st/provenance.json)）
  - [JT-60SA 5.5 MA](jt60sa-5p5ma/device.jsonld)（[来源](jt60sa-5p5ma/provenance.json)）

外部自有装置目录可通过 `fy ... --facts <dir>` 或 `$FY_FACTS_PATH` 前置加载，格式由嵌入式 `sp-data` 与 `code/device_check` 执行 COCOS 17 与 SI 单位严格预检。
