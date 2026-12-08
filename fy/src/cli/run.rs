//! `run` —— 一次日常建模或分析：一条线（或几份计划）进，一份记录出。
//!
//! ```text
//! fy run analysis --device east shot=123456 time=4.4 --only-magnetic=true
//! fy run model transport chi0=0.4 --preset transport-iter-15ma -o rec/
//! fy run plan.jsonld other.jsonld --bind measurements=meas.json -o rec/
//! ```
//!
//! 本模块是 `case` 那条门**之上的解析层**（`FYL-SDD-04`）：把线变成模板、把装置名
//! 变成文档、把炮号变成文档、把开关变成参数，然后交给 [`crate::case`] 合成与运行。
//! ★★合成器只有一份：这里**不出现**第二处「后者覆盖前者」（E-21 / `FYL-SDD-02` D-3）。
//!
//! 两种位置参数形，一条路（E-2 / E-10）：
//!
//! * **场景形** `run <线> [<场景>]` —— 线选出缺省场景，场景选出模板；
//! * **计划文件形** `run <plan.jsonld>...` —— 就是从前的 `case run`，模板由合成后计划的
//!   `prescribes_code` 末段反查，于是 `key=value` 在两种形上**同样受模板校验**。查不到
//!   模板时开放参数不校验直接透传（等于从前的 `--set`），`--dry-run` 标 `cli (unchecked)`。
//!
//! 六层合成，逐值记来源（E-13）：模板缺省 → 装置 → 预设 → `--plan` → 命令行
//! （开关低于显式参数）→ 端口绑定。每个值带 `fylite:from`，写进 `plan.jsonld`。
//!
//! 拒绝分四个阶段（E-20）：`compose` · `device` · `measurements` · `kernel`。语法错退 2
//! 且**不落记录**；合成之后的任何拒绝退 1 且**落一份记录**——一份跑不了的计划必须说出
//! 它缺什么，而说在哪一步缺的，比只说「缺」有用。

use super::{Args, OpenArg};
use crate::case::{self, Plan, Produced, RecordInputs, Source};
use crate::corpus::{self, ParamDef, ParamKind, Template};
use crate::document::{ArrayData, Map, Node};
use crate::json;
use crate::kernel::{Kernel, KernelError};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

/// 一次拒绝：哪一步，以及缺什么。
struct Refusal {
    stage: &'static str,
    message: String,
}

fn refuse(stage: &'static str, message: impl Into<String>) -> Refusal {
    Refusal { stage, message: message.into() }
}

/// 语法层的拒绝：退 2，不落记录（E-20）。
fn die(msg: &str) -> ! {
    eprintln!("fy run: {msg}");
    std::process::exit(2);
}

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}

// ───────────────────────────── 来源账 ─────────────────────────────

/// 逐值的来源，`fylite:from` 就是它。
#[derive(Default)]
struct Prov(Vec<(String, String)>);

