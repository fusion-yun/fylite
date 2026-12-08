//! FyLite host operations over the SpData safe Rust API.

use crate::document::Node;
use std::path::Path;

/// Linked SpData crate release identity (`<version>+<commit>`).
pub fn identity() -> &'static str {
    sp_data::IDENTITY
}

/// Supported SpData Rust host API contract version.
pub fn api_contract_version() -> u32 {
    sp_data::api::API_CONTRACT_VERSION
}

/// Run one operation over typed documents and return SpData's error message on failure.
pub fn call(op: &str, req: &Node) -> Result<Node, String> {
    let mut owned: Option<Node> = None;
    if req.get("facts").is_none() {
        let effective = effective_roots_annotated()?;
        let mut r = req.clone();
        r.set(
            "facts",
            Node::List(effective.into_iter().map(|(_, p)| Node::Str(p.display().to_string())).collect()),
        )
        .ok();
        owned = Some(r);
    }
    if req.get("facts_manager").is_none() {
        if let Some((manager, generation)) = facts_manager() {
            let mut r = owned.take().unwrap_or_else(|| req.clone());
            r.set("facts_manager", manager.into()).ok();
            if let Some(gen) = generation {
                r.set("facts_generation", gen.into()).ok();
            }
            owned = Some(r);
        }
    }
    let req = owned.as_ref().unwrap_or(req);
    let response = sp_data::api::call(op, req)
        .map_err(|error| error.message().trim().to_owned())?;
    let mut result = response.inlined();
    if op == "facts_info" {
        if crate::embedded_facts::FLAVOUR != "none" {
            result.set("flavour", crate::embedded_facts::FLAVOUR.into()).map_err(|e| e.to_string())?;
        }
        let n = crate::embedded_facts::entries() as i64;
        if n > 0 || crate::embedded_facts::FLAVOUR != "none" {
            result.set("embedded", Node::Int(n)).map_err(|e| e.to_string())?;
            result.set("bundled_root", Node::Str("<buildin>".into())).map_err(|e| e.to_string())?;
        }
    }
    Ok(result)
}

/// The measurement-chain request keys of the device-resolution contract (`sp_data::api::OPS_DOC`).
///
/// ★★2026-09-30 (PLAN F-37 route (a)): these are the names fy **sends**, so they belong with the
/// other request keys this module spells (`"shot"`, `"ids"`, `"policy"`, …) — not with the data
/// layer's types.
pub const CHAIN_KEY: &str = "measurement_chain";
/// The plural a resolution document declares (`measurement_chains`).
pub const CHAINS_KEY: &str = "measurement_chains";

/// The facts corpus roots THIS THREAD searches, in order — the host's own setting (`--facts`,
/// `$SP_FACTS_PATH`, the checkout's `facts/`, the corpus compiled into the binary).
///
/// [`call`] attaches these roots to requests without an explicit facts field.
pub fn set_roots(roots: Option<Vec<std::path::PathBuf>>) {
    ROOTS.with(|cell| *cell.borrow_mut() = roots.unwrap_or_default());
}

/// Split a `--facts` value (or the environment's) into roots via `sp_data::facts::parse_roots`.
pub fn parse_roots<I, S>(items: I) -> Vec<std::path::PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    sp_data::facts::parse_roots(items)
}

/// Ordered effective facts roots with origin tags (`"cli"`, `"env"`, `"builtin"`),
/// resolved directly through the `sp_data::facts` frontend.
pub fn effective_roots_annotated() -> Result<Vec<(String, std::path::PathBuf)>, String> {
    let cli = roots();
    let builtin = crate::embedded_facts::root()?;
    sp_data::facts::effective_roots_annotated(&cli, builtin.as_deref())
}

/// Explicitly named CLI or environment roots that do not exist or are not directories
/// (builtin sentinel tokens excluded), delegated to `sp_data::facts::problems_for`.
pub fn root_problems() -> Vec<String> {
    sp_data::facts::problems_for(&roots())
}

/// Set the facts roots (the name the command lines call it by).
///
/// ★★2026-09-30 (PLAN F-37): this used to set **both** sides — fy's own and the data layer's
/// thread-local, which `crate::facts::find` / `entries` were still reading.  The last such reader
/// is gone, so it is now exactly [`set_roots`]; the name stays because it is what the callers say.
pub fn use_roots(roots: Option<Vec<std::path::PathBuf>>) {
    set_roots(roots);
}

