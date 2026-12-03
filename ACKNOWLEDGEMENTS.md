---
title: 致谢与第三方许可声明 (Acknowledgements)
---

# 致谢与第三方许可声明

FyLite 是 `fyo` / IMAS DD v4 语义契约的一个独立轻量实现，覆盖托卡马克 0D 设计、1.5D 输运演化、磁平衡重构与综合诊断同化（DIDA）。

开源部分（`python/`、`delivery/`、`docs/`、`tools/`、`scenario/` 与公开 `facts/`）依据 **Apache License 2.0**（[`LICENSE`](LICENSE)）发布；预编译二进制核心依据 **PolyForm Noncommercial License 1.0.0**（[`LICENSE-BINARY`](LICENSE-BINARY)）分发。

## 合作与方法学来源

- **集成建模讨论组（ASIPP）**：孙有文、任启龙、简祥、夏天阳、于治、刘晓娟、胡也民、肖小涛等。
- **孙有文**——软 X 射线层析相机几何参数化与 Fourier–Bessel / 加权伪逆方法骨架。

## 移植与集成的开源上游模块

| 上游 | 作者 / 机构 | 许可 | 说明 |
| :--- | :--- | :--- | :--- |
| **GACODE — GEO / NEO / TGLF / TGYRO / NCLASS** | J. Candy、E. Belli、G. M. Staebler、W. A. Houlberg 等（General Atomics） | Apache-2.0 | 磁面几何、解析新经典/自举电流与回旋朗道流体闭合参考移植 |
| **VEQ / VEQPy** | Zhang 等，arXiv:2606.11821（`github.com/FusionAlpha/veqpy`） | BSD-3-Clause | 固定边界 MXH–Chebyshev 参数化离散参考 |
| **FyTok** | 中国科学院等离子体物理研究所（ASIPP） | Apache-2.0 | IMAS DD v4 / `fyo` 通道声明与 1.5D 输运参考对齐 |

## 静态发行二进制内嵌第三方软件

`v0.0.1-alpha.1` 单文件静态可执行程序 `bin/fy`（特性 `cli,static,kernel`）及 Release 压缩包内的 `licenses/` 目录包含以下第三方开源组件，各自保留其原始许可与版权声明：

- **HDF5**（HDF Group，BSD 风格许可，`licenses/HDF5-LICENSE.txt`）
- **NetCDF**（UCAR/Unidata，BSD 风格许可，`licenses/netCDF-COPYRIGHT.txt`）
- **zlib**（Jean-loup Gailly & Mark Adler，`licenses/zlib-LICENSE.txt`）
- **Blosc / LZ4 / Snappy / Zstd**（静态压缩过滤器，`licenses/{Blosc,LZ4,Snappy,Zstd}-LICENSE.txt`）
- **GCC Runtime**（GCC 运行时例外，`licenses/GCC-runtime-COPYRIGHT.txt`）
- **Plotly.js（`plotly-basic.min.js`）**：本地静态打包于 `delivery/ui/assets/vendor/`（MIT）

## 公开参考装置与物理学文献

- **公开装置数据**：`generic-d` / `generic-st` / `generic-iter`（内置合成装置）、ITER 15 MA（Zenodo 17062700, CC-BY 4.0 / OpenFUSIONToolkit LGPL-3.0）、SPARC 12 T（J. Plasma Phys. 86, CC-BY 4.0）、MAST-U（Nucl. Fusion 59, CC-BY 4.0）、JT-60SA 5.5 MA（Nucl. Fusion 59 / PPCF 62 / CEA IRFM）、FUSE 装置参数集（ProjectTorreyPines，Apache-2.0）。
- **基础物理与数值文献**：
  - Grad–Shafranov 平衡与自由边界数值求解：Grad & Rubin (1958)、Shafranov (1966)、L. L. Lao et al. (*Nucl. Fusion* **25** 1985)、R. W. Hockney (*J. ACM* **12** 1965)、S. C. Jardin (*Computational Methods in Plasma Physics*, 2010)、J. Wesson (*Tokamaks*, 4th ed.)。
  - 新经典与输运模型：O. Sauter et al. (*Phys. Plasmas* **6** 1999)、A. Redl et al. (*Phys. Plasmas* **28** 2021)、Chang & Hinton (*Phys. Fluids* **25** 1982)、G. M. Staebler et al. (*Phys. Plasmas* **14** 2007)、E. A. Belli & J. Candy (*PPCF* **50** 2008)。
  - 0D 标度律、聚变反应率、辐射与波加热：ITER Physics Basis (*Nucl. Fusion* **39** 1999)、Bosch & Hale (*Nucl. Fusion* **32** 1992)、Martin et al. (*J. Phys. Conf. Ser.* **123** 2008)、T. Pütterich et al. (*Nucl. Fusion* **59** 2019 / Open-ADAS)、R. K. Janev et al. (*Nucl. Fusion* **29** 1989)、T. H. Stix (*Plasma Phys.* 1972 / *Waves in Plasmas* 1992)、M. Bornatici et al. (*Nucl. Fusion* **23** 1983)、N. B. Marushchenko et al. (*Comput. Phys. Commun.* **185** 2014)、H.-S. Xie et al. (*Comput. Phys. Commun.* **276** 2022, BORAY BSD-3-Clause)。

具法律效力的完整条款全文见根目录 [`LICENSE`](LICENSE) 与 [`LICENSE-BINARY`](LICENSE-BINARY)。