impl Prov {
    fn set(&mut self, name: &str, from: impl Into<String>) {
        let from = from.into();
        match self.0.iter_mut().find(|(k, _)| k == name) {
            Some(slot) => slot.1 = from,
            None => self.0.push((name.to_string(), from)),
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// 把来源写进计划文档的每一条参数设定。
fn stamp(node: &mut Node, prov: &Prov) {
    let Some(m) = node.as_map_mut() else { return };
    let Some(Node::List(ps)) = m.get_mut("parameters") else { return };
    for p in ps {
        let Some(pm) = p.as_map_mut() else { continue };
        let name = pm
            .get("sets_parameter")
            .and_then(Node::as_str)
            .and_then(|i| i.split('#').nth(1))
            .map(str::to_string);
        if let Some(f) = name.as_deref().and_then(|n| prov.get(n)) {
            let f = f.to_string();
            pm.insert("fylite:from", f.into());
        }
    }
}

// ───────────────────────────── 目标 ─────────────────────────────

enum Target {
    /// 场景形：线 + 模板。
    Scenario { line: String, template: Template },
    /// 计划文件形：按序合成的那几份，以及反查到的模板（可能没有）。
    Plans { paths: Vec<PathBuf>, template: Option<Template> },
    /// L0 模式名 (`0d-design` / `1.5d-evolve` / `reconstruct`) 或 L1 扁平强校验配置 (`.toml` / `.yaml`)。
    L1 { config: crate::l1_config::L1Config, path: Option<PathBuf> },
}

impl Target {
    fn template(&self) -> Option<&Template> {
        match self {
            Target::Scenario { template, .. } => Some(template),
            Target::Plans { template, .. } => template.as_ref(),
            Target::L1 { .. } => None,
        }
    }

    /// 记录目录的名字里用哪个词。
    fn tag(&self) -> String {
        match self {
            Target::Scenario { template, .. } => template.name.clone(),
            Target::Plans { template: Some(t), .. } => t.name.clone(),
            Target::Plans { paths, .. } => paths
                .first()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .unwrap_or("case")
                .to_string(),
            Target::L1 { config, .. } => config.mode.as_str().to_string(),
        }
    }
}

/// 含 `/` 或以 `.json` / `.jsonld` / `.yaml` / `.yml` / `.toml` 结尾的当路径，否则当名字（E-2）。
fn looks_like_path(spec: &str) -> bool {
    spec.contains('/')
        || spec.contains(std::path::MAIN_SEPARATOR)
        || matches!(
            Path::new(spec).extension().and_then(|s| s.to_str()),
            Some("json") | Some("jsonld") | Some("yaml") | Some("yml") | Some("toml")
        )
}

fn resolve_target(args: &Args) -> Target {
    let targets: Vec<&str> = args.all("target");
    let cat = corpus::catalogue();
    let first = targets.first().copied().unwrap_or_default();

    //: 第一个位置参数是四个线词之一 → 场景形；否则按 E-2 判路径。
    if let Some(line) = cat.line(first) {
        let scenario = match targets.len() {
            1 => line.default_scenario.clone(),
            2 => targets[1].to_string(),
            _ => die(&format!(
                "the scenario form takes a line and at most one scenario; got {:?}.\n  \
                 ★a parameter is written `key=value` (or `--key=value`) — `--key value`, with a \
                 space, leaves the value here as a second scenario",
                targets
            )),
        };
        let Some(template) = corpus::template(&scenario) else {
            let known = cat.of_line(&line.name);
            let names: Vec<String> = known.iter().map(|s| s.name.clone()).collect();
            let near = corpus::nearest(&scenario, &names, 3);
            let hint = if near.is_empty() {
                String::new()
            } else {
                format!("; did you mean {}?", near.join(", "))
            };
            //: ★目录知道这个名字、但它没有模板时，理由已经写在数据里（E-8）——
            //: 说出那句理由，而不是说「没有这个场景」。
            if let Some(row) = cat.scenario(&scenario) {
                die(&format!(
                    "`{scenario}` has no template: {}{}",
                    row.reason,
                    row.folded_into
                        .as_ref()
                        .map(|f| format!("  (it is part of `{f}`)"))
                        .unwrap_or_default()
                ));
            }
            die(&format!(
                "unknown scenario `{scenario}` on the {} line{hint}\n  \
                 `fy list scenarios --line {}` lists them",
                line.name, line.name
            ));
        };
        return Target::Scenario { line: line.name.clone(), template };
    }

    if targets.is_empty() {
        die("give a mode (0d-design / 1.5d-evolve / reconstruct), a line (analysis / model / design / control), or a plan/config document; \
             `fy list lines` lists the lines");
    }
    if crate::l1_config::parse_mode(first).is_some() {
        if targets.len() > 1 {
            die(&format!(
                "L0 mode `{first}` takes no second positional target; got {targets:?} \
                 (pass overrides as `--key val` or `--key=val`)"
            ));
        }
        let mode = crate::l1_config::parse_mode(first).expect("checked above");
        let config = crate::l1_config::default_for_mode(mode, args.flag("device"));
        return Target::L1 { config, path: None };
    }
    if !looks_like_path(first) {
        //: ★一个场景名单独写（`fy run reconstruction`）：线词在前是这一形的写法，
        //: 所以说出完整的那一行，而不是把同一个词当「近似」再念一遍。
        if let Some(row) = cat.scenario(first) {
            let lines: Vec<String> = row.lines.iter().map(|l| format!("fy run {l} {first}")).collect();
            die(&format!(
                "`{first}` is a scenario, not a line: the scenario form is `fy run <line> <scenario>` — {}\n  \
                 `fy list scenarios {first}` prints its parameters",
                lines.join(" or ")
            ));
        }
        let mut names: Vec<String> = vec!["0d-design".into(), "1.5d-evolve".into(), "reconstruct".into()];
        names.extend(cat.line_names().iter().map(|s| s.to_string()));
        names.extend(corpus::template_names());
        let near = corpus::nearest(first, &names, 3);
        let hint = if near.is_empty() {
            String::new()
        } else {
            format!("; did you mean {}?", near.join(", "))
        };
        die(&format!(
            "`{first}` is neither a mode, a line, nor a plan document{hint}\n  \
             a plan/config is a path, or a name ending .json / .jsonld / .yaml / .toml"
        ));
    }
    let paths: Vec<PathBuf> = targets.iter().map(PathBuf::from).collect();
    for p in &paths {
        if !p.is_file() {
            die(&format!("{}: no such plan document", p.display()));
        }
    }
    if paths.len() == 1 {
        let ext = paths[0]
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "toml"
            || (matches!(ext.as_str(), "yaml" | "yml") && crate::l1_config::looks_like_l1_yaml(&paths[0]))
        {
            let config = crate::l1_config::parse_file(&paths[0]).unwrap_or_else(|e| die(&e));
            return Target::L1 { config, path: Some(paths[0].clone()) };
        }
    }
    Target::Plans { paths, template: None }
}

// ───────────────────────────── 第二段解析 ─────────────────────────────

/// 一个字面量按声明的类型落成一个值。
fn coerce(p: &ParamDef, raw: &str) -> Result<Node, String> {
    let bad = |want: &str| Err(format!("`{}` wants {want}, not {raw:?}", p.name));
    let node = match p.kind {
        ParamKind::Bool => match raw {
            "true" | "1" | "yes" | "on" => Node::Bool(true),
            "false" | "0" | "no" | "off" => Node::Bool(false),
            _ => return bad("true or false"),
        },
        ParamKind::Int => match raw.parse::<i64>() {
            Ok(v) => Node::Int(v),
            Err(_) => return bad("an integer"),
        },
        ParamKind::Float => match raw.parse::<f64>() {
            Ok(v) => Node::Float(v),
            Err(_) => return bad("a number"),
        },
        ParamKind::Choice => {
            if !p.choices.iter().any(|c| c == raw) {
                return Err(format!("`{}` takes one of {}, not {raw:?}", p.name, p.choices.join(" | ")));
            }
            Node::Str(raw.to_string())
        }
        ParamKind::Time => {
            //: 时间选择不按 JSON 解析（`3:5` 不是 JSON），按 L-10 的三种形校验。
            crate::data_ops::time_sel(raw).map_err(|e| format!("`{}`: {e}", p.name))?;
            Node::Str(raw.to_string())
        }
        ParamKind::Str => Node::Str(raw.to_string()),
    };
    if let Some(v) = node.as_f64() {
        if let Some(lo) = p.min {
            if v < lo {
                return Err(format!("`{}` is at least {lo}, got {v}", p.name));
            }
        }
        if let Some(hi) = p.max {
            if v > hi {
                return Err(format!("`{}` is at most {hi}, got {v}", p.name));
            }
        }
    }
    Ok(node)
}

/// 没有模板时的落法：与从前的 `--set` 逐字一致（JSON 字面量，否则字符串）。
fn unchecked(raw: &str) -> Node {
    json::parse(raw).unwrap_or_else(|_| Node::Str(raw.to_string()))
}

fn set(plan: &mut Plan, prov: &mut Prov, name: &str, value: Node, from: &str) {
    let iri = format!("{}#{name}", plan.code);
    //: ★经 `Plan::set_override` 的同一条路：本模块不自己改 `settings`。
    let literal = json::to_string(&value, false);
    if plan.set_override(&format!("{name}={literal}")).is_err() {
        //: `set_override` 只在没有 `=` 时失败，而这里总有一个
        return;
    }
    let _ = iri;
    prov.set(name, from);
}

/// 命令行上的参数与开关（E-12 / E-18）。
///
/// 两遍：开关先展开，显式参数后落——于是**同一条命令行上显式给的基础参数永远
/// 胜过开关展开的值**，与写的先后无关。
fn apply_open(plan: &mut Plan, prov: &mut Prov, t: Option<&Template>, open: &[OpenArg]) -> Result<(), Refusal> {
    let Some(t) = t else {
        for o in open {
            set(plan, prov, &corpus::normalize(&o.key), unchecked(o.literal()), "cli (unchecked)");
        }
        return Ok(());
    };

    // 先分类，未知的当场按名拒绝（E-11）
    let mut switches: Vec<&OpenArg> = Vec::new();
    let mut params: Vec<(&OpenArg, &ParamDef)> = Vec::new();
    for o in open {
        if t.switch(&o.key).is_some() {
            switches.push(o);
        } else if let Some(p) = t.param(&o.key) {
            params.push((o, p));
        } else if t.takes_common(&o.key) {
            //: 通用参数由固定选项承载（`--shot` / `--time`）或在别处处理；
            //: 走到这里说明模板收它而解析器没有对应的固定选项。
            set(plan, prov, &corpus::normalize(&o.key), unchecked(o.literal()), "cli");
        } else {
            let near = corpus::nearest(&o.key, &t.known_names(), 3);
            let hint = if near.is_empty() {
                format!("`fy list scenarios {}` prints the whole table", t.name)
            } else {
                format!("did you mean {}?", near.join(", "))
            };
            die(&format!(
                "{}: `{}` takes no parameter {:?} — {hint}",
                t.name,
                t.name,
                o.as_written()
            ));
        }
    }

    let explicit: Vec<String> = params.iter().map(|(_, p)| p.key.clone()).collect();
    for o in &switches {
        let sw = t.switch(&o.key).expect("classified as a switch");
        //: `--no-<switch>` / `<switch>=false` 关掉一条开关：不展开任何东西。
        let on = match coerce(
            &ParamDef {
                name: sw.name.clone(),
                key: sw.key.clone(),
                kind: ParamKind::Bool,
                choices: Vec::new(),
                min: None,
                max: None,
                from_device: None,
                note: String::new(),
            },
            o.literal(),
        ) {
            Ok(Node::Bool(b)) => b,
            Ok(_) => true,
            Err(e) => die(&format!("{}: {e}", t.name)),
        };
        if !on {
            continue;
        }
        for (name, value) in &sw.sets {
            let key = corpus::normalize(name);
            if explicit.contains(&key) {
                continue; //: 显式给的胜过展开的（E-18）
            }
            set(plan, prov, &key, value.clone(), &format!("cli:switch {}", sw.name));
        }
    }
    for (o, p) in &params {
        let value = coerce(p, o.literal()).unwrap_or_else(|e| die(&format!("{}: {e}", t.name)));
        set(plan, prov, &p.key, value, "cli");
    }
    Ok(())
}

/// One parameter outside `apply_open`'s two-pass order — the grid's per-cell values.
///
/// Same validation and the same by-name refusal as a command-line parameter
/// (`coerce` against the template's `ParamDef`), but the source label differs
/// and a refusal comes back as an `Err` rather than ending the process: the
/// caller decides.  A SWITCH is refused: an axis value must set a value, not
/// expand a switch's bundle.
fn apply_param(plan: &mut Plan, prov: &mut Prov, t: Option<&Template>,
               key: &str, literal: &str, from: &str) -> Result<(), Refusal> {
    let Some(t) = t else {
        set(plan, prov, &corpus::normalize(key), unchecked(literal), from);
        return Ok(());
    };
    if t.switch(key).is_some() {
        return Err(refuse("compose", format!(
            "--grid: `{key}` is a switch, not a parameter — scan a parameter's values")));
    }
    if let Some(p) = t.param(key) {
        let value = coerce(p, literal).map_err(|e| refuse("compose", format!("{}: {e}", t.name)))?;
        set(plan, prov, &p.key, value, from);
        return Ok(());
    }
    if t.takes_common(key) {
        set(plan, prov, &corpus::normalize(key), unchecked(literal), from);
        return Ok(());
    }
    let near = corpus::nearest(key, &t.known_names(), 3);
    let hint = if near.is_empty() {
        format!("`fy list scenarios {}` prints the whole table", t.name)
    } else {
        format!("did you mean {}?", near.join(", "))
    };
    Err(refuse("compose", format!(
        "{}: `{}` takes no parameter {key:?} — {hint}", t.name, t.name)))
}

// ───────────────────────────── 装置 ─────────────────────────────

/// 一条 fyo 路径（`a/b/c` 或 `a.b.c`）在文档里取值。
fn at_path<'a>(node: &'a Node, path: &str) -> Option<&'a Node> {
    let mut cur = node;
    for seg in path.split(['/', '.']).filter(|s| !s.is_empty()) {
        cur = cur.as_map()?.get(seg)?;
    }
    Some(cur)
}

struct DeviceDoc {
    id: String,
    root: String,
    /// 落在记录目录里的那一份（相对记录目录）。
    file: String,
    node: Node,
}

/// 路一：把整份装置文档装出来（K-8），落进记录目录，绑到 `device` 端口。
fn load_device(args: &Args, t: Option<&Template>, spec: &str, out_dir: &Path, dry: bool) -> Result<DeviceDoc, Refusal> {
    let want_manifest = t
        .and_then(|t| t.port("device"))
        .map(|p| p.requires == "manifest")
        .unwrap_or(false);
    let ids: Vec<String> = t
        .and_then(|t| t.port("device"))
        .map(|p| p.ids.clone())
        .unwrap_or_default();

    //: 一份路径直接就是那份文档。
    if looks_like_path(spec) {
        let p = PathBuf::from(spec);
        if !p.is_file() {
            return Err(refuse("device", format!("--device {spec}: no such file")));
        }
        let node = crate::data_ops::read_raw_path(&p)
            .ok_or_else(|| refuse("device", format!("--device {spec}: the data layer could not read it")))?;
        let file = if dry { p.display().to_string() } else { copy_into(&p, out_dir, "device")? };
        return Ok(DeviceDoc { id: spec.to_string(), root: p.display().to_string(), file, node });
    }

    //: ★one op (PLAN F-37): where this device lives, whether a manifest describes it, and its
    //: document's text — the corpus search rules and the entry layout answer, not a copy of them
    let locate = match crate::data_ops::facts_locate("device", spec) {
        Some(l) => l,
        None => {
            if let Some(card) = find_local_device_card(spec) {
                let node = crate::data_ops::read_raw_path(&card)
                    .ok_or_else(|| refuse("device", format!("--device {spec}: could not read {}", card.display())))?;
                let file = if dry { card.display().to_string() } else { copy_into(&card, out_dir, "device")? };
                return Ok(DeviceDoc { id: spec.to_string(), root: card.display().to_string(), file, node });
            }
            let known: Vec<String> = crate::data_ops::facts_ids("device");
            let roots: Vec<String> = crate::data_ops::roots().iter().map(|r| super::shown(r)).collect();
            let builtins: Vec<&str> = crate::embedded_facts::builtin_devices().into_iter().map(|(s, _)| s).collect();
            let where_ = if roots.is_empty() && builtins.is_empty() {
                format!(" — the facts path is empty; set ${} or pass --facts", super::FACTS_ENV)
            } else if roots.is_empty() {
                format!(" — built-in devices available: {}; for external devices set ${} or pass --facts", builtins.join(", "), super::FACTS_ENV)
            } else {
                format!(" — looked in {}", roots.join(", "))
            };
            let near = corpus::nearest(spec, &known, 3);
            let hint = if near.is_empty() { String::new() } else { format!("; did you mean {}?", near.join(", ")) };
            return Err(refuse("device", format!("--device {spec}: no device by that name{where_}{hint}")));
        }
    };
    let root = locate.root.display().to_string();

    if let Some(manifest) = &locate.manifest {
        return device_from_manifest(args, spec, &root, manifest, &ids, out_dir, dry);
    }
    //: ★★R-S1 (user ruling 2026-09-13): a card that ships a resolution document is the manifest's
    //: provider selection in shipped form — built from that manifest, carrying the coil geometry and
    //: channel tables, resolved by shot below — so it serves a scenario that needs them (a card
    //: document named by PATH always has).  A card without one is still refused.
    if want_manifest && crate::data_ops::facts_resolution("device", spec).is_none() {
        return Err(refuse(
            "device",
            format!(
                "--device {spec}: {} has the entry but no {} — this scenario needs coil geometry \
                 and channel tables, and that device is described by a card, not by a manifest",
                super::shown(&locate.dir),
                locate.manifest_rel
            ),
        ));
    }
    //: ★自带那一档的条目**盘上没有文件**（`document` 是 `None`，正文在二进制里），
    //: 所以正文一律经 `entry.read()` 取，落记录时按文本写而不是拷文件。从前这里
    //: 直接 `entry.document.clone()`，于是一份自带装置信息的发行版会在这里说
    //: 「既没有卡片也没有清单」——而那台机器明明就在 `fy list devices` 里。
    let Some(text) = locate.text.clone() else {
        return Err(refuse(
            "device",
            format!("--device {spec}: the entry in {root} carries neither a card nor a manifest"),
        ));
    };
    let mut node = crate::data_ops::read_raw_text(&text)
        .ok_or_else(|| refuse("device", format!("--device {spec}: the card does not parse")))?;
    //: ★★R-S1 / R-S2 (user rulings 2026-09-13): a card that ships a resolution document is
    //: resolved BY SHOT here — the shot and the measurement chain —
    //: through `device_resolve`, the one rule, from whichever tier supplied the card (the
    //: bundled one included).  No shot resolves as the latest shot, which the static card is.
    let mut resolved: Option<String> = None;
    if let Some(res) = crate::data_ops::facts_resolution("device", spec) {
        let rtext = json::to_string(&res, false);
        //: one op, the data layer's own rule (R-S1 / R-S2): the card and the resolution document go
        //: in as text, the resolved document and the one-line summary come back
        let mut req = device_request(args, t, Some(spec))?;
        req.set("card", crate::data_ops::input_text(&text)).ok();
        req.set("resolution", crate::data_ops::input_text(&rtext)).ok();
        req.set("form", "document".into()).ok();
        let a = crate::data_ops::resolve_device(&req)
            .map_err(|e| refuse("device", format!("--device {spec}: {e}")))?;
        for n in a.get("notes").map(|v| v.as_str_list()).unwrap_or_default() {
            eprintln!("fy run: device: {n}");
        }
        resolved = Some(a.get("summary").and_then(|v| v.as_str()).unwrap_or_default().to_string());
        node = a.get("document").cloned().unwrap_or(Node::Null);
    }
    let emb_root = crate::embedded_facts::root().ok().flatten();
    let is_embedded_doc = |doc: &Path| emb_root.as_ref().is_some_and(|r| doc.starts_with(r));
    let file = match (&locate.document, dry, &resolved) {
        //: a resolved card is not the file on disk any more: the record keeps what was resolved
        (_, true, Some(s)) => format!("{}:device/{spec} (resolved {s})", locate.root.display()),
        (_, false, Some(_)) => {
            ensure_dir(out_dir)?;
            let name = "device.jsonld".to_string();
            std::fs::write(out_dir.join(&name), json::to_string(&node, true))
                .map_err(|e| refuse("device", format!("--device {spec}: {e}")))?;
            name
        }
        (Some(doc), true, None) if is_embedded_doc(doc) => format!("{}:device/{spec}", crate::data_ops::facts_bundled_root()),
        (Some(doc), true, None) => doc.display().to_string(),
        (Some(doc), false, None) => copy_into(doc, out_dir, "device")?,
        (None, true, None) => format!("{}:device/{spec}", crate::data_ops::facts_bundled_root()),
        (None, false, None) => {
            ensure_dir(out_dir)?;
            let name = "device.jsonld".to_string();
            std::fs::write(out_dir.join(&name), &text)
                .map_err(|e| refuse("device", format!("--device {spec}: {e}")))?;
            name
        }
    };
    Ok(DeviceDoc { id: spec.to_string(), root, file, node })
}

/// Locate a local checkout `facts/<spec>/device.jsonld` or `facts/builtin/<spec>/device.jsonld` card.
pub(crate) use super::find_local_device_card;

/// `measurement_chain=<chain>` (an open parameter): the chain a device is resolved in, for a run
/// with no measurement document that declares one (user ruling 2026-09-13 — a device request gives
/// only device + shot + chain, and the chain is the measurement document's own declaration when a
/// document exists).  ★A device choice, not a parameter of the code — taken out before the template
/// checks the rest.  (`provider=` is gone: the template refuses it like any unknown parameter.)
fn is_device_arg(o: &OpenArg) -> bool {
    o.key == crate::data_ops::CHAIN_KEY
}

fn chain_arg(args: &Args) -> Option<String> {
    args.open.iter().filter(|o| is_device_arg(o)).filter_map(|o| o.value.clone()).last()
}

/// What the device resolution is asked for: the shot, and the measurement chain — the primary
/// measurement document's own `measurement_chain` when that document is known before the device
/// resolves, else `measurement_chain=`.  Both given: refused by name.
fn device_request(args: &Args, t: Option<&Template>, device: Option<&str>) -> Result<Node, Refusal> {
    //: ★the request is JSON now (PLAN F-37 route (a)): the data layer's own `resolve_device` op reads
    //: these keys, so the host does not build its `Request` type any more.
    let mut req = Node::map();
    if let Some(s) = args.flag("shot") {
        let n = s.parse::<i64>().map_err(|_| refuse("device", format!("shot {s:?} is not an integer")))?;
        req.set("shot", Node::Int(n)).ok();
    }
    let chain = match (peek_chain(args, t, device), chain_arg(args)) {
        (Some((path, declared)), Some(given)) => {
            return Err(refuse(
                "device",
                format!(
                    "measurement_chain={given} was given, and the primary measurement document {} declares \
                     measurement_chain {declared:?} — the chain is taken from the document; give \
                     measurement_chain= only when no document is available",
                    path.display()
                ),
            ))
        }
        (Some((_, declared)), None) => Some(declared),
        (None, given) => given,
    };
    if let Some(c) = chain {
        req.set("measurement_chain", c.into()).ok();
    }
    Ok(req)
}

/// The primary measurement document and its `measurement_chain`, when the document is known now and
/// declares one: `--input`, a `--bind` of the primary port, or the corpus slice `shot=` + `time=`
/// resolve to.  ★What stays unknown here (a fetch) is checked after binding, by [`check_channel_order`].
fn peek_chain(args: &Args, t: Option<&Template>, device: Option<&str>) -> Option<(PathBuf, String)> {
    let primary = t.and_then(|t| t.primary_port()).map(|p| p.name.clone());
    let mut path: Option<PathBuf> = args.flag("input").map(PathBuf::from);
    if path.is_none() {
        if let Some(pn) = &primary {
            path = args.all("bind").iter().rev().find_map(|b| {
                b.split_once('=').filter(|(p, _)| p == pn).map(|(_, f)| PathBuf::from(f))
            });
        }
    }
    if path.is_none() {
        if let (Some(m), Some(s), Some(tm)) = (device, args.flag("shot"), args.flag("time")) {
            //: ★the corpus's shot index comes over the ABI; which slice suits `tm` is this
            //: host's choice (`nearest_slice`)
            path = crate::data_ops::facts_shots(Some(m))
                .into_iter()
                .find(|sh| sh.shot == s)
                .and_then(|sh| nearest_slice(&sh.slices, tm))
                .map(|(_, p)| p);
        }
    }
    let path = path?;
    let chain = document_chain(&path)?;
    Some((path, chain))
}

fn document_chain(p: &Path) -> Option<String> {
    let n = crate::data_ops::read_raw_path(p)?;
    n.as_map()?.get(crate::data_ops::CHAIN_KEY)?.as_str().map(str::to_string)
}

/// ★★The pairing refusal where both halves are finally bound (user ruling 2026-09-13): a device
/// whose magnetics group is in one measurement chain and a measurement declaring another are refused
/// by name — never paired.  Only for a device resolved through a resolution document that declares
/// chains; a chain the device does not declare is refused too.
fn check_channel_order(d: &DeviceDoc, plan: &Plan, port: &str, out_dir: &Path) -> Result<(), Refusal> {
    use crate::data_ops::{CHAINS_KEY, CHAIN_KEY};
    //: the data layer's fyo record (`provider_resolution`, its chains `declared_measurement_chain`), or the
    //: runtime's `fylite:resolution` (`measurement_chains`) — before this read both, it read only the
    //: latter and never fired on a SpData-resolved device
    let (rec, key) = match d.node.get("provenance/fyo:provider_resolution") {
        Some(r) => (r, "declared_measurement_chain"),
        None => match d.node.get("provenance/fylite:resolution") {
            Some(r) => (r, CHAINS_KEY),
            None => return Ok(()),
        },
    };
    let chains: Vec<String> = match rec.get(key) {
        Some(Node::List(l)) => l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        Some(Node::Array(a)) => a.as_str().map(|s| s.to_vec()).unwrap_or_default(),
        _ => Vec::new(),
    };
    if chains.is_empty() {
        return Ok(());
    }
    let Some(b) = plan.inputs.iter().find(|b| b.port == port) else { return Ok(()) };
    let declared = match (&b.endpoint, &b.inline) {
        (Some(e), _) => {
            let p = Path::new(e);
            let p = if p.is_absolute() || p.exists() { p.to_path_buf() } else { out_dir.join(e) };
            document_chain(&p)
        }
        (None, Some(n)) => n.as_map().and_then(|m| m.get(CHAIN_KEY)).and_then(Node::as_str).map(str::to_string),
        _ => None,
    };
    let Some(chain) = declared else { return Ok(()) };
    let have = d.node.get(&format!("magnetics/{CHAIN_KEY}")).and_then(Node::as_str);
    if have == Some(chain.as_str()) {
        return Ok(());
    }
    let provider = d.node.get("magnetics/fylite:provider").and_then(Node::as_str).unwrap_or("?");
    Err(refuse(
        "measurements",
        format!(
            "the `{port}` document is in measurement chain {chain:?}, and --device {} resolved its magnetics to \
             provider {provider:?} ({}) — geometry and measurements of two chains are never paired{}.  Resolve the \
             device in the document's chain: it is taken from the document when the document is given with \
             --input / --bind",
            d.id,
            have.map(|h| format!("measurement chain {h:?}")).unwrap_or_else(|| "no measurement chain".into()),
            if chains.contains(&chain) {
                String::new()
            } else {
                format!("; and {chain:?} is not a chain this device declares ({})", chains.join(", "))
            }
        ),
    ))
}

#[cfg(feature = "mdsip")]
#[allow(clippy::too_many_arguments)]
fn device_from_manifest(
    args: &Args,
    spec: &str,
    root: &str,
    manifest: &Path,
    ids: &[String],
    out_dir: &Path,
    dry: bool,
) -> Result<DeviceDoc, Refusal> {
    //: ★one op (PLAN F-37 route (a)): the data layer assembles the manifest's static half itself —
    //: geometry and channels, **no socket opened** (E-6 / L-8).  `fy` no longer builds the
    //: `Overrides`, calls `from_manifest`/`assemble`, or writes the bundle.
    let mut req = Node::map();
    req.set("manifest", manifest.display().to_string().into()).ok();
    if !ids.is_empty() {
        req.set("ids", Node::List(ids.iter().map(|i| Node::Str(i.clone())).collect())).ok();
    }
    if let Some(shot) = args.flag("shot").and_then(|s| s.parse::<i64>().ok()) {
        req.set("shot", Node::Int(shot)).ok();
    }
    if let Some(p) = args.flag("provider") {
        req.set("provider", p.into()).ok();
    }
    if dry {
        //: assembled, not written: `--dry-run` keeps the record directory empty (E-19)
        let a = crate::data_ops::call("assemble_manifest", &req)
            .map_err(|e| refuse("device", format!("--device {spec}: {e}")))?;
        for n in a.get("notes").map(|v| v.as_str_list()).unwrap_or_default() {
            eprintln!("fy run: device: {n}");
        }
        return Ok(DeviceDoc {
            id: spec.to_string(),
            root: root.to_string(),
            file: format!("(would assemble from {})", manifest.display()),
            node: a.get("document").cloned().unwrap_or(Node::Null),
        });
    }
    let file = "device.fyo.jsonld";
    let path = out_dir.join(file);
    ensure_dir(out_dir)?;
    let mut write_req = req.clone();
    write_req.set("output", path.display().to_string().into()).ok();
    write_req.set("layout", "fyo".into()).ok();
    let a = crate::data_ops::call("assemble_manifest", &write_req)
        .map_err(|e| refuse("device", format!("--device {spec}: {e}")))?;
    for n in a.get("notes").map(|v| v.as_str_list()).unwrap_or_default() {
        eprintln!("fy run: device: {n}");
    }
    let node = crate::data_ops::read_raw_path(&path)
        .ok_or_else(|| refuse("device", format!("--device {spec}: {} was not written", path.display())))?;
    Ok(DeviceDoc { id: spec.to_string(), root: root.to_string(), file: file.to_string(), node })
}

#[cfg(not(feature = "mdsip"))]
#[allow(clippy::too_many_arguments)]
fn device_from_manifest(
    _args: &Args,
    spec: &str,
    _root: &str,
    _manifest: &Path,
    _ids: &[String],
    _out_dir: &Path,
    _dry: bool,
) -> Result<DeviceDoc, Refusal> {
    Err(refuse(
        "device",
        format!("--device {spec}: this build has no assembly layer (feature `mdsip`), so a device \
                 manifest cannot be flattened into a document here"),
    ))
}

/// 路二：模板的 `from_device` 表按 fyo 路径给参数缺省（E-14）。
///
/// 取到就设、取不到**不设**；只盖模板给的那一层，预设与命令行都在它之上。
fn apply_device_defaults(plan: &mut Plan, prov: &mut Prov, t: &Template, dev: &DeviceDoc) {
    for p in &t.vocab {
        let Some(path) = &p.from_device else { continue };
        let Some(v) = at_path(&dev.node, path) else { continue };
        let beats = match prov.get(&p.key) {
            None => true,
            Some(f) => f.starts_with("template:"),
        };
        if !beats {
            continue;
        }
        set(plan, prov, &p.key, v.clone(), &format!("device:{}@{}", dev.id, dev.root));
    }
}

// ───────────────────────────── 测量 ─────────────────────────────

struct Measurements {
    /// 相对记录目录的文件名，或一条绝对 / 相对路径。
    endpoint: String,
    from: String,
    /// `--dry-run` 下第 3 级不连接，于是端口**不绑**：那一行说的是「将要取什么」。
    bound: bool,
}

/// 三级解析（E-15）：`--input` → 语料里的离线切片 → 取数。
#[allow(clippy::too_many_arguments)]
fn resolve_measurements(
    args: &Args,
    t: &Template,
    port: &str,
    device: Option<&str>,
    out_dir: &Path,
    dry: bool,
) -> Result<Measurements, Refusal> {
    let mut tried: Vec<String> = Vec::new();

    if let Some(f) = args.flag("input") {
        let p = PathBuf::from(f);
        if !p.is_file() {
            return Err(refuse("measurements", format!("--input {f}: no such file")));
        }
        return Ok(Measurements { endpoint: f.to_string(), from: "cli:input".into(), bound: true });
    }
    tried.push("--input was not given".into());

    let Some(shot) = args.flag("shot") else {
        return Err(refuse(
            "measurements",
            format!(
                "the `{port}` port of `{}` has nothing bound: give --input <document>, or a \
                 shot (shot=N) to resolve one\n  tried: {}",
                t.name,
                tried.join("; ")
            ),
        ));
    };
    let machine = device.unwrap_or("");
    let time = args.flag("time");

    if machine.is_empty() {
        tried.push("no --device, so the corpus cannot be asked which machine's shot this is".into());
    } else {
        match crate::data_ops::facts_shots(Some(machine)).into_iter().find(|sh| sh.shot == shot) {
            Some(s) => {
                let slices = s.slices.clone();
                if slices.is_empty() {
                    tried.push(format!("{} has no slice documents", super::shown(&s.dir)));
                } else if let Some(t_s) = time {
                    //: ★the parser lives in the data layer — ask it, so the sentence is the same
                    //: one the fetch would give (PLAN F-37)
                    if let Err(e) = crate::data_ops::time_sel(t_s) {
                        return Err(refuse("measurements", format!("time: {e}")));
                    }
                    match nearest_slice(&slices, t_s) {
                        Some((at, path)) => {
                            return Ok(Measurements {
                                endpoint: path.display().to_string(),
                                from: format!("resolved:experiment/{machine}/{shot}@{} (t={at} s)", s.root.display()),
                                bound: true,
                            })
                        }
                        None => tried.push(format!(
                            "{} carries {} slices, none within the tolerance of t={t_s}",
                            super::shown(&s.dir),
                            slices.len()
                        )),
                    }
                } else {
                    tried.push(format!(
                        "{} carries {} slices but no `time=` said which",
                        super::shown(&s.dir),
                        slices.len()
                    ));
                }
            }
            None => tried.push(format!("no experiment/{machine}/{shot} entry on the facts path")),
        }
    }

    if offline(args) {
        return Err(refuse(
            "measurements",
            format!(
                "offline, and shot {shot} did not resolve from the corpus\n  tried: {}",
                tried.join("; ")
            ),
        ));
    }
    if dry {
        //: ★★`--dry-run` 停在套接字之前（E-19）：说出**将要**取什么，不连接、不落文件。
        //: 与 `data fetch --dry-run` 同形。
        let ids = t.port(port).map(|p| p.ids.join(", ")).unwrap_or_default();
        let host = args
            .flag("mdsip")
            .map(str::to_string)
            .or_else(|| std::env::var("FYLITE_MDSIP_SERVER").ok())
            .unwrap_or_else(|| "the manifest's own server".into());
        return Ok(Measurements {
            endpoint: String::new(),
            from: format!(
                "would fetch: device={machine} shot={shot}{} ids=[{ids}] via {host}",
                time.map(|t| format!(" time={t}")).unwrap_or_default()
            ),
            bound: false,
        });
    }
    fetch_measurements(args, t, port, machine, shot, time, out_dir, &mut tried)
}

fn nearest_slice(slices: &[(f64, PathBuf)], want: &str) -> Option<(f64, PathBuf)> {
    //: 一个点才谈得上「最近的一片」；窗与表逐片，那是 `series` 的事，P1 不做。
    let t: f64 = want.parse().ok()?;
    let mut best: Option<(f64, &(f64, PathBuf))> = None;
    for s in slices {
        let d = (s.0 - t).abs();
        if best.map(|(bd, _)| d < bd).unwrap_or(true) {
            best = Some((d, s));
        }
    }
    //: 容差 1 ms：切片文件名就是毫秒（`slice_04000ms`），所以「最近」在这个粒度上
    //: 才有意义。超出容差**不取邻片**——邻片是另一个时刻的等离子体。
    best.filter(|(d, _)| *d <= 1e-3).map(|(_, s)| (s.0, s.1.clone()))
}

pub(crate) use super::offline;

#[cfg(feature = "mdsip")]
fn mds_user(args: &Args) -> String {
    args.flag("mds-user")
        .map(str::to_string)
        .or_else(|| std::env::var("FYLITE_MDSIP_USER").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| std::env::var("USER").unwrap_or_else(|_| "nobody".into()))
}

#[cfg(feature = "mdsip")]
fn timeout(args: &Args) -> u64 {
    args.flag("timeout-ms").map(|t| t.parse().unwrap_or(10_000)).unwrap_or(10_000)
}

#[cfg(feature = "mdsip")]
fn asm_request(args: &Args, allows: &[&str]) -> Node {
    let has = |k: &str| allows.contains(&k);
    let mut req = Node::map();
    if has("shot") {
        if let Some(s) = args.flag("shot") {
            req.set("shot", Node::Int(s.parse::<i64>().unwrap_or_else(|_| die("--shot wants an integer")))).ok();
        }
    }
    if has("time") {
        if let Some(t) = args.flag("time") {
            req.set("time", t.into()).ok();
        }
    }
    if has("max_points") {
        if let Some(m) = args.flag("max-points") {
            let n = m.parse::<usize>().ok().filter(|x| *x > 0).unwrap_or_else(|| die("--max-points wants a positive integer"));
            req.set("max_points", Node::Int(n as i64)).ok();
        }
    }
    if has("provider") {
        if let Some(p) = args.flag("provider") {
            req.set("provider", p.into()).ok();
        }
    }
    if has("slots") {
        let mut slots = Node::map();
        for kv in args.all("param") {
            let (k, v) = kv.split_once('=').unwrap_or_else(|| die("--param k=v"));
            slots.set(k, Node::Int(v.parse::<i64>().unwrap_or_else(|_| die("--param values are integers")))).ok();
        }
        if !slots.as_map().map(|m| m.is_empty()).unwrap_or(true) {
            req.set("slots", slots).ok();
        }
    }
    if has("select") {
        let select: Vec<Node> = args
            .all("select")
            .iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Node::Str(s.to_string()))
            .collect();
        if !select.is_empty() {
            req.set("select", Node::List(select)).ok();
        }
    }
    if has("host") {
        if let Some(h) = args.flag("host") {
            req.set("host", h.into()).ok();
        }
    }
    if has("port") {
        if let Some(p) = args.flag("port") {
            let n = p.parse::<u16>().unwrap_or_else(|_| die("--port wants a port number"));
            req.set("port", Node::Int(n as i64)).ok();
        }
    }
    req.set("user", mds_user(args).into()).ok();
    req.set("timeout_ms", Node::Int(timeout(args) as i64)).ok();
    if let Ok(s) = std::env::var("FYLITE_MDSIP_SERVER") {
        if !s.is_empty() {
            req.set("server", s.into()).ok();
        }
    }
    req
}

