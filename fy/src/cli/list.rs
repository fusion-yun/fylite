//! `list` —— 唯一的发现面：有什么可用。
//!
//! ```text
//! fy list devices [east]        fy list scenarios [reconstruction] [--line analysis]
//! fy list experiments [east]    fy list presets   [transport-iter-15ma]
//! fy list facts [device]        fy list kernel    fy list lines
//! ```
//!
//! 「有什么」在 `fy` 里有六类答案，而它们的形一样：一列名字、每个名字来自哪个根、
//! 今天能不能用。从前它们分挂在三条命令上（`data facts` · `case describe` · 翻目录），
//! 于是问得出口的前提是先知道装置归 `data`、场景归 `case`——这条命令词把那层先验
//! 知识收掉（`FYL-SDD-04` E-4 / E-24）。
//!
//! ★★**只读，且这条边界是它的用处**：不合成计划、不取数、不写记录、不开套接字。
//! 于是它在没有内核、没有网络、没有写权限的机器上仍然回答得了——而「这条命令**会**
//! 做什么」是 `run --dry-run` 的那一问，两者不重叠。
//!
//! ★装内核的只有 `kernel` 与 `scenarios` 的「门认不认」一列，且**装不上不是错**：
//! 那一列写「内核未找到」，其余照打。

use super::Args;
use crate::corpus::{self, Origin};
use crate::document::Node;
#[cfg(feature = "builtin-kernel")]
use crate::fyo_interface as fi;
use crate::json;
#[cfg(feature = "builtin-kernel")]
use crate::kernel::Kernel;

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}

fn die(msg: &str) -> ! {
    eprintln!("fy list: {msg}");
    std::process::exit(2);
}

/// 内核今天认哪些 code。装不上就是 `None`——不是错，是一列的取值。
#[cfg(feature = "builtin-kernel")]
fn door(args: &Args) -> Option<Vec<String>> {
    Kernel::load(args.flag("kernel").map(std::path::Path::new)).ok()?;
    Some(
        fi::BLOCKS
            .iter()
            .find(|b| b.name == "CASE_CODES")
            .map(|b| b.rows.iter().map(|r| format!("code/{}", r.key)).collect())
            .unwrap_or_default(),
    )
}

#[cfg(not(feature = "builtin-kernel"))]
fn door(_args: &Args) -> Option<Vec<String>> {
    None
}

/// 一个字符在终端上占几列。★CJK 是两列，而 `{:<16}` 数的是**字符**——一张
/// 中英混排的表因此会错位，而这条命令的产物就是表。判据取 East Asian Wide /
/// Fullwidth 的那几段（UAX #11），够这里用。
fn columns(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let u = c as u32;
            let wide = (0x1100..=0x115F).contains(&u)
                || (0x2E80..=0x303E).contains(&u)
                || (0x3041..=0x33FF).contains(&u)
                || (0x3400..=0x4DBF).contains(&u)
                || (0x4E00..=0x9FFF).contains(&u)
                || (0xA000..=0xA4CF).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0xF900..=0xFAFF).contains(&u)
                || (0xFE30..=0xFE6F).contains(&u)
                || (0xFF00..=0xFF60).contains(&u)
                || (0xFFE0..=0xFFE6).contains(&u)
                || (0x20000..=0x3FFFD).contains(&u);
            usize::from(wide) + 1
        })
        .sum()
}

/// 左对齐到 `n` 列，按显示宽度而不是字符数。
fn pad(s: &str, n: usize) -> String {
    let w = columns(s);
    format!("{s}{}", " ".repeat(n.saturating_sub(w)))
}

use super::{shown, BUILTIN};

/// 生效的搜索路径，写成 `$PATH` 的样子：冒号分隔，内置的那一档排在最前
/// （用户裁定 2026-09-08），其后是 `--facts` / `$FY_FACTS_PATH` 解析出来的那些根。
fn search_path(roots: &[std::path::PathBuf], built_in: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if built_in || roots.iter().any(|r| shown(r) == BUILTIN) {
        parts.push(BUILTIN.to_string());
    }
    //: ★后面只列**命令行或环境变量解析出来的**那些根：检出的暂存语料已经由
    //: `<buildin>` 说了，再打一次它的路径就是同一个根说两遍。
    parts.extend(roots.iter().filter(|r| shown(r) != BUILTIN).map(|r| shown(r)));
    parts.join(":")
}

