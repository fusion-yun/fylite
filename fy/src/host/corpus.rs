//! External document corpus discovery. No scenario is compiled into the host.
//! Roots are selected by the caller, environment or an adjacent external corpus.

use crate::document::Node;
use crate::json;
use std::path::{Path, PathBuf};

/// 搜索路径的环境变量（`$PATH` 形，平台分隔符）。
pub const CASES_ENV: &str = "FY_CASES_PATH";

/// 打包时告诉本模块「自带的那份语料在哪」。源码检出里没有。
pub const BUNDLED_ENV: &str = "FY_CASES_BUNDLED";

/// 语料根下模板所在的子目录。
pub const SCENARIO_DIR: &str = "_templates";

/// 活动场景目录（缺省场景及其可执行范围）的文档名。
pub const INDEX_NAME: &str = "lines";

// ───────────────────────────── 搜索路径 ─────────────────────────────

thread_local! {
    static OVERRIDE: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// 设定（或 `None` 清除）进程内的覆盖，由 `--cases` 在入口处设一次。
pub fn use_roots(paths: Option<Vec<PathBuf>>) {
    OVERRIDE.with(|o| *o.borrow_mut() = paths);
}

/// 把一批 `--cases` 的取值（每个都可能自带分隔符）摊平成根的列表。
pub fn parse_roots<I: IntoIterator<Item = S>, S: AsRef<str>>(items: I) -> Vec<PathBuf> {
    sp_data::facts::parse_roots(items)
}

fn named() -> Vec<PathBuf> {
    if let Some(v) = OVERRIDE.with(|o| o.borrow().clone()) {
        return v;
    }
    std::env::var(CASES_ENV)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| sp_data::facts::parse_roots([s]))
        .unwrap_or_default()
}

/// Discover an external corpus adjacent to an executable or a source checkout.
pub fn repo_cases() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut here: &Path = exe.parent()?;
    loop {
        for candidate in [here.join("cases"), here.join("dist/cases"),
            here.join("scenario"), here.join("docs/examples")] {
            if candidate.join(SCENARIO_DIR).is_dir() || candidate.join("catalogue.jsonld").is_file() {
                return Some(candidate);
            }
        }
        here = here.parent()?;
    }
}

/// 路径上**存在**的每一个根，按优先级，按真实路径去重。
pub fn roots() -> Vec<PathBuf> {
    let mut out = named();
    if let Some(r) = repo_cases() {
        out.push(r);
    }
    if let Ok(b) = std::env::var(BUNDLED_ENV) {
        if !b.trim().is_empty() {
            out.push(PathBuf::from(b));
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut keep = Vec::new();
    for p in out {
        if !p.is_dir() {
            continue;
        }
        let key = p.canonicalize().unwrap_or_else(|_| p.clone());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        keep.push(p);
    }
    keep
}

/// 被指名却不可用的根，逐条说清哪里不对。
pub fn problems() -> Vec<String> {
    let where_ = if OVERRIDE.with(|o| o.borrow().is_some()) {
        "--cases".to_string()
    } else {
        format!("${CASES_ENV}")
    };
    named()
        .into_iter()
        .filter_map(|p| {
            if !p.exists() {
                Some(format!("{where_}: {} 不存在", p.display()))
            } else if !p.is_dir() {
                Some(format!("{where_}: {} 不是目录", p.display()))
            } else {
                None
            }
        })
        .collect()
}

// ───────────────────────────── 文档 ─────────────────────────────

/// 一份文档是从哪来的。★不是装饰：模板可以被路径上的一份盖掉，而「跑的是哪一份」
/// 必须问得出来——记录里也写着它。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// 搜索路径上的一个根供的。
    Root(PathBuf),
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Root(p) => write!(f, "{}", p.display()),
        }
    }
}

/// 一份取回来的语料文档。
#[derive(Debug, Clone)]
pub struct Doc {
    pub name: String,
    pub node: Node,
    pub origin: Origin,
    /// Source path.
    pub path: Option<PathBuf>,
}

fn read(path: &Path) -> Option<Node> {
    let text = std::fs::read_to_string(path).ok()?;
    json::parse(&text).ok()
}

/// Read a template or catalogue from the selected external corpus.
pub fn document(name: &str) -> Option<Doc> {
    for r in roots() {
        let p = r.join(SCENARIO_DIR).join(format!("{name}.jsonld"));
        if let Some(node) = read(&p) {
            return Some(Doc { name: name.to_string(), node, origin: Origin::Root(r), path: Some(p) });
        }
    }
    None
}