#[cfg(feature = "mdsip")]
#[allow(clippy::too_many_arguments)]
fn fetch_measurements(
    args: &Args,
    t: &Template,
    port: &str,
    machine: &str,
    shot: &str,
    //: ★`time` travels in the REQUEST now (`asm_request` reads the flag) — the data layer parses it
    //: over there, so this arm no longer needs the value (PLAN F-37)
    _time: Option<&str>,
    out_dir: &Path,
    tried: &mut Vec<String>,
) -> Result<Measurements, Refusal> {
    if machine.is_empty() {
        return Err(refuse(
            "measurements",
            format!("a fetch needs --device (which machine is shot {shot}?)\n  tried: {}", tried.join("; ")),
        ));
    }
    //: ★one op (PLAN F-37): the corpus says whether this device is there and whether a manifest
    //: describes it (a card-only device has nothing to fetch against)
    let Some(locate) = crate::data_ops::facts_locate("device", machine) else {
        return Err(refuse("measurements", format!("--device {machine}: not on the facts path")));
    };
    let Some(_manifest) = locate.manifest else {
        return Err(refuse(
            "measurements",
            format!("--device {machine}: described by a card, not by a manifest — nothing to fetch against\n  \
                     tried: {}", tried.join("; ")),
        ));
    };
    let ids: Vec<&str> = t
        .port(port)
        .map(|p| p.ids.iter().map(String::as_str).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return Err(refuse(
            "measurements",
            format!("the `{port}` port of `{}` declares no IDS to fetch", t.name),
        ));
    }
    //: ★one op (PLAN F-37): the measurements are assembled AND written by the data layer, in the
    //: layout asked for — the host does not build an `Overrides`, open sockets or serialise a bundle.
    //: ★★E-15 still holds: what comes back is LANDED FIRST (the op writes it), and the analysis then
    //: replays from the file — which is why `output` is the path this arm returns as its endpoint.
    let mut req = asm_request(
        args,
        &["shot", "time", "max_points", "slots", "select", "provider", "host", "port"],
    );
    req.set("device", machine.into()).ok();
    req.set("ids", Node::List(ids.iter().map(|s| Node::Str(s.to_string())).collect())).ok();
    //: the shot is this arm's own (the port resolved it), and `--mdsip` is this command's spelling
    //: of the server — both override whatever `asm_request` read off the shared flags
    req.set("shot", Node::Int(shot.parse::<i64>().map_err(|_| refuse("measurements", "shot wants an integer"))?)).ok();
    if let Some(s) = args.flag("mdsip") {
        req.set("server", s.into()).ok();
    }
    ensure_dir(out_dir)?;
    let file = "measurements.fyo.jsonld";
    let path = out_dir.join(file);
    req.set("output", path.display().to_string().into()).ok();
    req.set("layout", "fyo".into()).ok();
    let r = crate::data_ops::call("fetch", &req).map_err(|e| refuse("measurements", e))?;
    let failures: Vec<String> = r.get("failures").map(|v| v.as_str_list().iter().map(|s| s.to_string()).collect()).unwrap_or_default();
    if !failures.is_empty() {
        return Err(refuse(
            "measurements",
            format!(
                "the fetch of shot {shot} from {machine} failed: {}\n  tried: {}",
                failures.join("; "),
                tried.join("; ")
            ),
        ));
    }
    for n in r.get("notes").map(|v| v.as_str_list()).unwrap_or_default() {
        eprintln!("fy run: measurements: {n}");
    }
    //: ★★取回来的先落地再进门（E-15）：于是同一次分析可以离线重放。
    Ok(Measurements {
        endpoint: file.to_string(),
        from: format!("resolved:mdsip shot={shot} device={machine}"),
        bound: true,
    })
}

