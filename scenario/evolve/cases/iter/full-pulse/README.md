# ITER 15 MA 全时序放电算例（PR26414 程序）

两条可由本目录直接重跑的整炮：1.5 s／0.5 MA 限制器种子 → 15 MA 燃烧平顶 → 683 s／3.7 MA 降流终点。
对照对象为 PR26414 的图与正文读数（`tools/eq_layer/compare_pr26414.py` 的 22 项，容差在该脚本内）。
两条算例共用：谱法芯部固定边界解 + 外部自由边界解（`facts/iter-15ma` 线圈，带额定值限幅）、
单元中心输运网格、氦灰自洽（τ*_He = 5 τ_E）、锯齿。

| 算例 | 模型 | 脚本 | 起始态 | 程序 |
| :--- | :--- | :--- | :--- | :--- |
| 快速（0D） | 0D 热与粒子（定标律约束剖面），解析加热沉积 | `run-fast.sh` | `start-fast/` | `waveform_iter15_start_fast.json` |
| 正常（1.5D） | 1.5D 热与粒子（Bohm／gyro-Bohm），束沉积、EC 射线追踪、转动、分种类粒子 | `run-normal.sh` | `start-normal/` | `waveform_iter15_start.json` |

## 运行

在仓库根目录：

```bash
# 内核动态库（直接 cargo build 不产出 .so）
cargo rustc --release --locked -p fylite_static --lib --crate-type cdylib
# 整炮；输出目录必须是新目录
bash scenario/evolve/cases/iter/full-pulse/run-fast.sh   output/<新目录>
bash scenario/evolve/cases/iter/full-pulse/run-normal.sh output/<新目录>
# 对照表与可选 MP4 导出
python3 tools/eq_layer/compare_pr26414.py --run output/<目录> --out output/<目录>/compare.md
node tools/eq_layer/record_mp4.mjs output/<目录>/pulse.html output/<目录>/pulse.mp4
```

Fast 与 Normal 默认调用 `animate_pulse.py`，用本次实际读取的波形和相应布局生成 `output/<目录>/pulse.html`。
动画取自已接受窗口。只运行求解时，在运行脚本末尾加 `--no-animation`。

比较不同窗长时，可以在两条入口末尾传入相同的外场更新时刻，例如
`--external-solve-at 1.564 --external-solve-at 1.625`。初始化后按这些时刻分窗并更新外场，
两次更新之间保持上一次的外场。时刻以秒计，须递增。指定时刻表后，以时刻表替代 `--external-skip` 的更新规则，
续算时需沿用同一时刻表。
Fast 可以重复传入 `--limiter-shape-at <秒>`，在列出的窗首刷新限制器阶段的规定剖面。
该时刻表用于比较不同窗长。波形中的相位切换和明确规定逐窗保持的剖面仍按波形执行。

传入 `--prescribed-gas-rate <原子每秒>` 可用内核的中性气体源替代线密度燃料反馈。
规定充气通过同一候选的几何和初态计算电离与荷交换。原生功率账逐子步记录电子电离功率和离子净交换功率。

`summary.json` 中的 `reached` 是最后接受的时刻。`COMPLETED` 表示达到请求终点，`STOPPED` 表示程序电流归零而停止，`REFUSED` 表示候选窗口被拒绝并返回退出码 1。拒绝详情保存在 `termination`。

Normal 可加 `--rotation-time-atol <值>`，将随束力矩推进的角动量纳入内核的时间误差估计。
该值是每格的绝对误差尺度，单位为 kg·m²/s。此模式采用后向 Euler 的粗步与细步比较，
每窗把上一个接受态的逐格角动量交给新几何，适用于材料格标签保持一致的推进与续跑。

直接调用 `code/evolve` 的格心计划可用 `beam=1` 和 `beam_substeps=1`。
计划绑定 NBI 单元、同一候选几何的二维磁通图和格面 ψₙ。每个子步用自己的起始剖面重新求束沉积，
共同时间误差检查比较沉积和同位素出生率的区间平均剖面。核素库存计划用 `beam_fuel=1` 将束注入的
D、T 分别记入各自账本。其他种类的束可用 `beam_fuel=0` 计算热源、电流和力矩。
同一格心入口可用 `ec_ray_substeps=1`、`deposit=1` 和 `inputs/ec_launchers` 重算 EC 射线。
`current_drive=1` 同时开启 ECCD。可选的 `ec_broaden_rho` 在壳层上按功率体积权和电流面积权展宽，
然后将源映射到输运格。NBI 和 EC 可以共同推进，区间平均 EC 源参与共同时间误差检查。