fn as_json(args: &Args) -> bool {
    args.has("json") || args.flag("format") == Some("json")
}

fn print_json(node: &Node) {
    println!("{}", json::to_string(node, true));
}

fn map(pairs: Vec<(&str, Node)>) -> Node {
    let mut m = crate::document::Map::new();
    for (k, v) in pairs {
        m.insert(k, v);
    }
    Node::Map(m)
}

fn list(items: Vec<Node>) -> Node {
    Node::List(items)
}

// ───────────────────────────── scenarios ─────────────────────────────

fn scenarios(args: &Args) {
    let want: Vec<&str> = args.all("name");
    let line = args.flag("line");
    let cat = corpus::catalogue();
    if cat.scenarios.is_empty() {
        die("no external scenario catalogue; supply --cases or FY_CASES_PATH");
    }
    let codes = door(args);

    if want.is_empty() {
        let rows: Vec<&corpus::ScenarioRow> = match line {
            Some(l) => {
                if cat.line(l).is_none() {
                    die(&format!("no line `{l}`; they are {}", cat.line_names().join(", ")));
                }
                cat.of_line(l)
            }
            None => cat.scenarios.iter().collect(),
        };
        if as_json(args) {
            print_json(&list(
                rows.iter()
                    .map(|s| {
                        let live = codes.as_ref().map(|c| c.iter().any(|x| *x == s.code));
                        map(vec![
                            ("name", s.name.clone().into()),
                            ("lines", list(s.lines.iter().map(|l| l.clone().into()).collect())),
                            ("template", Node::Bool(s.has_template)),
                            ("code", s.code.clone().into()),
                            ("parameters", Node::Int(s.parameters as i64)),
                            ("runnable_declared", Node::Bool(s.runnable)),
                            ("runnable_kernel", live.map(Node::Bool).unwrap_or(Node::Null)),
                            ("reason", s.reason.clone().into()),
                        ])
                    })
                    .collect(),
            ));
            return;
        }
        println!("{} {} {} {:>5}  {}", pad("scenario", 16), pad("line", 14), pad("code", 22), "par", "today");
        for s in &rows {
            let today = verdict(s, codes.as_deref());
            println!(
                "{} {} {} {:>5}  {}",
                pad(&s.name, 16),
                pad(&s.lines.join(","), 14),
                pad(if s.code.is_empty() { "—" } else { &s.code }, 22),
                if s.parameters == 0 { "—".to_string() } else { s.parameters.to_string() },
                today
            );
        }
        //: ★只有**没有模板**的那些要逐条说理由；门认不认已经写在 today 一列里，
        //: 逐条重复同一句话只是把表推下屏幕。
        let mut said = false;
        for s in rows.iter().filter(|s| !s.has_template && !s.reason.is_empty()) {
            if !said {
                println!("\nno template, and why:");
                said = true;
            }
            println!("  {:<14} {}", s.name, s.reason);
        }
        if codes.is_none() {
            println!("\n(no kernel loaded, so `today` is what the catalogue declares, not what the door answers)");
        }
        return;
    }

    for name in want {
        let Some(t) = corpus::template(name) else {
            match cat.scenario(name) {
                Some(row) => die(&format!("`{name}` has no template: {}", row.reason)),
                None => {
                    let names = corpus::template_names();
                    let near = corpus::nearest(name, &names, 3);
                    let hint = if near.is_empty() { String::new() } else { format!("; did you mean {}?", near.join(", ")) };
                    die(&format!("no scenario `{name}`{hint}"));
                }
            }
        };
        let row = cat.scenario(name);
        if as_json(args) {
            print_json(&template_json(&t, row, codes.as_deref()));
            continue;
        }
        println!("{}  —  {}", t.name, t.title);
        println!("  code      {}", t.code);
        println!("  lines     {}", t.lines.join(", "));
        println!("  template  {}", t.origin);
        if let Some(r) = row {
            println!("  today     {}", verdict(r, codes.as_deref()));
            if !r.reason.is_empty() {
                println!("            {}", r.reason);
            }
        }
        if !t.common.is_empty() {
            println!("  common    {}", t.common.join(", "));
        }
        if !t.time.is_empty() {
            println!("  time      {} (a point, a window or a list — this scenario takes a {})", t.time, t.time);
        }
        if !t.ports.is_empty() {
            println!("\n  ports:");
            for p in &t.ports {
                let mut what = Vec::new();
                if p.primary {
                    what.push("primary (--input binds it)".to_string());
                }
                if p.optional {
                    what.push("optional".to_string());
                }
                if !p.requires.is_empty() {
                    what.push(format!("needs the device {}", p.requires));
                }
                if !p.ids.is_empty() {
                    what.push(format!("IDS {}", p.ids.join(", ")));
                }
                println!("    {:<14} {}", p.name, what.join(" · "));
                if !p.note.is_empty() {
                    println!("    {:<14} {}", "", p.note);
                }
            }
        }
        if !t.switches.is_empty() {
            println!("\n  switches (one name, a group of values):");
            for s in &t.switches {
                let sets: Vec<String> =
                    s.sets.iter().map(|(k, v)| format!("{k}={}", json::to_string(v, false))).collect();
                println!("    --{:<20} {}", s.name, sets.join(" "));
            }
        }
        println!("\n  parameters ({}):", t.vocab.len());
        println!("    {:<16} {:<8} {}", "name", "type", "range / from");
        for p in &t.vocab {
            let mut extra = Vec::new();
            if !p.choices.is_empty() {
                extra.push(p.choices.join(" | "));
            }
            if let Some(lo) = p.min {
                extra.push(format!(">= {lo}"));
            }
            if let Some(hi) = p.max {
                extra.push(format!("<= {hi}"));
            }
            if let Some(d) = &p.from_device {
                extra.push(format!("default from the device document ({d})"));
            }
            if !p.note.is_empty() {
                extra.push(p.note.clone());
            }
            println!("    {:<16} {:<8} {}", p.name, p.kind.name(), extra.join("; "));
        }
        println!("\n  `-` and `_` are the same character in a name; write a value with `=`.");
    }
}