#[cfg(not(feature = "mdsip"))]
#[allow(clippy::too_many_arguments)]
fn fetch_measurements(
    _args: &Args,
    _t: &Template,
    _port: &str,
    _machine: &str,
    shot: &str,
    _time: Option<&str>,
    _out_dir: &Path,
    tried: &mut Vec<String>,
) -> Result<Measurements, Refusal> {
    Err(refuse(
        "measurements",
        format!(
            "shot {shot} did not resolve from the corpus, and this build has no MDSplus client \
             (feature `mdsip`)\n  tried: {}",
            tried.join("; ")
        ),
    ))
}

/// 这次运行要写哪种格式：`--format` 优先，否则计划的输出端口自己要的那种，
/// 都没有就 `jsonld`。★一处判定：`build` 拿它来**先问**这份构建写不写得了，
/// `execute` 拿它来写——两处若各判一次，某一天它们会给出不同的答案。
fn effective_format(args: &Args, plan: &Plan) -> String {
    let asked = plan.outputs.iter().find_map(|r| r.format_iri.clone());
    args.flag("format")
        .map(str::to_string)
        .or_else(|| {
            asked.map(|f| match f.as_str() {
                "fyo:ImasHdf5Format" | "imas_hdf5" => "imas-hdf5".to_string(),
                other if other.ends_with("ImasHdf5Format") => "imas-hdf5".to_string(),
                other if other.ends_with("ld+json") => "jsonld".to_string(),
                other => other.to_string(),
            })
        })
        .unwrap_or_else(|| "jsonld".into())
        .to_ascii_lowercase()
}

/// 这份构建写得了这种格式吗（`hdf5` / `netcdf` 是编译期特性）。
///
/// ★★**先问，别写到一半才发现**（`FYL-SDD-02` B-1 的同一条姿态）。实测过反面：
/// 一份不带 `hdf5` 特性的 `fy` 跑 `evolve-iter-15ma`（它的输出端口要 IMAS HDF5）
/// 会**先把内核跑完**，再在写第一个数据集时以 `exit 2` 停住——那个码在本篇里的
/// 意思是「语法错，没有记录」，而这里既不是语法错、又已经算出了结果。
/// 现在它是合成阶段的一次按名拒绝：退 1、落记录、说清楚换什么。
fn writable(format: &str) -> Result<(), String> {
    let (need, have) = match format {
        "jsonld" | "json" => return Ok(()),
        "hdf5" | "h5" => ("hdf5", cfg!(feature = "hdf5")),
        "netcdf" | "nc" => ("netcdf", cfg!(feature = "netcdf")),
        "imas-hdf5" | "imas" => ("hdf5", cfg!(feature = "hdf5")),
        other => {
            return Err(format!(
                "unknown format `{other}` — one of jsonld, hdf5, netcdf, imas-hdf5"
            ))
        }
    };
    if have {
        return Ok(());
    }
    Err(format!(
        "this build cannot write `{format}`: it was compiled without the `{need}` feature.\n           Either rebuild with it (`bash build.sh --exe`, or `--static` on a machine \n           without libhdf5 / libnetcdf), or ask for a format it has: --format jsonld"
    ))
}

// ───────────────────────────── 记录目录 ─────────────────────────────

fn ensure_dir(dir: &Path) -> Result<(), Refusal> {
    std::fs::create_dir_all(dir).map_err(|e| refuse("compose", format!("{}: {e}", dir.display())))
}

fn copy_into(src: &Path, out_dir: &Path, tag: &str) -> Result<String, Refusal> {
    ensure_dir(out_dir)?;
    let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("jsonld");
    let name = format!("{tag}.{ext}");
    std::fs::copy(src, out_dir.join(&name))
        .map_err(|e| refuse("compose", format!("{}: {e}", src.display())))?;
    Ok(name)
}

fn write_text(path: &Path, text: &str) -> (String, usize) {
    if let Err(e) = std::fs::write(path, text) {
        eprintln!("fy run: {}: {e}", path.display());
        std::process::exit(2);
    }
    (crate::checksum::sha256_hex(text.as_bytes()), text.len())
}

// ───────────────────────────── 合成 ─────────────────────────────

/// 模板 → 装置 → 预设 → `--plan` → 命令行 → 端口（E-13）。
fn build(args: &Args, target: &Target, out_dir: &Path, dry: bool,
         grid: Option<(&str, &str, &str, &str)>) -> Result<(Plan, Prov, PathBuf, Option<DeviceDoc>), Refusal> {
    let mut docs: Vec<(Source, Node)> = Vec::new();
    let base;
    let mut l1_mode: Option<crate::l1_config::Mode> = None;
    let mut l1_device: Option<DeviceDoc> = None;

    match target {
        Target::Scenario { template, .. } => {
            let text = json::to_string(&template.node, true);
            let path = template.path.clone().unwrap_or_else(|| PathBuf::from(format!("scenario/{}", template.name)));
            base = path.parent().map(Path::to_path_buf).unwrap_or_default();
            docs.push((
                Source {
                    path,
                    id: Some(format!("scenario/{}", template.name)),
                    sha256: crate::checksum::sha256_hex(text.as_bytes()),
                    bytes: text.len(),
                },
                template.node.clone(),
            ));
        }
        Target::Plans { paths, .. } => {
            for p in paths {
                let d = case::read_source(p).map_err(|e| refuse("compose", e.0))?;
                docs.push(d);
            }
            base = paths[0].parent().map(Path::to_path_buf).unwrap_or_default();
        }
        Target::L1 { config, path } => {
            if args.flag("preset").is_some() || !args.all("plan").is_empty() {
                return Err(refuse(
                    "compose",
                    "L0/L1 configs cannot be combined with --preset or --plan (use L2 JSON-LD plans instead)",
                ));
            }
            if matches!(
                config.mode,
                crate::l1_config::Mode::ZeroDDesign | crate::l1_config::Mode::OneFiveDEvolve
            ) && args.flag("time").is_some()
            {
                return Err(refuse(
                    "compose",
                    format!(
                        "L1 mode `{}` uses `--t_start_s` / `--t_end_s` [s], not `--time`",
                        config.mode.as_str()
                    ),
                ));
            }
            if config.mode != crate::l1_config::Mode::Reconstruct && args.flag("input").is_some() {
                return Err(refuse(
                    "compose",
                    format!(
                        "--input is only supported for `reconstruct` mode or templates with a primary port, not `{}`",
                        config.mode.as_str()
                    ),
                ));
            }
            let mut cfg = config.clone();
            if let Some(dev_override) = args.flag("device") {
                cfg.device = dev_override.to_string();
            }
            let open: Vec<OpenArg> = args.open.iter().filter(|o| !is_device_arg(o)).cloned().collect();
            crate::l1_config::apply_cli_overrides(&mut cfg, &open)
                .map_err(|e| refuse("compose", e))?;
            if let Some((n1, v1, n2, v2)) = grid {
                let grid_open = vec![
                    OpenArg {
                        key: n1.to_string(),
                        value: Some(v1.to_string()),
                        spelling: super::Spelling::Bare,
                    },
                    OpenArg {
                        key: n2.to_string(),
                        value: Some(v2.to_string()),
                        spelling: super::Spelling::Bare,
                    },
                ];
                crate::l1_config::apply_cli_overrides(&mut cfg, &grid_open)
                    .map_err(|e| refuse("compose", e))?;
            }
            if cfg.mode == crate::l1_config::Mode::Reconstruct {
                if let Some(inp) = args.flag("input") {
                    cfg.reconstruct.observations = Some(inp.to_string());
                }
                if let Some(sh) = args.flag("shot") {
                    let shot_i = sh
                        .parse::<i64>()
                        .map_err(|_| refuse("compose", "shot is not an integer"))?;
                    cfg.reconstruct.shot = Some(shot_i);
                }
            }
            let d = load_device(args, None, &cfg.device, out_dir, dry)?;
            let compiled = crate::l1_config::compile_to_plan_node(&cfg, &d.node)
                .map_err(|e| refuse("compose", e))?;
            let text = json::to_string(&compiled, true);
            let src_path = path
                .clone()
                .unwrap_or_else(|| PathBuf::from(format!("l1/{}", cfg.mode.as_str())));
            base = path
                .as_deref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
                .unwrap_or_default();
            docs.push((
                Source {
                    path: src_path,
                    id: Some(format!("l1/{}", cfg.mode.as_str())),
                    sha256: crate::checksum::sha256_hex(text.as_bytes()),
                    bytes: text.len(),
                },
                compiled,
            ));
            l1_mode = Some(cfg.mode);
            l1_device = Some(d);
        }
    }
    let template_layers = docs.len();

    if let Some(name) = args.flag("preset") {
        let doc = if looks_like_path(name) {
            case::read_source(Path::new(name)).map_err(|e| refuse("compose", e.0))?
        } else {
            let Some(p) = corpus::preset(name) else {
                let names: Vec<String> = corpus::presets().into_iter().map(|d| d.name).collect();
                let near = corpus::nearest(name, &names, 3);
                let hint = if near.is_empty() {
                    "`fy list presets` lists them".to_string()
                } else {
                    format!("did you mean {}?", near.join(", "))
                };
                return Err(refuse("compose", format!("--preset {name}: no preset by that name — {hint}")));
            };
            let path = p.path.clone().unwrap_or_default();
            case::read_source(&path).map_err(|e| refuse("compose", e.0))?
        };
        docs.push(doc);
    }
    for p in args.all("plan") {
        docs.push(case::read_source(Path::new(p)).map_err(|e| refuse("compose", e.0))?);
    }

    let mut plan = case::compose(docs).map_err(|e| refuse("compose", e.0))?;
    if let Some(c) = args.flag("code") {
        plan.code = c.to_string();
    }

    //: 来源账：合成把每个值标了「第几份文档」，这里翻成一句读得懂的话。
    let mut prov = Prov::default();
    for s in &plan.settings {
        let from = match s.from {
            Some(i) if i < template_layers => match target {
                Target::Scenario { template, .. } => format!("template:{}", template.name),
                Target::Plans { .. } => format!("plan:{}", plan.sources[i].path.display()),
                Target::L1 { config, .. } => format!("l1:{}", config.mode.as_str()),
            },
            Some(i) => {
                let path = plan.sources[i].path.display().to_string();
                if args.flag("preset").is_some() && i == template_layers {
                    format!("preset:{path}")
                } else {
                    format!("plan:{path}")
                }
            }
            None => "cli".into(),
        };
        prov.set(&s.name.clone(), from);
    }

    //: 装置：整份文档绑端口，`from_device` 表给缺省（E-14）
    let mut device = None;
    if let Some(d) = l1_device {
        prov.set("__port_device", format!("device:{}@{}", d.id, d.root));
        device = Some(d);
    } else if let Some(spec) = args.flag("device") {
        let d = load_device(args, target.template(), spec, out_dir, dry)?;
        if let Some(t) = target.template() {
            apply_device_defaults(&mut plan, &mut prov, t, &d);
            if t.port("device").is_some() {
                plan.bind_override(&format!("device={}", d.file)).map_err(|e| refuse("compose", e.0))?;
                prov.set("__port_device", format!("device:{}@{}", d.id, d.root));
            }
        } else {
            plan.bind_override(&format!("device={}", d.file)).map_err(|e| refuse("compose", e.0))?;
        }
        device = Some(d);
    }

    //: ★★**续跑：一层，落在装置之后、命令行之前**（`FYL-SDD-05` U-19 / G-4；
    //: `FYL-REPORT-07` R-1）。它是一层合成，不是一种模式——所以它守 E-13 的次序：
    //: 上一次交出的状态可以被命令行上显式写的同名参数盖掉（想从同一个断点换一个
    //: dt 重跑，就该能直接写 `dt_start=…`），而它自己盖得过预设与装置缺省。
    //: ★内核身份在这里判（S-6）：不是同一份字节就**按名拒绝**，除非显式放行，
    //: 而放行要写进新记录（下面那一句 `prov.set`，它随 `fylite:from` 落进 plan.jsonld）。
    if let Some(spec) = args.flag("resume-from") {
        let (carried, base) = crate::resume::read(Path::new(spec))
            .map_err(|m| refuse("compose", m))?;
        //: 内核还没装上（装内核在解析之后），所以这里比的是**记录里写的**与
        //: 本次将要用的那一份的指纹：后者由 `--kernel` 或链接进来的那一份决定。
        //: 取不到就说取不到——不猜、也不放行。
        let loaded = Kernel::load(args.flag("kernel").map(Path::new))
            .map_err(|e| refuse("compose", e.message))?;
        let now = if loaded.path == Path::new("<linked>") || loaded.path == Path::new("<in-process>") {
            Kernel::linked_fingerprint().and_then(|j| {
                json::parse(j).ok().and_then(|n| {
                    n.get("sha256").and_then(Node::as_str).map(str::to_string)
                })
            })
        } else {
            Some(crate::checksum::sha256_hex(&std::fs::read(&loaded.path)
                .map_err(|e| refuse("compose", format!("cannot identify resume kernel: {e}")))?))
        };
        let file = if Path::new(spec).is_dir() { Path::new(spec).join("record.jsonld") }
                   else { PathBuf::from(spec) };
        let rec_node = std::fs::read_to_string(&file).ok()
            .and_then(|t| json::parse(&t).ok())
            .unwrap_or(Node::Null);
        match crate::resume::same_kernel(&rec_node, now.as_deref()) {
            Ok(()) => {}
            Err(why) if args.has("allow-kernel-drift") => {
                prov.set("__resume_kernel_drift", format!("allowed: {why}"));
                eprintln!("fy run: --allow-kernel-drift: {why}");
            }
            Err(why) => return Err(refuse("compose", format!("--resume-from {spec}: {why}"))),
        }
        //: ★★**判据是内核的声明面，不是模板的词表**——第二次量到同一件事。模板的
        //: `fylite:vocabulary` 是**语料用过的名字**（`tools/make-scenario-templates.py`
        //: 从语料的 `code/<x>#<名>` IRI 逐条取），而没有一条语料设过 `t_start`：于是
        //: 按模板筛的那一版把交接的标量全丢了，内核照样跑，只是「resumed at t = 0 s」
        //: ——**一个不报错的错**，正是这一族缺陷里最贵的那种。
        //: 名字的合法性已经在 `resume::carried_as` 里判过了（它只交出内核声明过的
        //: 参数名），这里再按模板筛一次只会筛掉真的。
        //: ★★滞后量交不过去时**按名拒绝**（`resume::lag_carried` 抬头有那个数）。
        //: 显式放行就把内核自己的那个词打开：`lag_reset = 1`（「the resumed block has
        //: no lagged flux / conductivity: the state was remapped」），并写进记录——
        //: 一个一半按旧态、一半从零起的数，是关于这次运行的事实。
        //: ★★滞后量交不过去时，**把这件事告诉内核**，而不是让它以为自己拿到了
        //: 一份完整的态。`lag_reset` 是内核**自己**为这个情形准备的词（「the resumed
        //: block has no lagged flux / conductivity: the state was remapped」），所以
        //: 这里不是近似，是**如实**：首步不加欧姆项，而不是拿三条零数组当上一块的
        //: 结果用。判据与代价见 `resume::lag_carried` 抬头。
        //: ★第一版在这里**拒绝**，而那是错的：实测常数闭合那一档 `exch_prev_out`
        //: 也非零，却逐位相同——非零不等于起作用，于是那一版把一次完全正确的续跑
        //: 判红了。判据要么是内核的（它才知道用不用得上），要么就别装作是判据。
        match crate::resume::lag_carried(&carried, &base) {
            Ok(()) => {}
            Err(why) if args.has("allow-lag-reset") => {
                set(&mut plan, &mut prov, "lag_reset", Node::Int(1), "resume:lag-reset");
                prov.set("__resume_lag_reset", format!("allowed: {why}"));
                if !args.has("quiet") {
                    eprintln!("fy run: --allow-lag-reset: {why}");
                }
            }
            Err(why) => {
                return Err(refuse(
                    "compose",
                    format!(
                        "--resume-from {spec}: {why}; pass --allow-lag-reset to reset lagged arrays explicitly"
                    ),
                ));
            }
        }
        for (name, value) in &carried.settings {
            set(&mut plan, &mut prov, name, Node::Float(*value), "resume");
        }
        //: ★★**不按模板的端口表筛**，这一条是量出来的：`fylite:ports` 记的是**用户**
        //: 要给的那几个口（evolve 模板只有一个 `device`），而交接单里的文档是**内核
        //: 自己交出来、自己读回去**的（`core_profiles` / `equilibrium`）——它们从来
        //: 不在那张表上。按那张表筛的第一版因此一份都没绑，而内核随后按名拒绝：
        //: 「`resume` 是开的，但要续的电子温度没有绑在 core_profiles/profiles_1d 下」。
        //: ★这也是 `-17` G-7 那条缺口的一个侧面：模板的 `fylite:ports` 不是代码的
        //: 端口声明（`spo:Code.declares_port` 才是），两者今天不是一件事。
        for (port, uri) in &carried.documents {
            let path = if Path::new(uri).is_absolute() { PathBuf::from(uri) } else { base.join(uri) };
            plan.bind_override(&format!("{port}={}", path.display()))
                .map_err(|e| refuse("compose", e.0))?;
            prov.set(&format!("__port_{port}"), format!("resume:{spec}"));
        }
        set(&mut plan, &mut prov, "resume", Node::Int(1), "resume");
        prov.set("__resume", spec.to_string());
    }

    //: ★`measurement_chain=` names the chain a DEVICE is resolved in, taken by `load_device` above —
    //: not a parameter of the code, so the template never sees it; without a device it would be
    //: silently unused, so that is refused
    if device.is_none() && chain_arg(args).is_some() {
        return Err(refuse("compose", "measurement_chain= names the chain a device is resolved in, and no --device was given"));
    }
    if l1_mode.is_none() {
        let open: Vec<OpenArg> = args.open.iter().filter(|o| !is_device_arg(o)).cloned().collect();

        //: 命令行：开关先展开，显式参数后落（E-18）
        apply_open(&mut plan, &mut prov, target.template(), &open)?;

        //: ★SCN-2 批三：二维扫描的格值走**同一条**校验与按名拒绝的路（`apply_param`），
        //: 落在命令行层之后、端口绑定之前；来源账标 `grid`，一格的值不会与另一层混淆。
        if let Some((n1, v1, n2, v2)) = grid {
            apply_param(&mut plan, &mut prov, target.template(), n1, v1, "grid")?;
            apply_param(&mut plan, &mut prov, target.template(), n2, v2, "grid")?;
        }
    }

    //: 通用参数：`shot` / `time` 由固定选项承载，模板声明它收才落进计划；不收则显式报错，不再静默丢弃
    let fast_pulse = matches!(plan.bar().as_str(), "fast_pulse" | "universal_pulse");
    let reconstruct_l1 = l1_mode == Some(crate::l1_config::Mode::Reconstruct);
    let effective_template = target.template();
    for name in ["shot", "time"] {
        let Some(v) = args.flag(name) else { continue };
        if fast_pulse && name == "shot" {
            continue; // The discharge subject carries the Fast pulse's shot.
        }
        let takes = effective_template.map(|t| t.takes_common(name)).unwrap_or(true);
        if !takes {
            let used_for_primary = effective_template.and_then(|t| t.primary_port()).is_some()
                || (name == "shot" && device.is_some());
            if used_for_primary {
                continue;
            }
            if let Some(t) = effective_template {
                let mut known = t.common.clone();
                known.extend(t.known_names());
                return Err(refuse(
                    "compose",
                    format!(
                        "{}: `--{name}` is not declared in `fylite:common` ({:?}); supported parameters: {}",
                        t.name,
                        t.common,
                        known.join(", ")
                    ),
                ));
            }
        }
        let node = if name == "shot" {
            v.parse::<i64>().map(Node::Int).unwrap_or_else(|_| Node::Str(v.to_string()))
        } else {
            Node::Str(v.to_string())
        };
        set(&mut plan, &mut prov, name, node, "cli");
    }

    //: 端口：`--input` 绑主端口，`--bind` 绑其余；测量三级解析（E-15）
    for b in args.all("bind") {
        plan.bind_override(b).map_err(|e| refuse("compose", e.0))?;
    }
    let bound: Vec<String> = args
        .all("bind")
        .iter()
        .filter_map(|b| b.split_once('=').map(|(p, _)| p.to_string()))
        .collect();
    if let Some(t) = effective_template {
        if let Some(port) = t.primary_port() {
            let name = port.name.clone();
            let already_bound = plan.inputs.iter().any(|binding| binding.port == name
                && (binding.inline.is_some() || binding.endpoint.is_some()));
            // An explicit plan binding already supplies the primary input.
            // --input still overrides it; template auto-resolution is only
            // needed when that binding is absent.
            if !bound.contains(&name) && (!already_bound || args.flag("input").is_some()) && !reconstruct_l1 {
                let need_input = args.flag("input").is_some()
                    || args.flag("shot").is_some()
                    || !port.optional;
                if need_input {
                    match resolve_measurements(args, t, &name, args.flag("device"), out_dir, dry) {
                        Ok(m) => {
                            if m.bound {
                                plan.bind_override(&format!("{name}={}", m.endpoint))
                                    .map_err(|e| refuse("compose", e.0))?;
                            }
                            prov.set(&format!("__port_{name}"), m.from);
                        }
                        //: ★★`--dry-run` 下解析不到**不是拒绝，是一行输出**。这条命令
                        //: 回答的是「会发生什么」，而「这个端口今天绑不上，因为…」正是
                        //: 要回答的一部分——要求先把每个输入备齐才肯给出计划，恰好
                        //: 取消了先看一眼的用处。真跑的那一次照旧拒绝。
                        Err(r) if dry => {
                            prov.set(
                                &format!("__port_{name}"),
                                format!("unresolved ({}): {}", r.stage, r.message.lines().next().unwrap_or("")),
                            );
                        }
                        Err(r) => return Err(r),
                    }
                }
            } else if reconstruct_l1 && !bound.contains(&name) && !already_bound {
                let dev_hint = args.flag("device").or_else(|| device.as_ref().map(|d| d.id.as_str()));
                match resolve_measurements(args, t, &name, dev_hint, out_dir, dry) {
                    Ok(m) => {
                        if m.bound {
                            plan.bind_override(&format!("{name}={}", m.endpoint))
                                .map_err(|e| refuse("compose", e.0))?;
                        }
                        prov.set(&format!("__port_{name}"), m.from);
                    }
                    Err(r) if dry => {
                        prov.set(
                            &format!("__port_{name}"),
                            format!("unresolved ({}): {}", r.stage, r.message.lines().next().unwrap_or("")),
                        );
                    }
                    Err(r) => return Err(r),
                }
            }
        }
    } else if l1_mode.is_none() {
        if let Some(f) = args.flag("input") {
            return Err(refuse(
                "compose",
                format!("--input {f}: these plans resolve to no template, so there is no primary port \
                         to bind it to — name the port with --bind <port>={f}"),
            ));
        }
    }

    //: ★★the book rule, checked once both halves are bound (see `check_channel_order`)
    if let (Some(d), Some(t)) = (&device, target.template()) {
        if let Some(port) = t.primary_port() {
            check_channel_order(d, &plan, &port.name, out_dir)?;
        }
    }

    if let Some(shot) = args.flag("shot") {
        let shot = shot.parse::<i64>().map_err(|_| refuse("compose", "shot is not an integer"))?;
        let discharge = plan.discharge.get_or_insert_with(Node::map);
        if fast_pulse
            && discharge
                .get("pulse_number")
                .is_some_and(|declared| declared.as_i64() != Some(shot))
        {
            return Err(refuse("compose", "--shot differs from about_discharge/pulse_number"));
        }
        if let Node::Str(id) = discharge {
            let mut node = Node::map();
            node.set("id", id.clone().into()).ok();
            *discharge = node;
        }
        discharge.set("pulse_number", Node::Int(shot)).map_err(|e| refuse("compose", format!("about_discharge: {e:?}")))?;
    }
    Ok((plan, prov, base, device))
}