Normal 可加 `--native-heating-substeps --rotation-time-atol 0.001` 试运行原生束和 EC。`0.001` 是
试跑使用的逐格角动量绝对误差尺度，单位 kg·m²/s。驱动提供波形窗两端的功率，
内核用线性波形在实际子步内的平均功率推进沉积。束的热源、电流、力矩、快压和核素出生率共用这一功率因子。
波形中的 NBI、ECRH 和 ICRF 分别保留各自的功率。ICRF 使用处方离子热源剖面，内核按实际子步积分其输入功率。
驱动为每次候选绑定其谱平衡磁通图。
沉积壳层的体积和半径取自候选谱格，束和射线路径使用同一候选的磁通图。
接受记录包含束和射线的子步计数，以及区间平均吸收功率与驱动电流。
原生加热模式默认用相邻接受态外推 EC 所需的中点电子温度和密度。每窗首子步及相位切换或锯齿后的
首子步使用起始剖面。可用 `--set ec_midpoint_profiles=0` 在各子步均使用起始剖面。

Normal 可用 `--native-ec-substeps --conserve-nbi-heat --nbi-initial-stock empty` 联合推进原生 EC 与
动态 NBI 快能库存。EC 按候选子步重算射线，NBI 的窗平均双温热化及带符号束驱流作为非 EC 源表交入。
快束库存和快压在接受外窗上交接。直接调用原生入口时，`ec_add_to_source_tables=1` 声明
`core_sources` 中的表排除 EC，EC 由射线入口单独拥有。

Normal 的 `--saw-shear` 在每个原生子步按该步的 (q=1) 剪切判断是否允许崩塌。粗细层须得到相同的末态门控和崩塌次数，携带的锯齿计时也参与时间误差检查。

`KERNEL=<路径>` 可指定别的动态库。两条算例不要同时跑。墙钟（4 核）：快速约 1.1 h，正常约 2.6 h。

## 参考结果

`reference/fast/`、`reference/normal/` 保存参考运行的对照表与运行摘要。

| 量 | PR26414 | 快速（`iter-fast8`） | 正常（`iter-full29`） |
| :--- | :--- | :--- | :--- |
| 22 项对照通过数 | — | 10 | 16 |
| 时间窗数／拒解 | — | 246／0 | 338／0 |
| Q 过 10 的时刻 [s] | 95.2 ± 2 | 120 | 94.3 |
| 95 s 处 W_th [MJ] | 350 ± 20 | 283 | 344 |
| 300 s 处 W_th [MJ] | 350 ± 20 | 334 | 349 |
| 300 s 处 Q | 10 ± 1 | 10.0 | 10.2 |
| 300 s 处 P_fus [MW] | — | 537 | 545 |
| 平顶 He／n_e | — | 2.7 % | 2.8 % |
| 616 s 处 W_th [MJ] | 30 ± 15 | 65.5 | 49.4 |
| 683 s 处 I_p [MA] | 3.7 ± 0.4 | 3.70 | 3.70 |

未达标项：快速模式 12 项（l_i、进燃烧时刻与 95 s 各量、616 s 处 W_th）；正常模式 6 项
（q_min 于 30／40／95 s、72 s 处 ⟨T_e⟩、95 s 处 H98、616 s 处 W_th）。逐项见各自的 `compare.md`。

## 复现状态

- 快速：2026-11-16 用 `run-fast.sh` 与当前源码构建的内核重跑（246 窗，墙钟 70 min，期间机器另有负载），
  与参考运行 `iter-fast8` 逐窗比较 W_th、P_fus、l_i、q0、芯部 I_p 的最大相对差为 0，对照表逐字相同。