fn verdict(s: &corpus::ScenarioRow, codes: Option<&[String]>) -> String {
    if !s.has_template {
        return match &s.folded_into {
            Some(f) => format!("no template — part of `{f}`"),
            None => "no template".to_string(),
        };
    }
    match codes {
        Some(c) => {
            if c.iter().any(|x| *x == s.code) {
                "runs".to_string()
            } else {
                "the kernel door does not carry this code".to_string()
            }
        }
        None => {
            if s.runnable {
                "declared runnable".to_string()
            } else {
                "declared not runnable".to_string()
            }
        }
    }
}

/// 一个场景模板的机器可读面 —— 与它上面那段人读的排版**同一批字段**。
fn template_json(t: &corpus::Template, row: Option<&corpus::ScenarioRow>,
                 codes: Option<&[String]>) -> Node {
    let ports: Vec<Node> = t.ports.iter()
        .map(|p| map(vec![
            ("name", p.name.clone().into()),
            ("primary", Node::Bool(p.primary)),
            ("optional", Node::Bool(p.optional)),
            ("requires", p.requires.clone().into()),
            ("ids", list(p.ids.iter().map(|i| i.clone().into()).collect())),
            ("note", p.note.clone().into()),
        ]))
        .collect();
    let switches: Vec<Node> = t.switches.iter()
        .map(|s| map(vec![
            ("name", s.name.clone().into()),
            ("sets", map(s.sets.iter().map(|(k, v)| (k.as_str(), v.clone())).collect())),
        ]))
        .collect();
    let parameters: Vec<Node> = t.vocab.iter()
        .map(|p| map(vec![
            ("name", p.name.clone().into()),
            ("key", p.key.clone().into()),
            ("kind", p.kind.name().into()),   //: 与人读那一栏同一个拼法
            ("choices", list(p.choices.iter().map(|c| c.clone().into()).collect())),
            ("min", p.min.map(Node::Float).unwrap_or(Node::Null)),
            ("max", p.max.map(Node::Float).unwrap_or(Node::Null)),
            ("from_device", p.from_device.clone().map(Node::from).unwrap_or(Node::Null)),
            ("note", p.note.clone().into()),
        ]))
        .collect();
    map(vec![
        ("name", t.name.clone().into()),
        ("title", t.title.clone().into()),
        ("code", t.code.clone().into()),
        ("lines", list(t.lines.iter().map(|l| l.clone().into()).collect())),
        ("template", t.origin.to_string().into()),
        ("path", t.path.as_ref().map(|p| p.display().to_string().into()).unwrap_or(Node::Null)),
        ("common", list(t.common.iter().map(|c| c.clone().into()).collect())),
        ("time", t.time.clone().into()),
        ("today", row.map(|r| verdict(r, codes).into()).unwrap_or(Node::Null)),
        ("reason", row.map(|r| r.reason.clone().into()).unwrap_or(Node::Null)),
        ("ports", list(ports)),
        ("switches", list(switches)),
        ("parameters", list(parameters)),
    ])
}