// ───────────────────────────── 出口 ─────────────────────────────

/// `run` 的全部（`args.command == ["run"]`）。
pub fn run(args: &Args) {
    //: a closed pipe ends a listing, it is not a panic (`| head`)
    unsafe { signal(13, 0) };
    super::apply_facts(args);
    match args.word(1) {
        "design" => {
            super::design::run(args);
            return;
        }
        "eq" => {
            super::eq::run(args);
            return;
        }
        "pulse" => {
            super::pulse::run(args);
            return;
        }
        "op" | "plan" | "resume" | "inspect" => {
            super::workflow::run(args);
            return;
        }
        _ => {}
    }
    apply_cases(args);

    let targets = args.all("target");
    if args.flag("spec").is_some()
        || targets.as_slice() == ["-"]
        || (targets.len() == 1 && targets[0].starts_with("builtin:"))
        || (targets.is_empty() && !std::io::stdin().is_terminal())
    {
        let loaded =
            super::workflow::load_workflow_input(args, "target").unwrap_or_else(|e| die(&e));
        super::workflow::execute_loaded_workflow(loaded, args);
        return;
    }
    if targets.is_empty() {
        die("give a <file|mode>, -c/--spec <spec>, or `-` (stdin)");
    }
    if targets.len() == 1 && looks_like_path(targets[0]) && !targets[0].ends_with(".toml") {
        if let Ok(loaded) = super::workflow::load_workflow_input(args, "target") {
            if super::workflow::is_workflow_or_operator_doc(&loaded.doc) {
                super::workflow::execute_loaded_workflow(loaded, args);
                return;
            }
        }
    }

    //: ★★SCN-2 批三（2026-10-05）：两个显式参数轴的扫描。放在最前——它复用
    //: 下面每一条合成/运行的路，只是把一个计划在格点上跑 N 次、逐格落记录，
    //: 再把逐格结果收进 scan.jsonld。不是优化器：没有搜索、没有目标函数。
    if !args.all("grid").is_empty() {
        run_grid(args);
        return;
    }

    //: ★a STEPPED scenario — one document whose `has_occurrent_part` (or
    //: `fylite:steps`) lists the steps, each with its own code, parameters and
    //: inline documents (`tools/export-case-scenario.py` writes one): the chain
    //: runs whole through `case::run_steps`, the record and every step's record
    //: beside it.  Nothing to resolve, nothing to fetch: the file is the run.
    if let Some((path, node, steps)) = stepped_target(args) {
        run_stepped(args, &path, &node, &steps);
        return;
    }

    let mut target = resolve_target(args);
    //: 计划文件形：模板由合成后计划的 code 末段反查——查得到就校验，查不到就透传。
    if let Target::Plans { paths, template } = &mut target {
        if let Ok(docs) = paths.iter().map(|p| case::read_source(p)).collect::<Result<Vec<_>, _>>() {
            if let Ok(p) = case::compose(docs) {
                *template = corpus::template(&p.bar());
            }
        }
    }

    let dry = args.has("dry-run");
    let record_dir = record_dir(args, &target);
    //: ★dry-run 不写任何东西，所以它也不需要一个输出目录——`load_device` 与
    //: 测量解析在这一档都只读。
    let out_dir = record_dir.clone();

    let built = build(args, &target, &out_dir, dry, None);
    let (plan, prov, base, device) = match built {
        Ok(x) => x,
        Err(r) => {
            //: 合成之前的拒绝落不了记录（还没有计划）；合成之后的由 `execute` 落。
            eprintln!("fy run: [{}] {}", r.stage, r.message);
            std::process::exit(1);
        }
    };

    let mut node = plan.to_node();
    stamp(&mut node, &prov);

    if dry {
        if args.has("json") {
            println!("{}", json::to_string(&node, true));
        } else {
            print_dry(args, &target, &plan, &prov, device.as_ref(), &record_dir);
        }
        return;
    }
    execute(args, &target, plan, node, &prov, &base, &record_dir, None);
}

// ───────────────────────────── 二维扫描（SCN-2 批三，2026-10-05） ─────────────────────────────

/// One scan axis: a parameter name and the explicit values to walk.
#[derive(Debug)]
struct GridAxis {
    name: String,
    values: Vec<String>,
}

/// `--grid NAME=V1,V2,...`, exactly twice, → two axes.  Pure; the tests below pin it.
fn parse_grid(specs: &[&str]) -> Result<[GridAxis; 2], String> {
    if specs.len() != 2 {
        return Err(format!("--grid takes exactly two axes, got {}; each is NAME=V1,V2,...", specs.len()));
    }
    let mut axes: Vec<GridAxis> = Vec::new();
    for s in specs {
        let Some((name, list)) = s.split_once('=') else {
            return Err(format!("--grid {s}: expected NAME=V1,V2,..."));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("--grid {s}: the axis has no name"));
        }
        let values: Vec<String> = list.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect();
        if values.is_empty() {
            return Err(format!("--grid {s}: no values"));
        }
        axes.push(GridAxis { name: name.to_string(), values });
    }
    if axes[0].name == axes[1].name {
        return Err(format!("--grid: both axes are `{}`", axes[0].name));
    }
    Ok([axes.remove(0), axes.remove(0)])
}