- 正常：参考运行 `iter-full29` 用的是 2026-11-14 构建的内核。2026-11-16 用 `run-normal.sh` 与当前源码构建的内核重跑
  （338 窗，墙钟 154 min），与参考运行逐窗比较同样五个量的最大相对差为 0，对照表逐字相同。
- 内核全量测试（`cargo test --release --locked -p fylite_kernel --lib`，2026-11-16）：2641 通过、0 失败、57 忽略。
- 环境：Python 3.13.17，rustc 1.97.0；Rust 工具链未固定。

## 输入与来源

- 装置：`facts/iter-15ma`（来源见该目录 `provenance.json`）。
- 程序：两份波形由 PR26414 的图与正文读出，逐结点标注 text／fig／assumption（文件内 `meta`）；
  1.5–12 s 的种子与限制器段是假设程序。
- 起始态：`start-fast/`、`start-normal/` 由 `tools/eq_layer/iter_step.py` 生成后原样入库
  （53298 设计分离面，Zenodo 17062700，CC-BY 4.0）。两者只差最外格宽度
  （`--gamma-node-fraction`：缺省对 0.999418）。起始态内 He 0.5 %、Ne 1e-7、W 1e-9。
  重新生成需要该数据集文件和一份输运请求模板，二者不在仓内；命令行参数为
  `--start-ellipse 4.05 0.90 1.0 0.5 --te0 0.3 --edge-t 30 --he-fraction 0.005 --ne-fraction 1e-7 --w-fraction 1e-9`
  （正常模式另加 `--gamma-node-fraction 0.999418`）。起始态的 `transport-request.json` 内留有
  生成时的本机路径字符串，march 不读它。

## 假设与未验证项

- τ*_He／τ_E = 5 为假设值；氦剖面形状来自驱动的粒子步。
- 台基建立时间（`--ped-rise 0.2 18`）、H 模 BgB 前因子（2.5）、L 模系数（0.083）、
  束驱动电流系数（0.54）对着 PR26414 曲线标定，不是独立预测。
- 燃烧段输运标定只对当前最外格宽度成立（势垒模型的网格依赖）。
- 快速模式边界温度 15 eV 为假设；快速模式取绑定欠松弛 0.7（见下），正常模式取缺省 1。
- 击穿（雪崩、烧穿、涡流）未建模，起点为给定种子。
- 正常模式 640–662 s 外壁接触、PF6 到额定值一段未核实。

## 绑定欠松弛

`fixed_boundary` 设置 `spectral_binding_relax`（驱动 `--binding-relax`），缺省 1。
不钉氦的快速整炮在 59.5–60 s 因两遍循环不收敛，取 0.7 后通过。系数扫描：

| 松弛系数 | 59.6250 s | 59.7500 s | 60.0000 s | q0（60 s 请求） |
| :--- | :--- | :--- | :--- | :--- |
| 1 | 不收敛（1500 遍） | 不收敛（1500 遍） | 不收敛（1500 遍） | — |
| 0.95 | 102 | 102 | 102 | 1.19801 |
| 0.9 | 34 | 34 | 34 | 1.19800 |
| 0.85 | 20 | 20 | 20 | 1.19798 |
| 0.8 | 14 | 14 | 14 | 1.19795 |
| 0.7 | 10 | 10 | 10 | 1.19786 |
| 0.6 | 12 | 12 | 12 | 1.19784 |
| 0.5 | 15 | 15 | 15 | 1.19785 |
| 0.4 | 20 | 19 | 19 | 1.19785 |
| 0.3 | 27 | 26 | 26 | 1.19785 |
| 0.2 | 40 | 40 | 40 | 1.19785 |

表中为三个被拒芯部请求（`iter-fast6`，t1 = 59.625／59.75／60 s）各自的绑定遍数（`material_binding_passes`），
数据在 `reference/relax-scan.json`。0.2–0.95 全部收敛，遍数在 0.7 处最少；缺省 1 在三个请求上都不收敛。
收敛解之间的相对差（60 s 请求）：q0 1.4e-04、q95 1.7e-05、ψ_axis 3.0e-05。
范围限定：只有这三个请求（同一次运行、同一处电流拐角）；系数对整炮结果与耗时的影响只有 0.7 一档的整炮数据。