// ───────────────────────────── presets ─────────────────────────────

fn presets(args: &Args) {
    let want: Vec<&str> = args.all("name");
    let line = args.flag("line");
    let scenario = args.flag("scenario");
    let cat = corpus::catalogue();
    let all = corpus::presets();
    if all.is_empty() {
        println!(
            "no presets on the case path — roots: {}",
            corpus::roots().iter().map(|r| shown(r)).collect::<Vec<_>>().join(", ")
        );
        return;
    }
    if !want.is_empty() {
        for name in want {
            let Some(d) = all.iter().find(|d| d.name == name) else {
                let names: Vec<&str> = all.iter().map(|d| d.name.as_str()).collect();
                let near = corpus::nearest(name, &names, 3);
                let hint = if near.is_empty() { String::new() } else { format!("; did you mean {}?", near.join(", ")) };
                die(&format!("no preset `{name}`{hint}"));
            };
            println!("{}", json::to_string(&d.node, true));
        }
        return;
    }
    let rows: Vec<(&corpus::Doc, String, String)> = all
        .iter()
        .map(|d| {
            let m = d.node.as_map();
            let code = m
                .and_then(|x| x.get("prescribes_code"))
                .and_then(|v| v.as_map())
                .and_then(|c| c.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let device = m
                .and_then(|x| x.get("about_discharge"))
                .and_then(|v| v.as_map())
                .and_then(|a| a.get("performed_on"))
                .and_then(|v| v.as_map())
                .and_then(|p| p.get("title"))
                .and_then(|v| v.as_map())
                .and_then(|t| t.get("en"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            (d, code, device)
        })
        .filter(|(_, code, _)| {
            scenario.map(|s| *code == format!("code/{s}")).unwrap_or(true)
        })
        .filter(|(_, code, _)| {
            let Some(l) = line else { return true };
            let name = code.strip_prefix("code/").unwrap_or("");
            cat.scenario(name).map(|r| r.lines.iter().any(|x| x == l)).unwrap_or(false)
        })
        .collect();
    if as_json(args) {
        print_json(&list(
            rows.iter()
                .map(|(d, code, dev)| {
                    map(vec![
                        ("name", d.name.clone().into()),
                        ("code", code.clone().into()),
                        ("device", dev.clone().into()),
                        ("root", d.origin.to_string().into()),
                    ])
                })
                .collect(),
        ));
        return;
    }
    //: ★与装置表同一条：`from` 写路径。案例语料走的是**另一条**搜索路径
    //: （`corpus::roots()`），所以底下那一行说的是它，不是 facts 那条。
    println!("{} {} {} {}", pad("preset", 36), pad("code", 22), pad("device", 8), "from");
    for (d, code, dev) in &rows {
        let from = match &d.origin {
            Origin::Root(p) => shown(p),
        };
        println!(
            "{} {} {} {}",
            pad(&d.name, 36),
            pad(if code.is_empty() { "—" } else { code }, 22),
            pad(if dev.is_empty() { "—" } else { dev }, 8),
            from
        );
    }
    println!("\n{} presets; `fy list presets <name>` prints one, `fy run <name>.jsonld` runs it", rows.len());
    println!("cases: {}", search_path(&corpus::roots(), false));
}

// ───────────────────────────── kernel / lines ─────────────────────────────
#[cfg(feature = "builtin-kernel")]
fn kernel(args: &Args) {
    if as_json(args) {
        let loaded = Kernel::load(args.flag("kernel").map(std::path::Path::new));
        let codes: Vec<Node> = fi::BLOCKS.iter().find(|b| b.name == "CASE_CODES")
            .map(|b| b.rows.iter()
                .map(|r| map(vec![
                    ("code", format!("code/{}", r.key).into()),
                    ("entry", r.shape.into()),
                    ("kind", r.units.into()),
                    ("gloss", r.gloss.into()),
                    //: ★C-28: what this code's door actually READS.  The row's
                    //: gloss and the corpus's vocabulary are two other namings;
                    //: this is the layer a caller of `code/<x>` hands settings to.
                    ("parameters", code_params_json(r.key)),
                ]))
                .collect())
            .unwrap_or_default();
        let entries: Vec<Node> = fi::ENTRIES.iter()
            .map(|e| {
                let block = |name: &str| list(fi::BLOCKS.iter().find(|b| b.name == name)
                    .map(|b| b.rows.iter()
                        .map(|r| map(vec![("key", r.key.into()), ("units", r.units.into())]))
                        .collect())
                    .unwrap_or_default());
                map(vec![
                    ("entry", format!("entry/{}", e.name).into()),
                    ("dims", list(e.dims.iter().map(|d| (*d).into()).collect())),
                    ("params", block(e.params)),
                    ("input", block(e.input)),
                    ("out", block(e.out)),
                ])
            })
            .collect();
        let tables: Vec<Node> = fi::TABLES.iter()
            .filter(|t| !t.slots.is_empty())
            .map(|t| map(vec![
                ("table", t.name.into()),
                ("document", t.doc_type.into()),
                ("slots", list(t.slots.iter()
                    .map(|s| map(vec![
                        ("key", s.key.into()),
                        ("path", s.path.into()),
                        ("units", s.units.into()),
                    ]))
                    .collect())),
            ]))
            .collect();
        print_json(&map(vec![
            ("kernel", match &loaded {
                Ok(k) => map(vec![
                    ("loaded", Node::Bool(true)),
                    ("path", k.path.display().to_string().into()),
                    ("abi", k.abi_version.map(|v| Node::Int(v as i64)).unwrap_or(Node::Null)),
                ]),
                Err(e) => map(vec![
                    ("loaded", Node::Bool(false)),
                    ("reason", e.message.lines().next().unwrap_or("").into()),
                ]),
            }),
            ("codes", list(codes)),
            ("entries", list(entries)),
            ("tables", list(tables)),
        ]));
        return;
    }
    match Kernel::load(args.flag("kernel").map(std::path::Path::new)) {
        Ok(k) => println!(
            "kernel: {}  (abi {})",
            shown(&k.path),
            k.abi_version.map(|v| v.to_string()).unwrap_or_else(|| "in-process".into())
        ),
        Err(e) => println!("kernel: not loaded — {}", e.message.lines().next().unwrap_or("")),
    }
    println!("\ncodes the kernel completes (code/<code> · the corpus's own vocabulary):");
    if let Some(b) = fi::BLOCKS.iter().find(|b| b.name == "CASE_CODES") {
        for r in b.rows {
            println!("  code/{:<12} -> {:<12} [{}]  {}", r.key, r.shape, r.units, r.gloss);
            //: ★C-28 (2026-09-12): the code layer's parameter face, declared at
            //: last.  One line per door, the settings in name order, `key=default`
            //: when it has one and `key!` when it is required; `--json` carries the
            //: type and the reading function beside each.
            if let Some(c) = fi::CODES.iter().find(|c| c.name == r.key) {
                if !c.params.is_empty() {
                    let shown: Vec<String> = c.params.iter().map(|p| {
                        if p.required { format!("{}!", p.key) }
                        else if p.default.is_empty() { p.key.to_string() }
                        else { format!("{}={}", p.key, p.default) }
                    }).collect();
                    println!("    reads ({}): {}", shown.len(), shown.join(" "));
                }
            }
        }
    }
    println!("\nraw entries (entry/<name> · the declared blocks, nothing converted):");
    for e in fi::ENTRIES {
        println!("  entry/{:<12} dims {:?}", e.name, e.dims);
        for (role, name) in [("params", e.params), ("input", e.input), ("out", e.out)] {
            if let Some(b) = fi::BLOCKS.iter().find(|b| b.name == name) {
                let rows: Vec<String> = b.rows.iter().map(|r| format!("{}[{}]", r.key, r.units)).collect();
                println!("    {role:<6} {}", rows.join(" "));
            }
        }
    }
    println!("\noutput documents (fyo path per kernel slot):");
    for t in fi::TABLES {
        if t.slots.is_empty() {
            continue;
        }
        println!("  {} ({}):", t.doc_type, t.name);
        for s in t.slots {
            println!("    {:<12} {} [{}]", s.key, s.path, s.units);
        }
    }
}

#[cfg(not(feature = "builtin-kernel"))]
fn kernel(args: &Args) {
    if as_json(args) {
        print_json(&map(vec![
            (
                "kernel",
                map(vec![
                    ("loaded", Node::Bool(false)),
                    ("builtin", Node::Bool(false)),
                    ("reason", "built-in fyKernel disabled in this build".into()),
                ]),
            ),
            ("codes", list(Vec::new())),
            ("entries", list(Vec::new())),
            ("tables", list(Vec::new())),
        ]));
        return;
    }
    println!("kernel: built-in fyKernel disabled in this build (enable feature `builtin-kernel` or use external operators)");
}

/// One code's declared parameter face as JSON rows (C-28).
///
/// ★Empty for a code whose door reads no settings at all (`code/cocos`,
/// `code/channels`, `code/shape`): an empty surface is a fact about that
/// door, not a gap in the declaration.
#[cfg(feature = "builtin-kernel")]
fn code_params_json(code: &str) -> Node {
    let Some(c) = fi::CODES.iter().find(|c| c.name == code) else { return list(Vec::new()) };
    list(c.params.iter().map(|p| map(vec![
        ("key", p.key.into()),
        ("type", p.value_type.into()),
        ("default", if p.default.is_empty() { Node::Null } else { p.default.into() }),
        ("required", Node::Bool(p.required)),
        ("read_by", p.via.into()),
    ])).collect())
}

fn lines(args: &Args) {
    let cat = corpus::catalogue();
    if as_json(args) {
        print_json(&list(
            cat.lines
                .iter()
                .map(|l| {
                    map(vec![
                        ("name", l.name.clone().into()),
                        ("title", l.title.clone().into()),
                        ("default", l.default_scenario.clone().into()),
                        ("conops", l.conops.clone().into()),
                        ("scenarios", Node::Int(cat.of_line(&l.name).len() as i64)),
                    ])
                })
                .collect(),
        ));
        return;
    }
    println!("{} {} {} {:>9}  {}", pad("line", 10), pad("title", 16), pad("default", 16), "scenarios", "CONOPS");
    for l in &cat.lines {
        println!(
            "{} {} {} {:>9}  {}",
            pad(&l.name, 10),
            pad(&l.title, 16),
            pad(&l.default_scenario, 16),
            cat.of_line(&l.name).len(),
            l.conops
        );
    }
    println!("\n`fy run <line>` runs that line's default scenario; `fy list scenarios --line <line>` lists them.");
}

/// Run one `list` subcommand (`args.command == ["list", <sub>]`).
pub fn run(args: &Args) {
    //: a closed pipe ends a listing, it is not a panic (`| head`)
    unsafe { signal(13, 0) };
    match args.word(1) {
        "devices" | "experiments" | "facts" | "platform" => {
            sp_data::cli::with_program("fy", || sp_data::cli::list::run(args));
            return;
        }
        _ => {}
    }
    super::apply_facts(args);
    let given = args.all("cases");
    if !given.is_empty() {
        corpus::use_roots(Some(corpus::parse_roots(given)));
    }
    for line in corpus::problems() {
        eprintln!("fy list: {line}");
    }
    match args.word(1) {
        "scenarios" => scenarios(args),
        "presets" => presets(args),
        "kernel" => kernel(args),
        "lines" => lines(args),
        "builtins" => super::workflow::run_builtins(args),
        "ops" => super::workflow::run_ops(args),
        other => die(&format!("unknown list subcommand {other:?}; --help has the usage")),
    }
}