/// The 2-D scan: an explicit grid of two parameter values, the same composition and
/// the same door at every cell, one record per cell and one summary (`scan.jsonld`).
///
/// ★What it is NOT: an optimiser.  No search, no objective, no convergence — the
/// caller draws the grid and reads the map.  Per-cell PHYSICS judgement stays in
/// each cell's own record (its code's criteria); the summary states only what each
/// cell's RUN did: `succeeded` · `rejected` (the door said no, with stage and
/// message) · `failed` (the run ended failed) · `unknown` (no record at all — the
/// cell's composition was refused before a run could start).  The feasible region
/// IS the succeeded set; a refused cell is scan content, not a scan failure.
fn run_grid(args: &Args) {
    let specs = args.all("grid");
    let axes = match parse_grid(&specs) {
        Ok(a) => a,
        Err(e) => { eprintln!("fy run: {e}"); std::process::exit(2); }
    };
    if args.has("json") {
        eprintln!("fy run: --grid writes one record per cell; --json has no single record to print — drop `--json`");
        std::process::exit(2);
    }
    if stepped_target(args).is_some() {
        eprintln!("fy run: --grid does not apply to a stepped scenario (its steps define the sequence)");
        std::process::exit(2);
    }
    for a in &axes {
        if args.open.iter().any(|o| o.key == a.name) {
            eprintln!("fy run: --grid {}: the same parameter is also set on the command line — drop one", a.name);
            std::process::exit(2);
        }
    }

    let mut target = resolve_target(args);
    if let Target::Plans { paths, template } = &mut target {
        if let Ok(docs) = paths.iter().map(|p| case::read_source(p)).collect::<Result<Vec<_>, _>>() {
            if let Ok(p) = case::compose(docs) {
                *template = corpus::template(&p.bar());
            }
        }
    }
    let scan_dir = record_dir(args, &target);
    let (n1, n2) = (&axes[0], &axes[1]);
    let quiet = args.has("quiet");
    let n_cells = n1.values.len() * n2.values.len();

    if !quiet {
        println!("grid  {}={} × {}={}  ({} cells)", n1.name, n1.values.join(","), n2.name, n2.values.join(","), n_cells);
    }
    if args.has("dry-run") {
        for (i, v1) in n1.values.iter().enumerate() {
            for (j, v2) in n2.values.iter().enumerate() {
                println!("  r{i}c{j}  {}={v1}  {}={v2}", n1.name, n2.name);
            }
        }
        //: 首格照常合成一遍并打出来：参数表与来源账一次看全（干跑不写盘、不装内核）。
        let first = scan_dir.join("cell-r0-c0");
        match build(args, &target, &first, true, Some((&n1.name, &n1.values[0], &n2.name, &n2.values[0]))) {
            Ok((plan, prov, _base, device)) => print_dry(args, &target, &plan, &prov, device.as_ref(), &first),
            Err(r) => { eprintln!("fy run: [{}] {}", r.stage, r.message); std::process::exit(2); }
        }
        return;
    }

    //: 先合第一格：轴名/轴值本身不对（未知参数、越界值、开关当轴）在跑之前就拒掉，
    //: 不留半张扫描。
    if let Err(r) = build(args, &target, &scan_dir.join("cell-r0-c0"), false,
                          Some((&n1.name, &n1.values[0], &n2.name, &n2.values[0]))) {
        eprintln!("fy run: [{}] {}", r.stage, r.message);
        std::process::exit(2);
    }

    let (_s0, started_at) = case::now_iso();
    let mut cell_nodes: Vec<Node> = Vec::new();
    let (mut n_ok, mut n_rej, mut n_fail, mut n_unk) = (0usize, 0usize, 0usize, 0usize);
    for (i, v1) in n1.values.iter().enumerate() {
        for (j, v2) in n2.values.iter().enumerate() {
            let dir = scan_dir.join(format!("cell-r{i}-c{j}"));
            let rel = format!("cell-r{i}-c{j}/record.jsonld");
            let built = build(args, &target, &dir, false, Some((&n1.name, v1, &n2.name, v2)));
            let (state, stage, message, outputs): (&str, Option<String>, Option<String>, Vec<(String, f64)>) = match built {
                Ok((plan, prov, base, _device)) => {
                    let mut node = plan.to_node();
                    stamp(&mut node, &prov);
                    let state = execute(args, &target, plan, node, &prov, &base, &dir, Some(&format!("r{i}c{j}")));
                    let (stage, message, outputs) = read_cell(&dir);
                    (state, stage, message, outputs)
                }
                //: 连记录都没有：合成阶段就拒了。未知——不说它可行，也不说它不可行。
                Err(r) => ("unknown", Some(r.stage.to_string()), Some(r.message), Vec::new()),
            };
            match state {
                "succeeded" => n_ok += 1,
                "rejected" => n_rej += 1,
                "unknown" => n_unk += 1,
                _ => n_fail += 1,
            }
            if !quiet {
                let extra = match (&stage, &message) {
                    (Some(st), Some(msg)) => format!("  [{st}] {msg}"),
                    _ => String::new(),
                };
                println!("  r{i}c{j}  {}={v1}  {}={v2}  {state}{extra}", n1.name, n2.name);
            }
            cell_nodes.push(cell_node(i, j, v1, v2, state, stage, message, &rel, &outputs));
        }
    }

    // ---- the summary ----
    let (_s1, ended_at) = case::now_iso();
    let mut root = Map::new();
    let mut ctx = Map::new();
    ctx.insert("@version", Node::Float(1.1));
    ctx.insert("fyo", case::FYO.into());
    ctx.insert("spo", case::SPO.into());
    ctx.insert("fylite", "urn:fylite:".into());
    ctx.insert("id", "@id".into());
    ctx.insert("type", "@type".into());
    root.insert("@context", Node::Map(ctx));
    root.insert("id", format!("scan/{}", started_at.replace([':', '-'], "")).into());
    root.insert("type", "spo:ComputationRecord".into());
    root.insert("title", format!("2-axis scan: {}", target.tag()).into());
    root.insert("comment", "★逐格三态：succeeded = 该格跑完；rejected = 门/装配按名拒绝（stage·message 随格）；failed = 运行结束为 failed；unknown = 该格没有记录（合成阶段被拒，message 给出原因）。可行域 = succeeded 的格子；物理可行性读各格记录自己的 findings——本扫描不判物理，只如实记录逐格结果。 Each cell's own record carries its code's criteria; this summary judges no physics.".into());
    root.insert("started_at", started_at.into());
    root.insert("ended_at", ended_at.into());
    let axis_node = |a: &GridAxis| {
        let mut m = Map::new();
        m.insert("name", a.name.clone().into());
        m.insert("values", Node::List(a.values.iter().map(|v| Node::Str(v.clone())).collect()));
        Node::Map(m)
    };
    root.insert("fylite:axes", Node::List(vec![axis_node(n1), axis_node(n2)]));
    root.insert("fylite:cells", Node::List(cell_nodes));
    let mut counts = Map::new();
    counts.insert("succeeded", Node::Int(n_ok as i64));
    counts.insert("rejected", Node::Int(n_rej as i64));
    counts.insert("failed", Node::Int(n_fail as i64));
    counts.insert("unknown", Node::Int(n_unk as i64));
    root.insert("fylite:counts", Node::Map(counts));
    let text = json::to_string(&Node::Map(root), true) + "\n";
    write_text(&scan_dir.join("scan.jsonld"), &text);

    println!("  counts: succeeded {n_ok} · rejected {n_rej} · failed {n_fail} · unknown {n_unk}");
    println!("  scan: {}", scan_dir.join("scan.jsonld").display());
    //: 一格记录都没落下 = 这张扫描没跑起来（全部 unknown），退 1；否则 0——被拒的格子
    //: 是扫描的内容，不是扫描的失败。
    if n_ok + n_rej + n_fail == 0 {
        std::process::exit(1);
    }
}

/// What a cell's record says: the refusal (stage, message), and its scalar outputs.
fn read_cell(dir: &Path) -> (Option<String>, Option<String>, Vec<(String, f64)>) {
    let Ok(text) = std::fs::read_to_string(dir.join("record.jsonld")) else { return (None, None, Vec::new()); };
    let Ok(node) = json::parse(&text) else { return (None, None, Vec::new()); };
    let stage = node.get("fylite:refusal_stage").and_then(Node::as_str).map(str::to_string);
    let message = node.get("comment").and_then(first_string);
    let mut outputs = Vec::new();
    if let Some(list) = node.get("inputs").and_then(Node::as_list) {
        for b in list {
            let Some(m) = b.as_map() else { continue };
            let Some(pm) = m.get("binds_port").and_then(Node::as_map) else { continue };
            if pm.get("port_direction").and_then(Node::as_str) != Some("output") { continue; }
            let Some(name) = pm.get("port_name").and_then(Node::as_str) else { continue };
            if let Some(v) = m.get("bound_to").and_then(Node::as_map)
                .and_then(|t| t.get("numeric_value")).and_then(Node::as_f64) {
                outputs.push((name.to_string(), v));
            }
        }
    }
    (stage, message, outputs)
}

/// The first string of a value, whichever way an array parsed: the document tree keeps a
/// `Node::List` (objects inside) and a `Node::Array` (uniform scalars) apart, and the
/// reader of a `comment` must not care which one the parser chose.
fn first_string(n: &Node) -> Option<String> {
    match n {
        Node::List(l) => l.first().and_then(Node::as_str).map(str::to_string),
        Node::Array(a) => match &a.data {
            ArrayData::Str(v) => v.first().cloned(),
            _ => None,
        },
        Node::Str(s) => Some(s.clone()),
        _ => None,
    }
}

/// One `fylite:cells` entry.
#[allow(clippy::too_many_arguments)]
fn cell_node(i: usize, j: usize, v1: &str, v2: &str, state: &str,
             stage: Option<String>, message: Option<String>, record: &str,
             outputs: &[(String, f64)]) -> Node {
    let mut m = Map::new();
    m.insert("r", Node::Int(i as i64));
    m.insert("c", Node::Int(j as i64));
    m.insert("values", Node::List(vec![Node::Str(v1.to_string()), Node::Str(v2.to_string())]));
    m.insert("state", Node::Str(state.to_string()));
    if let Some(s) = stage { m.insert("stage", Node::Str(s)); }
    if let Some(msg) = message { m.insert("message", Node::Str(msg)); }
    if state != "unknown" { m.insert("record", Node::Str(record.to_string())); }
    if !outputs.is_empty() {
        let mut o = Map::new();
        for (k, v) in outputs { o.insert(k.clone(), Node::Float(*v)); }
        m.insert("fylite:outputs", Node::Map(o));
    }
    Node::Map(m)
}

/// The one positional path whose document carries steps, or nothing.
fn stepped_target(args: &Args) -> Option<(PathBuf, Node, Vec<Node>)> {
    let targets = args.all("target");
    if targets.len() != 1 || !looks_like_path(targets[0]) {
        return None;
    }
    let path = PathBuf::from(targets[0]);
    let (_src, node) = case::read_source(&path).ok()?;
    let steps = match case::workflow_steps_of(&node) {
        Ok(Some(steps)) => steps,
        Ok(None) => return None,
        Err(e) => {
            eprintln!("fy run: {e}");
            std::process::exit(1);
        }
    };
    Some((path, node, steps))
}

fn step_ids(step: &Node) -> (String, String) {
    let m = step.as_map();
    let id = m.and_then(|m| m.get("id").or_else(|| m.get("@id"))).and_then(Node::as_str).unwrap_or("?").to_string();
    let code = m.and_then(|m| m.get("prescribes_code")).and_then(Node::as_map)
        .and_then(|c| c.get("id").or_else(|| c.get("@id"))).and_then(Node::as_str).unwrap_or("?").to_string();
    (id, code)
}