/// The roots this thread was told to search (empty when none).
pub fn roots() -> Vec<std::path::PathBuf> {
    ROOTS.with(|cell| cell.borrow().clone())
}

/// Bind an optional SpData managed facts root and generation SHA256 for this thread.
pub fn use_facts_manager(manager: Option<String>, generation: Option<String>) {
    FACTS_MANAGER.with(|cell| {
        *cell.borrow_mut() = manager.map(|m| (m, generation));
    });
}

fn facts_manager() -> Option<(String, Option<String>)> {
    FACTS_MANAGER.with(|cell| cell.borrow().clone())
}

std::thread_local! {
    static ROOTS: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    static FACTS_MANAGER: std::cell::RefCell<Option<(String, Option<String>)>> = const { std::cell::RefCell::new(None) };
}

/// The `input` key of a DOC-ref: a file path.
pub fn input_path(p: &Path) -> Node {
    let mut m = Node::map();
    m.set("path", p.display().to_string().into()).ok();
    m
}

/// The `input` key of a DOC-ref: the document's text inline (the data layer detects the format,
/// JSON or YAML).
pub fn input_text(t: &str) -> Node {
    let mut m = Node::map();
    m.set("text", t.into()).ok();
    m
}

/// A request with just an `input` / `input` + `ids`.
pub fn request(input: Node, ids: Option<&str>) -> Node {
    let mut req = Node::map();
    req.set("input", input).ok();
    if let Some(ids) = ids {
        req.set("ids", ids.into()).ok();
    }
    req
}

/// `read` — the whole document (or a path inside it) — for an input DOC-ref.
pub fn read(input: Node) -> Option<Node> {
    call("read", &request(input, None)).ok()
}

/// `read` on a file.
pub fn read_path(p: &Path) -> Option<Node> {
    read(input_path(p))
}

/// `read` on inline text.
pub fn read_text(t: &str) -> Option<Node> {
    read(input_text(t))
}

/// `read` with `raw`: the tree exactly as it is on disk / in the text — for JSON or YAML that is
/// not a document (a machine manifest, an assembly, a card), and for checking the reader.
pub fn read_raw(input: Node) -> Option<Node> {
    let mut req = request(input, None);
    req.set("raw", true.into()).ok();
    call("read", &req).ok()
}

/// `read --raw` on a file.
pub fn read_raw_path(p: &Path) -> Option<Node> {
    read_raw(input_path(p))
}

/// `read --raw` on inline text.
pub fn read_raw_text(t: &str) -> Option<Node> {
    read_raw(input_text(t))
}

/// `resolve_device` — a device card resolved by shot and measurement chain.
pub fn resolve_device(req: &Node) -> Result<Node, String> {
    call("resolve_device", req)
}

/// `info` — what a file is, and what it holds (the data layer's own `sp data info`).
pub fn info(input: Node, ids: Option<&str>) -> Result<Node, String> {
    call("info", &request(input, ids))
}

/// The DD SpData carries: `{version, names: [...]}`.
///
/// Cached for the process: the set is a constant of the library, and the membership test below
/// sits inside per-key loops.
pub fn ids_names() -> Option<&'static Node> {
    static NAMES: std::sync::OnceLock<Option<Node>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| call("ids_names", &Node::map()).ok()).as_ref()
}

/// The fields a listing shows of a manifest document (`manifest {path}`).
pub fn manifest(path: &std::path::Path) -> Result<Node, String> {
    let mut req = Node::map();
    req.set("path", path.display().to_string().into()).ok();
    call("manifest", &req)
}

/// Fetch a URL into the download cache: `(file, sha256, from the cache)`.
pub fn http_get(url: &str) -> Result<(std::path::PathBuf, String, bool), String> {
    let mut req = Node::map();
    req.set("url", url.into()).ok();
    let a = call("http_get", &req)?;
    let path = a.get("path").and_then(|v| v.as_str()).ok_or("http_get: no file came back")?;
    Ok((
        std::path::PathBuf::from(path),
        a.get("sha256").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        matches!(a.get("cached"), Some(Node::Bool(true))),
    ))
}

/// Is `text` a time selection this build understands?  Asked of the data layer, so the sentence a
/// reader gets for a bad time is the same one the fetch would have given — and the host carries no
/// second parser.
pub fn time_sel(text: &str) -> Result<(), String> {
    let mut req = Node::map();
    req.set("text", text.into()).ok();
    call("time_sel", &req).map(|_| ())
}