/// Names discovered in external roots, excluding the catalogue, sorted.
pub fn template_names() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in roots() {
        let Ok(rd) = std::fs::read_dir(r.join(SCENARIO_DIR)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("jsonld") {
                continue;
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if !out.iter().any(|x| x == stem) {
                    out.push(stem.to_string());
                }
            }
        }
    }
    out.retain(|n| n != INDEX_NAME);
    out.sort();
    out
}

/// 一条预设（语料里除模板之外的每一份 `fyo:ScenarioSpecification`）。
///
/// ★决胜单位是**条目**：第一个有这个名字的根供出它，绝不跨根拼。
pub fn preset(name: &str) -> Option<Doc> {
    presets().into_iter().find(|d| d.name == name)
}

// Device case folders may be nested. Do not follow symlinks or revisit aliases.
fn preset_files(directory: &Path, recursive: bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else { return Vec::new() };
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_file() && path.extension().and_then(|s| s.to_str()) == Some("jsonld") {
            paths.push(path);
        } else if recursive && kind.is_dir()
            && !entry.file_name().to_string_lossy().starts_with('.') {
            paths.extend(preset_files(&path, true));
        }
    }
    paths.sort();
    paths
}

/// 路径上的每一条预设，按名排序，各自来自赢下它的那个根。
pub fn presets() -> Vec<Doc> {
    let mut out: Vec<Doc> = Vec::new();
    for r in roots() {
        let Ok(groups) = std::fs::read_dir(&r) else { continue };
        let mut dirs: Vec<PathBuf> = groups
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.file_name().and_then(|s| s.to_str()) != Some(SCENARIO_DIR))
            .collect();
        dirs.sort();
        for d in dirs {
            let paths = preset_files(&d, d.file_name().and_then(|s| s.to_str()) == Some("evolve"));
            for p in paths {
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
                if out.iter().any(|x| x.name == stem) {
                    continue;
                }
                let Some(node) = read(&p) else { continue };
                //: 只有计划才是预设：`catalogue.jsonld` 与 `context.jsonld` 不是。
                let is_plan = node
                    .as_map()
                    .and_then(|m| m.get("type").or_else(|| m.get("@type")))
                    .and_then(Node::as_str)
                    .map(|t| t.ends_with("ScenarioSpecification") || t.ends_with("ComputationPlan"))
                    .unwrap_or(false);
                if !is_plan {
                    continue;
                }
                out.push(Doc { name: stem, node, origin: Origin::Root(r.clone()), path: Some(p) });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

// ───────────────────────────── 模板的读法 ─────────────────────────────

/// 一个参数的类型。★`Time` 是唯一不按 JSON 字面量解析的那一个
/// （`3:5` 不是 JSON，而它是一个合法的时间选择，`FYL-SDD-03` L-10）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Bool,
    Int,
    Float,
    Str,
    Choice,
    Time,
}

impl ParamKind {
    pub fn name(&self) -> &'static str {
        match self {
            ParamKind::Bool => "bool",
            ParamKind::Int => "int",
            ParamKind::Float => "float",
            ParamKind::Str => "str",
            ParamKind::Choice => "choice",
            ParamKind::Time => "time",
        }
    }
}

/// 一个参数的声明。
#[derive(Debug, Clone)]
pub struct ParamDef {
    /// 模板里的拼法（错误话术与计划里用它）。
    pub name: String,
    /// 归一后的键：`-` 与 `_` 是同一个字符（E-12 ③）。
    pub key: String,
    pub kind: ParamKind,
    pub choices: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// 取自装置文档的哪条 fyo 路径（有则第 2 层按它取缺省，E-14）。
    pub from_device: Option<String>,
    pub note: String,
}

/// 一个输入端口的声明。
#[derive(Debug, Clone)]
pub struct Port {
    pub name: String,
    /// 装置端口要卡片还是清单（`card` / `manifest`）；其余端口为空。
    pub requires: String,
    pub primary: bool,
    pub optional: bool,
    /// 取数时要哪些 IDS（`measurements` 端口）。
    pub ids: Vec<String>,
    pub note: String,
}

/// 一条开关：一个名字 → 一组基础参数的值（E-18）。
#[derive(Debug, Clone)]
pub struct Switch {
    pub name: String,
    pub key: String,
    pub sets: Vec<(String, Node)>,
}

/// 一份场景模板，读成本层认得的形。
#[derive(Debug, Clone)]
pub struct Template {
    pub name: String,
    pub code: String,
    pub title: String,
    pub lines: Vec<String>,
    pub ports: Vec<Port>,
    pub common: Vec<String>,
    /// `point` / `selection`；空表示模板不限定 `time` 的形。
    pub time: String,
    pub vocab: Vec<ParamDef>,
    pub switches: Vec<Switch>,
    pub origin: Origin,
    pub path: Option<PathBuf>,
    /// 模板文档本身——它就是一份计划，合成时当第一份用。
    pub node: Node,
}

/// `-` 与 `_` 是同一个字符。
pub fn normalize(name: &str) -> String {
    name.replace('-', "_")
}

fn lang(n: Option<&Node>) -> String {
    match n {
        Some(Node::Str(s)) => s.clone(),
        Some(Node::Map(m)) => m
            .get("zh")
            .or_else(|| m.get("en"))
            .and_then(Node::as_str)
            .map(str::to_string)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn strings(n: Option<&Node>) -> Vec<String> {
    match n {
        Some(Node::List(l)) => l.iter().filter_map(Node::as_str).map(str::to_string).collect(),
        Some(Node::Array(a)) => a.as_str().map(|s| s.to_vec()).unwrap_or_default(),
        Some(Node::Str(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn flag(m: &crate::document::Map, key: &str) -> bool {
    matches!(m.get(key), Some(Node::Bool(true)))
}

impl Template {
    /// 按名取一个参数声明（归一后比较）。
    pub fn param(&self, name: &str) -> Option<&ParamDef> {
        let k = normalize(name);
        self.vocab.iter().find(|p| p.key == k)
    }

    /// 按名取一条开关。
    pub fn switch(&self, name: &str) -> Option<&Switch> {
        let k = normalize(name);
        self.switches.iter().find(|s| s.key == k)
    }

    /// 这个通用参数这条场景收不收（`fylite:common`）。
    pub fn takes_common(&self, name: &str) -> bool {
        let k = normalize(name);
        self.common.iter().any(|c| normalize(c) == k)
    }

    /// 主输入端口（`--input` 绑的那个）。
    pub fn primary_port(&self) -> Option<&Port> {
        self.ports.iter().find(|p| p.primary)
    }

    pub fn port(&self, name: &str) -> Option<&Port> {
        self.ports.iter().find(|p| p.name == name)
    }

    /// 这条场景认得的每一个名字：参数、开关、以及它收的通用参数。
    /// 用于「按名拒绝并列最接近的三个」。
    pub fn known_names(&self) -> Vec<String> {
        let mut out: Vec<String> = self.vocab.iter().map(|p| p.name.clone()).collect();
        out.extend(self.switches.iter().map(|s| s.name.clone()));
        out.extend(self.common.iter().cloned());
        out.sort();
        out.dedup();
        out
    }
}

/// Validate template/catalogue documents for bare keys missing the required `fylite:` prefix.
pub fn validate_template_keys(node: &Node) -> Result<(), String> {
    let Some(m) = node.as_map() else {
        return Err("template/catalogue document must be a JSON object".into());
    };
    for bare in ["ports", "vocabulary", "switches", "lines", "common", "time", "scenarios", "steps"] {
        if m.get(bare).is_some() {
            return Err(format!(
                "missing namespace prefix: `{bare}` must be written `fylite:{bare}` (bare keys are silently ignored)"
            ));
        }
    }
    Ok(())
}

/// 读一份场景模板。
pub fn template(name: &str) -> Option<Template> {
    let doc = document(name)?;
    if let Err(why) = validate_template_keys(&doc.node) {
        eprintln!("fy corpus: {}: {why}", doc.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| name.to_string()));
        return None;
    }
    let m = doc.node.as_map()?;
    let code = m
        .get("prescribes_code")
        .and_then(Node::as_map)
        .and_then(|c| c.get("id"))
        .and_then(Node::as_str)
        .unwrap_or("")
        .to_string();
    let ports = m
        .get("fylite:ports")
        .and_then(Node::as_map)
        .map(|pm| {
            pm.iter()
                .map(|(k, v)| {
                    let vm = v.as_map();
                    Port {
                        name: k.to_string(),
                        requires: vm
                            .and_then(|x| x.get("requires"))
                            .and_then(Node::as_str)
                            .unwrap_or("")
                            .to_string(),
                        primary: vm.map(|x| flag(x, "primary")).unwrap_or(false),
                        optional: vm.map(|x| flag(x, "optional")).unwrap_or(false),
                        ids: vm.map(|x| strings(x.get("ids"))).unwrap_or_default(),
                        note: vm.map(|x| lang(x.get("note"))).unwrap_or_default(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let vocab = m
        .get("fylite:vocabulary")
        .and_then(Node::as_map)
        .map(|vm| {
            vm.iter()
                .map(|(k, v)| {
                    let d = v.as_map();
                    let kind = match d.and_then(|x| x.get("type")).and_then(Node::as_str).unwrap_or("str") {
                        "bool" => ParamKind::Bool,
                        "int" => ParamKind::Int,
                        "float" => ParamKind::Float,
                        "choice" => ParamKind::Choice,
                        "time" => ParamKind::Time,
                        _ => ParamKind::Str,
                    };
                    ParamDef {
                        name: k.to_string(),
                        key: normalize(k),
                        kind,
                        choices: d.map(|x| strings(x.get("choices"))).unwrap_or_default(),
                        min: d.and_then(|x| x.get("min")).and_then(Node::as_f64),
                        max: d.and_then(|x| x.get("max")).and_then(Node::as_f64),
                        from_device: d
                            .and_then(|x| x.get("from_device"))
                            .and_then(Node::as_str)
                            .map(str::to_string),
                        note: d.map(|x| lang(x.get("note"))).unwrap_or_default(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let switches = m
        .get("fylite:switches")
        .and_then(Node::as_map)
        .map(|sm| {
            sm.iter()
                .map(|(k, v)| Switch {
                    name: k.to_string(),
                    key: normalize(k),
                    sets: v
                        .as_map()
                        .map(|x| x.iter().map(|(a, b)| (a.to_string(), b.clone())).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Template {
        name: name.to_string(),
        code,
        title: lang(m.get("title")),
        lines: strings(m.get("fylite:lines")),
        ports,
        common: strings(m.get("fylite:common")),
        time: m.get("fylite:time").and_then(Node::as_str).unwrap_or("").to_string(),
        vocab,
        switches,
        origin: doc.origin,
        path: doc.path,
        node: doc.node,
    })
}

// ───────────────────────────── 场景目录 ─────────────────────────────

/// 一条线。
#[derive(Debug, Clone)]
pub struct LineDef {
    pub name: String,
    pub title: String,
    pub default_scenario: String,
    pub conops: String,
}

/// 目录里的一行：一个场景，有没有模板、今天可不可跑、不然为什么。
#[derive(Debug, Clone)]
pub struct ScenarioRow {
    pub name: String,
    pub lines: Vec<String>,
    pub has_template: bool,
    pub code: String,
    pub parameters: usize,
    /// 数据里记的判定（E-8）。活的那个判定由内核的 code 表给，`fy list` 两个都打。
    pub runnable: bool,
    pub folded_into: Option<String>,
    pub reason: String,
}

/// 四条线与全部场景。
#[derive(Debug, Clone, Default)]
pub struct Catalogue {
    pub lines: Vec<LineDef>,
    pub scenarios: Vec<ScenarioRow>,
    pub origin: Option<Origin>,
}

impl Catalogue {
    pub fn line(&self, name: &str) -> Option<&LineDef> {
        self.lines.iter().find(|l| l.name == name)
    }

    pub fn scenario(&self, name: &str) -> Option<&ScenarioRow> {
        self.scenarios.iter().find(|s| s.name == name)
    }

    /// 一条线上的场景，按目录里的次序。
    pub fn of_line(&self, line: &str) -> Vec<&ScenarioRow> {
        self.scenarios.iter().filter(|s| s.lines.iter().any(|l| l == line)).collect()
    }

    pub fn line_names(&self) -> Vec<&str> {
        self.lines.iter().map(|l| l.name.as_str()).collect()
    }
}

/// 读场景目录（`scenario/lines.jsonld`）。
pub fn catalogue() -> Catalogue {
    let Some(doc) = document(INDEX_NAME) else { return Catalogue::default() };
    let Some(m) = doc.node.as_map() else { return Catalogue::default() };
    let lines = m
        .get("fylite:lines")
        .and_then(Node::as_map)
        .map(|lm| {
            lm.iter()
                .map(|(k, v)| {
                    let d = v.as_map();
                    LineDef {
                        name: k.to_string(),
                        title: d.map(|x| lang(x.get("title"))).unwrap_or_default(),
                        default_scenario: d
                            .and_then(|x| x.get("default"))
                            .and_then(Node::as_str)
                            .unwrap_or("")
                            .to_string(),
                        conops: d
                            .and_then(|x| x.get("conops"))
                            .and_then(Node::as_str)
                            .unwrap_or("")
                            .to_string(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let scenarios = m
        .get("fylite:scenarios")
        .and_then(Node::as_list)
        .map(|rows| {
            rows.iter()
                .filter_map(Node::as_map)
                .map(|r| ScenarioRow {
                    name: r.get("name").and_then(Node::as_str).unwrap_or("").to_string(),
                    lines: strings(r.get("lines")),
                    has_template: flag(r, "template"),
                    code: r.get("code").and_then(Node::as_str).unwrap_or("").to_string(),
                    parameters: r.get("parameters").and_then(Node::as_i64).unwrap_or(0) as usize,
                    runnable: flag(r, "runnable"),
                    folded_into: r.get("folded_into").and_then(Node::as_str).map(str::to_string),
                    reason: lang(r.get("reason")),
                })
                .collect()
        })
        .unwrap_or_default();
    Catalogue { lines, scenarios, origin: Some(doc.origin) }
}

// ───────────────────────────── 「你是不是要打这个」 ─────────────────────────────

fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// 最接近 `want` 的 `k` 个名字——按名拒绝时跟在后面的那一句。
///
/// ★门槛：编辑距离不超过名字长度的一半（至少 3）。没有近名时**不给建议**，
/// 因为一句凑数的「你是不是要…」比没有建议更费时间。
pub fn nearest<S: AsRef<str>>(want: &str, pool: &[S], k: usize) -> Vec<String> {
    let want_n = normalize(want);
    let limit = (want_n.len() / 2).max(3);
    let mut scored: Vec<(usize, String)> = pool
        .iter()
        .map(|c| (distance(&want_n, &normalize(c.as_ref())), c.as_ref().to_string()))
        .filter(|(d, _)| *d <= limit)
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    scored.dedup_by(|a, b| a.1 == b.1);
    scored.into_iter().take(k).map(|(_, n)| n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_documents_are_discovered_without_a_scenario_registry() {
        let root = std::env::temp_dir().join(format!("fy-external-corpus-{}",std::process::id()));
        std::fs::create_dir_all(root.join(SCENARIO_DIR)).expect("external corpus");
        std::fs::write(root.join(SCENARIO_DIR).join("caller_defined.jsonld"),
            r#"{"id":"caller-defined","type":"spo:ComputationPlan"}"#).expect("external document");
        use_roots(Some(vec![root.clone()]));
        let doc = document("caller_defined").expect("discovered caller document");
        assert_eq!(doc.origin,Origin::Root(root.clone()));
        assert_eq!(doc.node.get("id").and_then(Node::as_str),Some("caller-defined"));
        assert!(template_names().contains(&"caller_defined".to_string()));
        assert!(document("no_such_external_template").is_none());
        use_roots(None);
        std::fs::remove_dir_all(root).expect("remove external corpus");
    }

    #[test]
    fn nested_device_presets_keep_their_names_and_ignore_non_plans() {
        let root = std::env::temp_dir().join(format!("fy-device-corpus-{}", std::process::id()));
        let case = root.join("evolve/cases/iter");
        std::fs::create_dir_all(&case).expect("device cases");
        std::fs::write(case.join("nested-evolve-fixture.jsonld"),
            r#"{"id":"fixture","type":"fyo:ScenarioSpecification"}"#).expect("plan");
        std::fs::write(case.join("facts.jsonld"), r#"{"type":"fyo:DeviceDescription"}"#).expect("facts");
        use_roots(Some(vec![root.clone()]));
        let doc = preset("nested-evolve-fixture").expect("nested preset");
        assert_eq!(doc.path, Some(case.join("nested-evolve-fixture.jsonld")));
        assert!(presets().iter().all(|doc| doc.path != Some(case.join("facts.jsonld"))));
        use_roots(None);
        std::fs::remove_dir_all(root).expect("remove device cases");
    }

    #[test]
    fn nearest_suggests_only_when_it_is_close() {
        let pool = ["pointfit", "probefit", "vesselfit", "maxit"];
        assert_eq!(nearest("pointfi", &pool, 3), ["pointfit"]);
        assert!(nearest("chi0", &pool, 3).is_empty());
        //: 归一后比较：写 `mc-basis` 与 `mc_basis` 找到同一个
        assert_eq!(nearest("mc_basis", &["mc-basis"], 3), ["mc-basis"]);
    }

    #[test]
    fn template_validator_refuses_unprefixed_keys() {
        let bad = crate::json::parse(r#"{"id":"scenario/bad","vocabulary":{"x":{"type":"float"}}}"#).unwrap();
        let err = validate_template_keys(&bad).unwrap_err();
        assert!(err.contains("fylite:vocabulary"), "{err}");
    }
}