fn run_stepped(args: &Args, path: &Path, node: &Node, steps: &[Node]) {
    let record_dir = match args.flag("record") {
        Some(d) => PathBuf::from(d),
        None => {
            let (_secs, stamp) = case::now_iso();
            let parent = std::env::var("FYLITE_RUN_DIR").unwrap_or_else(|_| "records".into());
            PathBuf::from(parent).join(format!("{}-steps", stamp.replace([':', '-'], "")))
        }
    };
    if args.has("dry-run") {
        println!("stepped scenario {}: {} step(s)", path.display(), steps.len());
        for (k, s) in steps.iter().enumerate() {
            let (id, code) = step_ids(s);
            println!("  {:>2}. {id}  {code}", k + 1);
        }
        println!("  record: {}", record_dir.display());
        return;
    }
    let base = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let resume = args.flag("resume-from").map(|spec| {
        let location = Path::new(spec);
        let file = if location.is_dir() { location.join("record.jsonld") } else { location.to_path_buf() };
        std::fs::read_to_string(&file).map_err(|e| format!("--resume-from {}: {e}",file.display()))
            .and_then(|text| json::parse(&text).map_err(|e| format!("--resume-from {}: {e:?}",file.display())))
    }).transpose().unwrap_or_else(|e| { eprintln!("fy run: {e}");std::process::exit(1) });
    let run = match case::run_steps_resuming(node, steps, Some(&base), args.flag("kernel").map(Path::new),resume.as_ref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("fy run: [{}] {}", e.code, e.message);
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::create_dir_all(record_dir.join("steps")) {
        eprintln!("fy run: {}: {e}", record_dir.display());
        std::process::exit(2);
    }
    let quiet = args.has("quiet");
    for s in &run.steps {
        let file = record_dir.join("steps").join(format!("{}.jsonld", s.id.replace('/', "_")));
        write_text(&file, &(json::to_string(&s.record, true) + "\n"));
        if !quiet {
            println!("  {}  {}  {}", s.id, s.code,
                s.record.get("run_state").and_then(Node::as_str).unwrap_or("failed"));
        }
    }
    let text = json::to_string(&run.record, true) + "\n";
    write_text(&record_dir.join("record.jsonld"), &text);
    if args.has("json") {
        println!("{text}");
    } else {
        println!("  record: {}  ({} of {} steps ran, run_state: {})", record_dir.join("record.jsonld").display(),
                 run.steps.len(), steps.len(), run.record.get("run_state").and_then(Node::as_str).unwrap_or("failed"));
    }
    if run.refused || run.failed {
        std::process::exit(1);
    }
}

fn apply_cases(args: &Args) {
    let given = args.all("cases");
    if !given.is_empty() {
        corpus::use_roots(Some(corpus::parse_roots(given)));
    }
    for line in corpus::problems() {
        eprintln!("fy run: {line}");
    }
}

fn record_dir(args: &Args, target: &Target) -> PathBuf {
    if let Some(d) = args.flag("record") {
        return PathBuf::from(d);
    }
    let (_secs, stamp) = case::now_iso();
    let parent = std::env::var("FYLITE_RUN_DIR").unwrap_or_else(|_| "records".into());
    PathBuf::from(parent).join(format!("{}-{}", stamp.replace([':', '-'], ""), target.tag()))
}

fn print_dry(args: &Args, target: &Target, plan: &Plan, prov: &Prov, device: Option<&DeviceDoc>, record_dir: &Path) {
    match target {
        Target::Scenario { line, template } => println!(
            "{line} · {}  ->  {}   (template {}, {} parameters declared)",
            template.name,
            plan.code,
            template.origin,
            template.vocab.len()
        ),
        Target::Plans { paths, template } => println!(
            "{}  ->  {}   ({})",
            paths.iter().map(|p| super::shown(p)).collect::<Vec<_>>().join(" + "),
            plan.code,
            template
                .as_ref()
                .map(|t| format!("template {} checks the parameters", t.name))
                .unwrap_or_else(|| "no template for this code — parameters pass through unchecked".into())
        ),
        Target::L1 { config, path } => println!(
            "{} · {}  ->  {}   (L1 validated config)",
            path.as_ref().map(|p| super::shown(p)).unwrap_or_else(|| "mode".into()),
            config.mode.as_str(),
            plan.code
        ),
    }
    if let Some(d) = device {
        println!("  device   {} from {}  -> {}", d.id, d.root, d.file);
    }
    println!("  record   {}  (not written: --dry-run)", record_dir.display());
    if let Err(e) = writable(&effective_format(args, plan)) {
        println!("  format   ★ {}", e.lines().next().unwrap_or(""));
    }
    println!("\n  {:<20} {:<22} {}", "parameter", "value", "from");
    for s in &plan.settings {
        println!(
            "  {:<20} {:<22} {}",
            s.name,
            json::to_string(&s.value, false),
            prov.get(&s.name).unwrap_or("?")
        );
    }
    for b in &plan.inputs {
        let what = match (&b.endpoint, &b.inline) {
            (Some(e), _) => e.clone(),
            (None, Some(_)) => "(inline)".into(),
            (None, None) => "OPEN — nothing bound".into(),
        };
        println!(
            "  input {:<14} {:<22} {}",
            b.port,
            what,
            prov.get(&format!("__port_{}", b.port)).unwrap_or("cli:bind")
        );
    }
    //: 还没绑上、但这次运行会去取的那些端口（dry-run 的第 3 级）
    for (k, v) in prov.0.iter() {
        let Some(port) = k.strip_prefix("__port_") else { continue };
        if plan.inputs.iter().any(|b| b.port == port) {
            continue;
        }
        println!("  input {port:<14} {:<22} {v}", "(not fetched)");
    }
    if plan.settings.is_empty() && plan.inputs.is_empty() {
        println!("  (nothing set and nothing bound)");
    }
}

/// 装内核、跑、落记录。★这一段是从前 `cli/case.rs` 的 `run_cmd`，逐字搬过来的：
/// 搬家不是改写，产出的记录与从前逐字节同形。
///
/// `cell`：`None` = 单跑（原行为逐字不变：成功块照打印、非成功退 1）；
/// `Some(tag)` = 扫描的一格（静默；拒绝**不**结束进程，返回值是该格 run_state）。
fn execute(args: &Args, target: &Target, plan: Plan, plan_node: Node, prov: &Prov, base: &Path, record_dir: &Path, cell: Option<&str>) -> &'static str {
    let quiet = args.has("quiet");
    let to_stdout = args.has("json");
    let (_started_secs, started_at) = case::now_iso();
    let record_id = format!("run/{}-{}", started_at.replace([':', '-'], ""), target.tag());
    if let Err(e) = std::fs::create_dir_all(record_dir) {
        eprintln!("fy run: {}: {e}", record_dir.display());
        std::process::exit(2);
    }
    let plan_text = json::to_string(&plan_node, true) + "\n";
    write_text(&record_dir.join("plan.jsonld"), &plan_text);

    //: ★格式是**计划的一部分**（输出端口自己要的那种），所以「这份构建写不写得了」
    //: 与「缺哪个绑定」同属合成阶段——在装内核之前问，而不是把内核跑完、再在写第一
    //: 个数据集时停住。问得早，那次拒绝才带得上记录（E-20：退 1 必有记录）。
    if let Err(e) = writable(&effective_format(args, &plan)) {
        finish_refused(&plan, record_dir, &record_id, "compose", &e, &started_at, prov, cell.is_none());
        return "rejected";
    }

    //: 绑定的解析**逐条**在两个基目录里找：计划自己的目录（预设自带的输入相对它），
    //: 与记录目录（`--device` 与取回的测量落在那里）。
    //: ★从前这里是「整份按前者，不行整份按后者」——全有或全无，于是一份两种来路都有
    //: 的计划两次都失败。见 `case::resolve_inputs_in` 抬头。
    let (slots, resolved) = match case::resolve_inputs_any(&plan, &[base, record_dir]) {
        Ok(x) => x,
        Err(e) => {
            finish_refused(&plan, record_dir, &record_id, "compose", &e.0, &started_at, prov, cell.is_none());
            return "rejected";
        }
    };
    let (numbers, texts) = match plan.kernel_settings() {
        Ok(x) => x,
        Err(e) => {
            finish_refused(&plan, record_dir, &record_id, "compose", &e.0, &started_at, prov, cell.is_none());
            return "rejected";
        }
    };
    let native_fast = plan.bar() == "fast_pulse";
    let native_universal = plan.bar() == "universal_pulse";
    let native_lifecycle = plan.bar() == crate::graph_lifecycle::PORT;
    let snapshot_requested = args.flag("snapshot-every").is_some() || args.flag("resume").is_some();
    let external_graph_kernel = args.flag("kernel").is_some()
        || std::env::var_os("FYLITE_KERNEL_LIB").is_some();
    let legacy_resume = args.flag("resume-from").is_some();
    let native_graph = plan.bar() == "graph_transport"
        && texts.iter().any(|(key, value)| key == "physics_mode" && value.trim() == "full")
        && (snapshot_requested || !(external_graph_kernel || legacy_resume));
    let native_dida = matches!(
        plan.code.as_str(),
        "code/dida_assimilate" | "code/dida_reconstruct" | "code/dida_uq"
    );
    if native_dida {
        if let Err(err) = crate::kernel::check_dida_scope_refusal(&plan.code) {
            finish_refused(&plan, record_dir, &record_id, "kernel", &err.message, &started_at, prov, cell.is_none());
            return "rejected";
        }
    }
    let native_pulse = native_fast || native_universal || native_graph || native_lifecycle;
    let kernel = if native_pulse || (native_dida && cfg!(feature = "diag")) {
        None
    } else {
        match Kernel::load(args.flag("kernel").map(Path::new)) {
            Ok(kernel) => Some(kernel),
            Err(err) => {
                finish_refused(&plan, record_dir, &record_id, "kernel", &err.message, &started_at, prov, cell.is_none());
                return "rejected";
            }
        }
    };
    let mut kernel_sha = kernel.as_ref().and_then(|kernel| kernel.sha256());
    //: ★★**Which door.** The kernel has two: the flat one takes settings and
    //: leaf arrays, the tree one takes the plan as a document.  Eighteen codes
    //: — `code/breakdown` · `code/discharge` · `code/reconstruction` and the
    //: rest that WALK a document rather than reading a fixed list of leaves —
    //: are reachable through the tree door only, and refuse the flat one by
    //: name (`[-33] … is reached through the tree door only`).  This command
    //: called the flat door until 2026-09-07, so those eighteen could not be
    //: run from the command line at all while the browser and Python, which go
    //: through `fylite_runtime_case_tree_json`, ran them fine.  It was a
    //: difference between HOSTS pretending to be a difference between cases.
    //:
    //: ★The flat door stays as the fallback for a kernel too old to have the
    //: tree door (ABI < 126) — refusing to run at all on such a kernel would
    //: withdraw something that works today for the sake of something it cannot
    //: do either way.
    let mut native_executable = None;
    let mut fyo_docs: Option<Vec<(String, Node)>> = None;
    let result = if native_pulse {
        let mut tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
        let fail = |message| KernelError { code: -3, message };
        (|| {
            if args.flag("kernel").is_some() || legacy_resume
                || ((native_graph || native_lifecycle) && external_graph_kernel)
            {
                return Err(fail(format!("{} pulse snapshots use the native host and --resume", plan.bar())));
            }
            let executable = std::env::current_exe()
                .map_err(|err| fail(format!("native kernel path: {err}")))?;
            let fingerprint = crate::pulse_snapshot::executable_fingerprint(&executable)
                .map_err(|err| fail(format!("native kernel fingerprint: {err}")))?;
            native_executable = Some(executable);
            kernel_sha = Some(fingerprint.clone());
            let interval = match args.flag("snapshot-every") {
                Some(value) => value.parse::<f64>().ok()
                    .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
                    .filter(|interval| !interval.is_zero())
                    .ok_or_else(|| fail("--snapshot-every requires positive seconds".into()))?,
                None => crate::pulse_snapshot::DEFAULT_INTERVAL,
            };
            let resume = args.flag("resume").map(Path::new);
            if native_fast {
                if let Some(discharge) = &plan.discharge {
                    tree.set("about_discharge", discharge.clone())
                        .map_err(|err| fail(format!("about_discharge: {err:?}")))?;
                }
                crate::pulse_snapshot::run_bound_miller(
                    &tree, record_dir, &record_id, &fingerprint, interval, resume,
                )
            } else if native_universal {
                if let Some(discharge) = &plan.discharge {
                    tree.set("about_discharge", discharge.clone())
                        .map_err(|err| fail(format!("about_discharge: {err:?}")))?;
                }
                crate::pulse_snapshot::run_bound_universal(
                    &tree, record_dir, &record_id, &fingerprint, interval, resume,
                )
            } else if native_lifecycle {
                if !numbers.is_empty() || !texts.is_empty() {
                    return Err(fail("bind graph lifecycle controls in inputs/graph_lifecycle".into()));
                }
                crate::graph_lifecycle::run_bound(&resolved, record_dir, &fingerprint, interval, resume)
            } else {
                crate::pulse_snapshot::run_bound_graph(
                    &tree, record_dir, &fingerprint, interval, resume,
                )
            }
        })()
    } else if snapshot_requested {
        Err(KernelError { code: -3, message: "--snapshot-every and --resume require code/universal_pulse, code/fast_pulse, code/graph_lifecycle, or full code/graph_transport".into() })
    } else if native_dida {
        #[cfg(feature = "diag")]
        {
            if let Ok(exe) = std::env::current_exe() {
                if let Ok(fp) = crate::pulse_snapshot::executable_fingerprint(&exe) {
                    kernel_sha = Some(fp);
                }
                native_executable = Some(exe);
            }
            let tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
            if plan.code == "code/dida_reconstruct" && tree.get("inputs/device").is_some() {
                fy_dida::reconstruct::diagnostic_reconstruct::reconstruct_magnetic_tree(&tree)
                    .map_err(|message| crate::kernel::KernelError { code: -3, message })
                    .and_then(|rec| {
                        case::outcome_from_record(&rec)
                            .map_err(|e| crate::kernel::KernelError { code: -6, message: e.0 })
                    })
            } else {
                let normalized = sp_data::dida_fyo::normalize_request(&tree, &plan.code)
                    .map_err(|message| crate::kernel::KernelError { code: -2, message });
                normalized
                    .and_then(|req| {
                        fy_dida::fyo::run_fyo_node(&plan.code, &req)
                            .map_err(crate::host::services::fyo_error_to_kernel)
                    })
                    .and_then(|raw_fyo| {
                        sp_data::dida_fyo::package_invocation(&plan.code, &raw_fyo, Some(&record_id))
                            .map_err(|message| crate::kernel::KernelError { code: -6, message })
                    })
                    .map(|packaged| {
                        fyo_docs = Some(sp_data::dida_fyo::extract_documents(&packaged));
                        (
                            outcome_metadata_from_fyo(&packaged),
                            crate::kernel::RawOutcome::default(),
                        )
                    })
            }
        }
        #[cfg(not(feature = "diag"))]
        {
            unreachable!("native_dida refused earlier via check_dida_scope_refusal")
        }
    } else if let Some(kernel) = &kernel {
        if kernel.has_tree_door() {
            let tree = case::plan_tree(&numbers, &texts, &resolved, &slots);
            kernel.run_tree(&plan.code, &tree).and_then(|rec| {
                case::outcome_from_record(&rec).map_err(|e| crate::kernel::KernelError { code: -6, message: e.0 })
            })
        } else {
            kernel.run_case(&plan.code, &numbers, &texts, &slots)
                .and_then(|raw| case::parse_outcome(&raw).map(|o| (o, raw))
                          .map_err(|e| crate::kernel::KernelError { code: -5, message: e.0 }))
        }
    } else {
        Err(KernelError { code: -4, message: "missing execution kernel".into() })
    };
    let (_end_secs, ended_at) = case::now_iso();

    let mut produced: Vec<Produced> = Vec::new();
    let mut dd_notes: Vec<String> = Vec::new();
    let outcome = match &result {
        Ok((o, raw)) => {
            {
                //: `build` 已经问过这份构建写不写得了（`writable`）；这里只是取同一个答案。
                let format = effective_format(args, &plan);
                let prebuilt_docs = fyo_docs.take();
                let direct_fyo = prebuilt_docs.is_some();
                let docs = prebuilt_docs.unwrap_or_else(|| case::documents(&o, raw, &record_id));
                let labels_for = |ids: &str, doc: &Node| -> Vec<String> {
                    if direct_fyo {
                        sp_data::dida_fyo::doc_field_labels(doc, ids)
                    } else {
                        case::field_labels(o, ids)
                    }
                };
                //: ★★An IMAS data entry holds IDS, and not every produced
                //: document is one: `case::documents` gathers the fields that
                //: address no IDS into a synthetic `fyo:entry` document — the
                //: raw entry block, this kernel's own shape, with no DD home.
                //: The writer SKIPS such a document and names it in the
                //: report; placing it is this layer's business, and it goes
                //: beside the data entry as fyo JSON, which is what it is.
                //: (Until 2026-09-07 the writer refused instead, so
                //: `--format imas-hdf5` aborted on every code AFTER the IDS
                //: files were on disk and BEFORE `record.jsonld` was written,
                //: leaving an unlabelled fragment.)
                if format == "imas-hdf5" || format == "imas" {
                    //: one op (PLAN F-37): the data layer makes ONE entry out of the produced
                    //: documents and writes the IMAS directory itself, reporting what it dropped,
                    //: promoted, synthesized and skipped (`skipped_docs` names what had no place).
                    let dir = record_dir.join("imas");
                    let mut req = Node::map();
                    req.set("inputs", Node::List(docs.iter().map(|(_ids, doc)| doc.clone()).collect())).ok();
                    req.set("output", dir.display().to_string().into()).ok();
                    req.set("to", "imas-hdf5".into()).ok();
                    req.set("layout", "imas".into()).ok();
                    let rep = crate::data_ops::call("write_bundle", &req).unwrap_or_else(|e| {
                        eprintln!("fy run: imas: {e}");
                        std::process::exit(2);
                    });
                    if let Some(dd) = rep.get("dd").and_then(|v| v.as_map()) {
                        //: ★string arrays cross the ABI as either `List` or `Array` (`normalize_list`)
                        let list = |r: &Node, k: &str| -> Vec<String> {
                            r.get(k).map(|v| v.as_str_list().iter().map(|s| s.to_string()).collect()).unwrap_or_default()
                        };
                        for (key, r) in dd.iter() {
                            for d in list(r, "dropped") {
                                dd_notes.push(format!("imas {key}: dropped {d} (not in the DD)"));
                            }
                            for d in list(r, "promoted") {
                                dd_notes.push(format!("imas {key}: {d} promoted to element 0"));
                            }
                            for d in list(r, "synthesized") {
                                dd_notes.push(format!("imas {key}: {d} synthesized"));
                            }
                        }
                    }
                    let side: Vec<String> = rep
                        .get("skipped_docs")
                        .map(|v| v.as_str_list().iter().map(|s| s.to_string()).collect())
                        .unwrap_or_default();
                    for (ids, doc) in docs.iter().filter(|(i, _)| !side.contains(i)) {
                        let file = format!("imas/{ids}.h5");
                        let bytes = std::fs::read(record_dir.join(&file)).unwrap_or_default();
                        let fields = labels_for(ids, doc);
                        produced.push(Produced {
                            port: ids.clone(),
                            doc_id: format!("{record_id}/{ids}"),
                            doc_type: format!("fyo:{ids}"),
                            storage_uri: file,
                            format_iri: "fyo:ImasHdf5Format".into(),
                            sha256: crate::checksum::sha256_hex(&bytes),
                            bytes: bytes.len(),
                            fields,
                            inline: None,
                        });
                    }
                    let master = std::fs::read(record_dir.join("imas/master.h5")).unwrap_or_default();
                    produced.push(Produced {
                        port: "imas".into(),
                        doc_id: format!("{record_id}/imas"),
                        doc_type: "spo:InformationContentEntity".into(),
                        storage_uri: "imas/master.h5".into(),
                        format_iri: "fyo:ImasHdf5Format".into(),
                        sha256: crate::checksum::sha256_hex(&master),
                        bytes: master.len(),
                        fields: vec!["the data entry's master file (external links to every IDS)".into()],
                        inline: None,
                    });
                    //: the documents the writer skipped, beside the entry
                    for (ids, doc) in docs.iter().filter(|(i, _)| side.contains(i)) {
                        let file = format!("{ids}.fyo.jsonld");
                        let text = json::to_string(doc, true) + "\n";
                        let (sha, bytes) = write_text(&record_dir.join(&file), &text);
                        let fields = labels_for(ids, doc);
                        produced.push(Produced {
                            port: ids.clone(),
                            doc_id: format!("{record_id}/{ids}"),
                            doc_type: format!("fyo:{ids}"),
                            storage_uri: file,
                            format_iri: case::LD_JSON.to_string(),
                            sha256: sha,
                            bytes,
                            fields,
                            inline: (ids == "entry" && o.record.is_some()).then(|| doc.clone()),
                        });
                    }
                }
                for (ids, doc) in docs {
                    if format == "imas-hdf5" || format == "imas" {
                        break;
                    }
                    let fields = labels_for(&ids, &doc);
                    let (file, format_iri, sha, bytes) = match format.as_str() {
                        "jsonld" | "json" => {
                            let file = format!("{ids}.fyo.jsonld");
                            let text = json::to_string(&doc, true) + "\n";
                            let (sha, bytes) = write_text(&record_dir.join(&file), &text);
                            (file, case::LD_JSON.to_string(), sha, bytes)
                        }
                        other => {
                            let ext = match other {
                                "hdf5" | "h5" => "h5",
                                "netcdf" | "nc" => "nc",
                                //: `writable` 在合成阶段已经拒过每一个别的取值
                                _ => unreachable!("writable() accepted {other}"),
                            };
                            let file = format!("{ids}.{ext}");
                            //: one document, one file — the `write` op (the data layer picks the
                            //: format from `to` and the layout from `layout`)
                            let mut req = Node::map();
                            req.set("input", doc.clone()).ok();
                            req.set("output", record_dir.join(&file).display().to_string().into()).ok();
                            req.set("to", other.into()).ok();
                            req.set("layout", "fyo".into()).ok();
                            if let Err(e) = crate::data_ops::call("write", &req) {
                                eprintln!("fy run: {file}: {e}");
                                std::process::exit(2);
                            }
                            let bytes = std::fs::read(record_dir.join(&file)).unwrap_or_default();
                            (file, "[TBD]".to_string(), crate::checksum::sha256_hex(&bytes), bytes.len())
                        }
                    };
                    produced.push(Produced {
                        port: ids.clone(),
                        doc_id: format!("{record_id}/{ids}"),
                        doc_type: format!("fyo:{ids}"),
                        storage_uri: file,
                        format_iri,
                        sha256: sha,
                        bytes,
                        fields,
                        // A scientific structured record must be reusable
                        // from the ComputationRecord alone, while the file
                        // and its checksum remain another concretization.
                        inline: (ids == "entry" && o.record.is_some()).then(|| doc.clone()),
                    });
                }
            }
            Some(o.clone())
        }
        Err(_) => None,
    };
    let mut outcome = outcome;
    if let Some(o) = outcome.as_mut() {
        o.notes.extend(dd_notes.iter().cloned());
    }
    let mut rec = case::record(&RecordInputs {
        plan: &plan,
        plan_file: Some("plan.jsonld"),
        resolved: &resolved,
        kernel: kernel.as_deref(),
        kernel_sha256: kernel_sha.clone(),
        outcome: outcome.as_ref(),
        refusal: result.as_ref().err(),
        produced: &produced,
        started_at,
        ended_at,
        record_id: record_id.clone(),
        run_state: outcome.as_ref().map(case::outcome_run_state),
    });
    if let Some(path) = native_executable {
        let uri = path.to_string_lossy().into_owned();
        let mut concretion = Map::new();
        concretion.insert("type", "spo:Concretization".into());
        concretion.insert("storage_uri", uri.clone().into());
        if let Some(sha) = kernel_sha {
            concretion.insert("checksum", format!("sha256:{sha}").into());
        }
        if let Some(Node::Map(root)) = rec.as_map_mut().and_then(|m| m.get_mut("executed_code")) {
            root.insert("concretized_as", Node::List(vec![Node::Map(concretion)]));
        }
        if let Some(Node::Map(env)) = rec.as_map_mut().and_then(|m| m.get_mut("environment")) {
            env.insert("kernel_uri", uri.into());
        }
    }
    if result.is_err() {
        stage_of(&mut rec, "kernel");
    }
    let rec_text = json::to_string(&rec, true) + "\n";
    write_text(&record_dir.join("record.jsonld"), &rec_text);

    match (&result, &outcome) {
        (Ok(_), Some(o)) => {
            if to_stdout {
                print!("{rec_text}");
            } else if !quiet && cell.is_none() {
                println!(
                    "{}  {} -> {}  entry {}  {}",
                    record_id,
                    plan.id,
                    plan.code,
                    o.entry,
                    o.dims.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" ")
                );
                if let Some(badge) = o.record.as_ref().and_then(|r| r.get("fylite:trust_badge")) {
                    let status = badge.get("status").and_then(Node::as_str).unwrap_or("unknown");
                    let tier = badge.get("tier").and_then(Node::as_str).unwrap_or("?");
                    let conserved = badge
                        .get("conservation")
                        .and_then(|c| c.get("conserved"))
                        .map(|v| matches!(v, Node::Bool(true)))
                        .unwrap_or(false);
                    let domain = if badge
                        .get("domain")
                        .and_then(|d| d.get("extrapolation_flag"))
                        .map(|v| matches!(v, Node::Bool(true)))
                        .unwrap_or(false)
                    {
                        "extrapolated"
                    } else {
                        "in"
                    };
                    let commit = badge
                        .get("benchmark")
                        .and_then(|b| b.get("revalidation_commit"))
                        .and_then(Node::as_str)
                        .or_else(|| {
                            badge
                                .get("benchmark")
                                .and_then(|b| b.get("reference_kernel_commit"))
                                .and_then(Node::as_str)
                        })
                        .map(|s| &s[..s.len().min(12)])
                        .unwrap_or("unknown");
                    println!(
                        "  trust: [{status}] tier={tier} conserved={conserved} domain={domain} benchmark={commit}"
                    );
                }
                for (k, u, v) in &o.facts {
                    println!("  {k:<16} {v} {u}");
                }
                for p in &produced {
                    println!("  {:<24} {} ({} fields, {} bytes)", p.port, p.storage_uri, p.fields.len(), p.bytes);
                }
                for n in &o.notes {
                    println!("  note: {n}");
                }
                println!("  record: {}  (run_state: {})", record_dir.join("record.jsonld").display(),
                    rec.get("run_state").and_then(Node::as_str).unwrap_or("failed"));
            }
        }
        (Err(e), _) => {
            if to_stdout {
                print!("{rec_text}");
            }
            if cell.is_none() {
                eprintln!("fy run: [kernel] the kernel refused `{}`: {}", plan.code, e);
                eprintln!("  record: {}  (run_state: rejected)", record_dir.join("record.jsonld").display());
            } else {
                let _ = e;
            }
        }
        _ => {}
    }
    //: ★单跑：非成功退 1（与从前逐字同）；扫描的一格：把 run_state 交回调用方，
    //: 进程不在这里结束——一格被拒是扫描的内容，不是扫描的失败。
    let state = rec.get("run_state").and_then(Node::as_str).unwrap_or("failed");
    if cell.is_none() && state != "succeeded" {
        std::process::exit(1);
    }
    match state {
        "succeeded" => "succeeded",
        "rejected" => "rejected",
        _ => "failed",
    }
}