/// The device corpus **compiled into** the linked library: `{flavour, embedded}`.
///
/// Cached: it is a build fact of the library (fixed with the corpus, `FYL-SDD-03` A-14).
pub fn facts_info() -> Option<&'static Node> {
    static INFO: std::sync::OnceLock<Option<Node>> = std::sync::OnceLock::new();
    INFO.get_or_init(|| call("facts_info", &Node::map()).ok()).as_ref()
}

/// How many entries the compiled-in corpus carries (`facts_info`).
pub fn facts_embedded() -> i64 {
    facts_info().and_then(|n| n.get("embedded")).and_then(|v| v.as_i64()).unwrap_or(0)
}

/// The pseudo-root the compiled-in corpus is shown as (`facts_info`).
pub fn facts_bundled_root() -> &'static str {
    facts_info().and_then(|n| n.get("bundled_root")).and_then(|v| v.as_str()).unwrap_or("")
}

/// The checkout's staged corpus (`dist/facts`), when this executable sits in one — the same
/// discovery the library makes (`facts_info`'s `repo_facts`).
pub fn facts_repo_facts() -> Option<std::path::PathBuf> {
    facts_info()
        .and_then(|n| n.get("repo_facts"))
        .and_then(|v| v.as_str())
        .map(std::path::PathBuf::from)
}

/// The environment variable a search path comes from (`facts_info`).
pub fn facts_env() -> &'static str {
    facts_info().and_then(|n| n.get("env")).and_then(|v| v.as_str()).unwrap_or("")
}

/// Which flavour of the device corpus the linked library carries (`internal` / `none` / …).
pub fn facts_flavour() -> &'static str {
    facts_info()
        .and_then(|n| n.get("flavour"))
        .and_then(|v| v.as_str())
        .unwrap_or("none")
}

/// Is `name` one of the IDS names the data layer's DD carries?
pub fn is_ids(name: &str) -> bool {
    ids_names()
        .and_then(|n| n.get("names"))
        .map(|v| v.as_str_list().iter().any(|x| *x == name))
        .unwrap_or(false)
}

/// The ids a domain carries (`facts {list: domain}`), `catalogue` included — the answer the
/// command line's `list` shows.
pub fn facts_ids(domain: &str) -> Vec<String> {
    let mut req = Node::map();
    req.set("list", domain.into()).ok();
    facts(&req)
        .ok()
        .and_then(|n| n.get("ids").map(|v| v.as_str_list().iter().map(|s| s.to_string()).collect()))
        .unwrap_or_default()
}

/// One entry's document (`facts {doc: [domain, id]}`).
pub fn facts_doc(domain: &str, id: &str) -> Option<Node> {
    let mut req = Node::map();
    req.set("doc", Node::List(vec![Node::Str(domain.into()), Node::Str(id.into())])).ok();
    facts(&req).ok()
}

/// Where an entry lives: `(root, dir)` — the search root it was found under, and its own
/// directory (the data layer owns that layout: `facts {locate: [domain, id]}`).
pub fn facts_locate(domain: &str, id: &str) -> Option<Locate> {
    let mut req = Node::map();
    req.set("locate", Node::List(vec![Node::Str(domain.into()), Node::Str(id.into())])).ok();
    let a = facts(&req).ok()?;
    Some(Locate {
        root: std::path::PathBuf::from(a.get("root").and_then(|v| v.as_str())?),
        dir: std::path::PathBuf::from(a.get("dir").and_then(|v| v.as_str())?),
        manifest: a.get("manifest").and_then(|v| v.as_str()).map(std::path::PathBuf::from),
        manifest_rel: a.get("manifest_rel").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        document: a.get("document").and_then(|v| v.as_str()).map(std::path::PathBuf::from),
        text: a.get("text").and_then(|v| v.as_str()).map(str::to_string),
    })
}

/// Where an entry lives, and whether a manifest describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Locate {
    /// The search root it was found under.
    pub root: std::path::PathBuf,
    /// The entry's own directory.
    pub dir: std::path::PathBuf,
    /// The manifest that describes it, when one does.
    pub manifest: Option<std::path::PathBuf>,
    /// That manifest's path relative to the entry (for messages), as the data layer spells it.
    pub manifest_rel: String,
    /// The entry's own document file — read THIS for the record's bytes (`storage_uri`, `sha256`);
    /// a re-serialised tree would not be the same file.  A bundled entry has none.
    pub document: Option<std::path::PathBuf>,
    /// The document's text (file or compiled in) — what a record keeps, byte for byte.
    pub text: Option<String>,
}