/// 记录里那一行「哪一步拒的」（E-20）。
fn stage_of(rec: &mut Node, stage: &str) {
    if let Some(m) = rec.as_map_mut() {
        m.insert("fylite:refusal_stage", stage.into());
    }
}

/// 合成之后、内核之外的拒绝：落一份 `run_state: rejected` 的记录。
/// `exit` = 单跑（打印两行并退 1，与从前逐字同）；`false` = 扫描的一格（静默返回状态）。
fn finish_refused(
    plan: &Plan,
    record_dir: &Path,
    record_id: &str,
    stage: &'static str,
    message: &str,
    started_at: &str,
    _prov: &Prov,
    exit: bool,
) -> &'static str {
    let (_s, ended_at) = case::now_iso();
    let err = KernelError { code: 0, message: message.to_string() };
    let mut rec = case::record(&RecordInputs {
        plan,
        plan_file: Some("plan.jsonld"),
        resolved: &[],
        kernel: None,
        kernel_sha256: None,
        outcome: None,
        refusal: Some(&err),
        produced: &[],
        started_at: started_at.to_string(),
        ended_at,
        record_id: record_id.to_string(),
        run_state: None,
    });
    stage_of(&mut rec, stage);
    let text = json::to_string(&rec, true) + "\n";
    write_text(&record_dir.join("record.jsonld"), &text);
    if exit {
        eprintln!("fy run: [{stage}] {message}");
        eprintln!("  record: {}  (run_state: rejected)", record_dir.join("record.jsonld").display());
        std::process::exit(1);
    }
    "rejected"
}

/// Build lightweight `case::Outcome` metadata from a packaged FYO/SPO invocation `Node`
/// without going through flat field serialization or `case::outcome_from_record`.
#[cfg(feature = "diag")]
pub(crate) fn outcome_metadata_from_fyo(packaged: &Node) -> case::Outcome {
    let mut o = case::Outcome::default();
    o.code = packaged
        .get("code")
        .and_then(Node::as_str)
        .unwrap_or_default()
        .to_string();
    o.entry = packaged
        .get("entry")
        .and_then(Node::as_str)
        .unwrap_or_default()
        .to_string();
    o.record = packaged.get("record").cloned();
    if let Some(dims) = packaged.get("dims").and_then(Node::as_map) {
        for (k, v) in dims.iter() {
            o.dims
                .push((k.to_string(), v.as_i64().unwrap_or(0).max(0) as usize));
        }
    }
    if let Some(facts) = packaged.get("facts").and_then(Node::as_map) {
        for (k, v) in facts.iter() {
            let units = v
                .get("units")
                .and_then(Node::as_str)
                .unwrap_or("")
                .to_string();
            o.facts.push((
                k.to_string(),
                units,
                v.get("value").and_then(Node::as_f64).unwrap_or(f64::NAN),
            ));
        }
    }
    if let Some(notes) = packaged.get("notes") {
        o.notes = notes.as_str_list().into_iter().map(str::to_string).collect();
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_told_from_a_name() {
        assert!(looks_like_path("demo/zerod/zerod-iter-15ma.jsonld"));
        assert!(looks_like_path("plan.jsonld"));
        assert!(looks_like_path("a.yaml"));
        assert!(!looks_like_path("analysis"));
        assert!(!looks_like_path("transport-iter-15ma"));
    }

    #[test]
    fn a_value_is_checked_against_the_template_not_against_json() {
        let t = corpus::template("reconstruction").unwrap();
        let kin = t.param("kin").unwrap();
        assert!(matches!(coerce(kin, "true"), Ok(Node::Bool(true))));
        assert!(matches!(coerce(kin, "false"), Ok(Node::Bool(false))));
        assert!(coerce(kin, "0.5").is_err());
        let basis = t.param("basis").unwrap();
        assert!(coerce(basis, "delivered").is_ok());
        let e = coerce(basis, "cooked").unwrap_err();
        assert!(e.contains("delivered") && e.contains("raw"), "{e}");
        let mcn = t.param("mcn").unwrap();
        assert!(coerce(mcn, "-1").is_err(), "the declared minimum is checked");
        assert!(matches!(coerce(mcn, "16"), Ok(Node::Int(16))));
    }

    #[test]
    fn the_nearest_slice_is_the_one_within_a_millisecond() {
        let s = vec![
            (3.0, PathBuf::from("slice_03000ms.fyo.jsonld")),
            (4.0, PathBuf::from("slice_04000ms.fyo.jsonld")),
        ];
        assert_eq!(nearest_slice(&s, "4.0").unwrap().0, 4.0);
        assert_eq!(nearest_slice(&s, "3.0005").unwrap().0, 3.0);
        //: ★邻片是另一个时刻的等离子体：超出容差就没有答案，不取最近的那一片
        assert!(nearest_slice(&s, "3.5").is_none());
    }

    #[test]
    fn a_format_this_build_cannot_write_is_refused_before_the_kernel_runs() {
        assert!(writable("jsonld").is_ok());
        assert!(writable("nonsense").unwrap_err().contains("unknown format"));
        //: 逐特性：带着它就写得了，不带就给出一句说清楚换什么的话
        for (fmt, feat) in [("hdf5", cfg!(feature = "hdf5")), ("netcdf", cfg!(feature = "netcdf"))] {
            match writable(fmt) {
                Ok(()) => assert!(feat, "{fmt} accepted without the feature"),
                Err(e) => {
                    assert!(!feat, "{fmt} refused with the feature: {e}");
                    assert!(e.contains("--format jsonld"), "{e}");
                }
            }
        }
    }

    #[test]
    fn a_fyo_path_reaches_into_the_device_document() {
        let node = json::parse(r#"{"a": {"b": {"c": 7}}}"#).unwrap();
        assert_eq!(at_path(&node, "a/b/c").and_then(Node::as_i64), Some(7));
        assert_eq!(at_path(&node, "a.b.c").and_then(Node::as_i64), Some(7));
        assert!(at_path(&node, "a/x").is_none());
    }

    #[test]
    fn a_comment_reads_as_a_list_or_an_array() {
        //: 解析器把纯标量数组收进 `Node::Array`、带对象的收进 `Node::List`——
        //: 读 comment 的一方两种都得认（记录里的 `comment` 两种都出现过）。
        let parsed = json::parse(r#"["refused: [-34] x"]"#).unwrap();
        assert_eq!(first_string(&parsed).as_deref(), Some("refused: [-34] x"));
        let list = Node::List(vec![Node::Str("hello".into()), Node::Str("world".into())]);
        assert_eq!(first_string(&list).as_deref(), Some("hello"));
        let bare = Node::Str("solo".into());
        assert_eq!(first_string(&bare).as_deref(), Some("solo"));
        assert_eq!(first_string(&Node::Int(7)), None);
    }

    #[test]
    fn a_grid_is_exactly_two_explicit_axes() {
        let g = parse_grid(&["ne=8,12,16", "te=8, 12, 20"]).unwrap();
        assert_eq!(g[0].name, "ne");
        assert_eq!(g[0].values, ["8", "12", "16"]);
        assert_eq!(g[1].name, "te");
        assert_eq!(g[1].values, ["8", "12", "20"]); // spaces around a value are trimmed
        assert!(parse_grid(&["ne=8"]).unwrap_err().contains("exactly two"));
        assert!(parse_grid(&["ne=8", "te=1", "x=2"]).unwrap_err().contains("exactly two"));
        assert!(parse_grid(&["ne", "te=1"]).unwrap_err().contains("expected NAME=V1,V2"));
        assert!(parse_grid(&["=1", "te=1"]).unwrap_err().contains("has no name"));
        assert!(parse_grid(&["ne=", "te=1"]).unwrap_err().contains("no values"));
        assert!(parse_grid(&["ne=1", "ne=2"]).unwrap_err().contains("both axes are `ne`"));
    }
}