/// One entry of a domain, with the paths a listing renders.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryInfo {
    pub id: String,
    pub root: std::path::PathBuf,
    /// The licence book, when the entry carries one.
    pub rights: Option<std::path::PathBuf>,
    /// The entry's own document.
    pub document: Option<std::path::PathBuf>,
    /// The manifest that describes it, when one does.
    pub manifest: Option<std::path::PathBuf>,
}

/// The entries of a domain, with their paths (`facts {list: domain}`).
pub fn facts_entries(domain: &str) -> Vec<EntryInfo> {
    let mut req = Node::map();
    req.set("list", domain.into()).ok();
    let Ok(a) = facts(&req) else { return Vec::new() };
    a.get("entries")
        .map(|v| v.as_list().unwrap_or_default())
        .unwrap_or_default()
        .iter()
        .map(|e| {
            let path = |k: &str| e.get(k).and_then(|v| v.as_str()).map(std::path::PathBuf::from);
            EntryInfo {
                id: e.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                root: e.get("root").and_then(|v| v.as_str()).map(std::path::PathBuf::from).unwrap_or_default(),
                rights: path("rights"),
                document: path("document"),
                manifest: path("manifest"),
            }
        })
        .collect()
}

/// The domains the search path carries (`facts {domains: true}`).
pub fn facts_domains() -> Vec<String> {
    let mut req = Node::map();
    req.set("domains", true.into()).ok();
    facts(&req)
        .ok()
        .and_then(|a| a.get("domains").map(|v| v.as_str_list().iter().map(|s| s.to_string()).collect()))
        .unwrap_or_default()
}

/// One shot of a machine and the slice documents it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub machine: String,
    pub shot: String,
    pub root: std::path::PathBuf,
    pub dir: std::path::PathBuf,
    /// `(time in seconds, slice document)` — the corpus's index; which one to use for a requested
    /// time is the host's choice.
    pub slices: Vec<(f64, std::path::PathBuf)>,
    /// The shot's manifest, when it has one.
    pub manifest: Option<std::path::PathBuf>,
}

/// A machine's shots and their slices (`facts {shots: [experiment, machine]}`).
pub fn facts_shots(machine: Option<&str>) -> Vec<Shot> {
    let mut req = Node::map();
    let value = match machine {
        Some(m) => Node::List(vec![Node::Str("experiment".into()), Node::Str(m.into())]),
        //: no machine named: EVERY machine's shots (the listing's own view)
        None => Node::Str("experiment".into()),
    };
    req.set("shots", value).ok();
    let Ok(a) = facts(&req) else { return Vec::new() };
    a.get("shots")
        .map(|v| v.as_list().unwrap_or_default())
        .unwrap_or_default()
        .iter()
        .map(|s| Shot {
            machine: s.get("machine").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            shot: s.get("shot").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            root: std::path::PathBuf::from(s.get("root").and_then(|v| v.as_str()).unwrap_or_default()),
            dir: std::path::PathBuf::from(s.get("dir").and_then(|v| v.as_str()).unwrap_or_default()),
            slices: s
                .get("slices")
                .map(|v| v.as_list().unwrap_or_default())
                .unwrap_or_default()
                .iter()
                .filter_map(|sl| {
                    let at = sl.get("time").and_then(|v| v.as_f64())?;
                    let p = sl.get("path").and_then(|v| v.as_str())?;
                    Some((at, std::path::PathBuf::from(p)))
                })
                .collect(),
            manifest: s.get("manifest").and_then(|v| v.as_str()).map(std::path::PathBuf::from),
        })
        .collect()
}

/// One entry's resolution document (`facts {resolution: [domain, id]}`).
pub fn facts_resolution(domain: &str, id: &str) -> Option<Node> {
    let mut req = Node::map();
    req.set("resolution", Node::List(vec![Node::Str(domain.into()), Node::Str(id.into())])).ok();
    facts(&req).ok()
}

/// `facts` — the corpus: `{list: domain}` · `{doc: [domain, id]}` · `{resolution: [domain, id]}`.
pub fn facts(req: &Node) -> Result<Node, String> {
    call("facts", req)
}
