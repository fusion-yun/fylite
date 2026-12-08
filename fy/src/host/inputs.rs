//! CLI data-layer adapter. The document library never opens endpoints.
use crate::case::*;
use crate::{checksum::sha256_hex, document::Node, json};
use std::path::{Path, PathBuf};
fn err<T>(m: impl Into<String>) -> Result<T, CaseError> {
    Err(CaseError(m.into()))
}
pub fn resolve_inputs(plan: &Plan, base: &Path) -> Result<ResolvedInputs, CaseError> {
    resolve_inputs_any(plan, &[base])
}

/// 同上，但**逐条**在几个基目录里找（第一个找到的赢）。
///
/// ★★2026-09-05 实测的一个死角。一份计划里的输入可以有两种来路：预设自带的那些
/// 相对**语料目录**，而 `--device` / 取回的测量落在**记录目录**里。调用方从前的写法是
/// 「整份按语料目录解析，不行就整份按记录目录再来一遍」——那是**全有或全无**的，
/// 于是一份两种来路都有的计划**两次都失败**，而报出来的是第一次的错（第二次的被
/// `Err(_)` 丢掉了）。表现是 `fy run <场景> --device <id>` 说 `device.jsonld` 不在
/// 语料目录里——而它明明就在刚写好的记录目录里。
/// `facts:<domain>/<ident>/<file>` → that file in the entry the facts search path
/// resolves (`facts::find`: the first root that carries `<domain>/<ident>`).
///
/// ★★Why a scheme and not a relative path (PLAN H-21).  A device card is generated
/// into the public checkout's `dist/facts/` from fydoc's A-Box; a plan kept in the
/// kernel repository cannot point there with a path without naming a second checkout,
/// and copying the card back is what retiring `machine_desc/` undid.  The search path
/// is already how every other reader finds a card (`--facts`, `$FYLITE_FACTS`, the
/// checkout's `dist/facts`), so the plan names the entry and the host says where it is.
pub(crate) fn facts_endpoint(e: &str) -> Option<Result<PathBuf, String>> {
    let (e_path, query) = match e.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (e, None),
    };
    let rest = e_path.strip_prefix("facts:")?.trim_start_matches('/');
    let mut it = rest.splitn(3, '/');
    let (Some(domain), Some(ident)) = (it.next(), it.next().filter(|s| !s.is_empty())) else {
        return Some(Err(format!("`{e}`: a facts endpoint is facts:<domain>/<ident>/<file>, or facts:<domain>/<ident>?shot=N")));
    };
    let file = it.next().filter(|s| !s.is_empty());
    //: ★one op (PLAN F-37): where the entry lives — the root it was found under and its own
    //: directory (the layout is the data layer's, so it answers it)
    let Some(crate::data_ops::Locate { root, dir, .. }) =
        crate::data_ops::facts_locate(domain, ident)
    else {
        let roots: Vec<String> = crate::data_ops::roots()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        return Some(Err(format!(
            "`{e}`: no facts root carries {domain}/{ident} (roots: {})",
            if roots.is_empty() {
                "none".to_string()
            } else {
                roots.join(", ")
            }
        )));
    };
    //: ★★`facts:<domain>/<ident>?shot=N&measurement_chain=<chain>` — the ENTRY, resolved at use
    //: time through `device_resolve` (user rulings R-S1 / R-S2 + the 2026-09-13 rulings that the rule
    //: lives only in the runtime and that the measurement chain decides the device configuration):
    //: no generated variant file to keep in step with the rule.
    let Some(file) = file else {
        return Some(resolved_entry(e, domain, ident, query));
    };
    let p = dir.join(file);
    if !p.is_file() {
        return Some(Err(format!(
            "`{e}`: {} is not a file (facts root {})",
            p.display(),
            root.display()
        )));
    }
    Some(match query {
        None => Ok(p.clone()),
        Some(q) => card_covers_shot(e, &p, q).map(|_| p.clone()),
    })
}

/// A facts entry resolved for `?shot=N&measurement_chain=<chain>` (each optional) — the card
/// resolved by the runtime's rule, `strict` (a plan pins its shot: a default that does not cover it
/// is refused), written once under the temp directory by content hash so the record's checksum
/// names what ran.  ★Any other key — `provider`, `basis` included — is refused by name.
fn resolved_entry(
    e: &str,
    domain: &str,
    ident: &str,
    query: Option<&str>,
) -> Result<PathBuf, String> {
    //: ★one op (PLAN F-37): the card and its resolution document go to the data layer's own
    //: `resolve_device` — `strict` included (a plan pins its shot: a default that does not cover it
    //: is refused THERE, not by a second rule here).  Any other query key — `provider`, `basis`
    //: included — is refused by name.
    let mut shot: Option<i64> = None;
    let mut chain: Option<String> = None;
    for kv in query.unwrap_or("").split('&').filter(|s| !s.is_empty()) {
        match kv.split_once('=') {
            Some(("shot", v)) => {
                shot = Some(
                    v.parse::<i64>()
                        .map_err(|_| format!("`{e}`: ?shot= wants a shot number, got `{v}`"))?,
                )
            }
            Some((k, v)) if k == crate::data_ops::CHAIN_KEY && !v.is_empty() => {
                chain = Some(v.to_string())
            }
            _ => {
                let key = kv.split_once('=').map(|(k, _)| k).unwrap_or(kv);
                return Err(format!(
                    "`{e}`: `{key}` is not a query key of a resolved facts entry — it takes ?shot=N&measurement_chain=<chain> \
                     only (a provider or a channel basis is not requested: the measurement chain decides, user ruling \
                     2026-09-13), got `{kv}`"
                ));
            }
        }
    }
    let res_node = crate::data_ops::facts_resolution(domain, ident).ok_or_else(|| format!(
        "`{e}`: {domain}/{ident} ships no resolution document, so it cannot be resolved by shot or measurement chain — name a card file"))?;
    let card_node = crate::data_ops::facts_doc(domain, ident)
        .ok_or_else(|| format!("`{e}`: the entry carries no document"))?;
    let res = json::to_string(&res_node, false);
    let text = json::to_string(&card_node, false);
    let mut req = Node::map();
    req.set("card", crate::data_ops::input_text(&text)).ok();
    req.set("resolution", crate::data_ops::input_text(&res))
        .ok();
    req.set("form", "document".into()).ok();
    req.set("strict", true.into()).ok();
    if let Some(s) = shot {
        req.set("shot", Node::Int(s)).ok();
    }
    if let Some(c) = chain {
        req.set("measurement_chain", c.into()).ok();
    }
    let a = crate::data_ops::resolve_device(&req).map_err(|x| format!("`{e}`: {x}"))?;
    let doc = a
        .get("document")
        .cloned()
        .ok_or_else(|| format!("`{e}`: the data layer resolved no document"))?;
    let out = json::to_string(&doc, true);
    let dir = std::env::temp_dir().join("fylite-resolved-devices");
    std::fs::create_dir_all(&dir).map_err(|x| format!("`{e}`: {}: {x}", dir.display()))?;
    let p = dir.join(format!(
        "{}-{}.jsonld",
        ident,
        &sha256_hex(out.as_bytes())[..16]
    ));
    if !p.is_file() {
        std::fs::write(&p, &out).map_err(|x| format!("`{e}`: {}: {x}", p.display()))?;
    }
    Ok(p)
}

/// ★★`facts:…/<card>?shot=N` — the card must SAY it holds for that shot (PLAN H-35 option 2,
/// user ruling 2026-09-13).  EAST's provider choice differs by shot AND by the measurement chain
/// (user ruling 2026-09-13: the measurement chain decides the device configuration), so a card for a
/// measurement is generated as a variant (`tools/abox-to-facts.py --shot N --measurement-chain C`)
/// that records `_selection` and `_valid_shots`.  A card that records no range was generated for no
/// shot: refused.
pub(crate) fn card_covers_shot(e: &str, card: &Path, query: &str) -> Result<(), String> {
    let mut shot: Option<i64> = None;
    for kv in query.split('&').filter(|s| !s.is_empty()) {
        match kv.split_once('=') {
            Some(("shot", v)) => {
                shot = Some(
                    v.parse::<i64>()
                        .map_err(|_| format!("`{e}`: ?shot= wants a shot number, got `{v}`"))?,
                )
            }
            _ => {
                return Err(format!(
                    "`{e}`: the only query a facts endpoint takes is ?shot=N, got `{kv}`"
                ))
            }
        }
    }
    let Some(shot) = shot else { return Ok(()) };
    let node = crate::data_ops::read_raw_path(card).ok_or_else(|| {
        format!(
            "`{e}`: {}: the data layer could not read it",
            card.display()
        )
    })?;
    let selection = node
        .get("_selection")
        .map(|s| json::to_string(s, false))
        .unwrap_or_else(|| "none recorded".into());
    //: ★the coverage comparison is the runtime rule's own — asked over the ABI (`card_covers`), not
    //: re-implemented here; the op answers with the range as the command line shows it
    let mut req = Node::map();
    req.set("card", crate::data_ops::input_path(card)).ok();
    req.set("shot", Node::Int(shot)).ok();
    let a = crate::data_ops::call("card_covers", &req).map_err(|x| format!("`{e}`: {x}"))?;
    if matches!(a.get("covers"), Some(Node::Bool(true))) {
        return Ok(());
    }
    match a.get("range").and_then(|v| v.as_str()) {
        Some(r) => Err(format!(
            "`{e}`: the card holds for shots {r} (selection {selection}) and shot {shot} is outside it"
        )),
        None => Err(format!("`{e}`: shot {shot} asked, but the card records no `_valid_shots` — it was generated for no shot; regenerate it with `tools/abox-to-facts.py --shot {shot} --measurement-chain …`")),
    }
}

pub fn resolve_inputs_any(plan: &Plan, bases: &[&Path]) -> Result<ResolvedInputs, CaseError> {
    let mut slots = Vec::new();
    let mut resolved = Vec::new();
    for b in &plan.inputs {
        let raw_override =
            plan.bar() == crate::graph_lifecycle::PORT && b.port == crate::graph_lifecycle::PORT;
        let raw = raw_override || raw_document_port(plan, &b.port);
        let (mut r, endpoint) = fy_kernel::document::bound::resolve_in_memory_binding(
            plan,
            b,
            raw_override,
            &mut slots,
        )?;
        if let Some(e) = endpoint {
            let facts_path = match facts_endpoint(&e) {
                Some(found) => {
                    Some(found.map_err(|why| CaseError(format!("input `{}`: {why}", b.port)))?)
                }
                None => None,
            };
            let path = e.strip_prefix("file://").unwrap_or(&e);
            let path = path.strip_prefix("file+json://").unwrap_or(path);
            let path = path.split('#').next().unwrap_or(path);
            let rel = Path::new(path);
            let p = if let Some(fp) = &facts_path {
                fp.clone()
            } else if rel.is_absolute() {
                rel.to_path_buf()
            } else {
                //: 逐个基目录试，第一个存在的赢；都不在就拿第一个来报错——那是最可能
                //: 是「作者本来想指哪里」的那一个。
                bases
                    .iter()
                    .map(|b| b.join(rel))
                    .find(|q| q.is_file())
                    .unwrap_or_else(|| bases[0].join(rel))
            };
            if !p.is_file() {
                let looked = bases
                    .iter()
                    .map(|b| b.join(rel).display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                return err(format!(
                    "input `{}`: `{}` is not a file (looked at {looked})",
                    b.port, e
                ));
            }
            let bytes =
                std::fs::read(&p).map_err(|x| CaseError(format!("{}: {x}", p.display())))?;
            r.source_path = Some(if p.is_absolute() {
                p.clone()
            } else {
                std::env::current_dir()
                    .map_err(|x| CaseError(x.to_string()))?
                    .join(&p)
            });
            r.sha256 = Some(sha256_hex(&bytes));
            r.bytes = Some(bytes.len());
            r.storage_uri = Some(e.clone());
            if raw {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|x| CaseError(format!("input `{}`: {}: {x}", b.port, p.display())))?;
                let node = json::parse(text).map_err(|x| {
                    CaseError(format!("input `{}`: {}: {x:?}", b.port, p.display()))
                })?;
                if node.as_map().is_none() {
                    return err(format!(
                        "input `{}`: this document port expects a JSON object",
                        b.port
                    ));
                }
                r.docs.push(node);
                resolved.push(r);
                continue;
            }
            //: ★one op (PLAN F-37): the entry's documents, each named by the IDS it holds — the
            //: `<ids>_<occurrence>` key convention stays in the data layer (`Bundle::keys` /
            //: `get_occ` used to be called from here)
            let mut req = Node::map();
            req.set("input", crate::data_ops::input_path(&p)).ok();
            let docs = crate::data_ops::call("read_docs", &req)
                .map_err(|x| CaseError(format!("input `{}`: {}: {x}", b.port, p.display())))?;
            let mut any = false;
            for d in docs
                .get("documents")
                .and_then(|v| v.as_list())
                .unwrap_or_default()
            {
                let ids = d
                    .get("ids")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let doc = d.get("document").cloned().unwrap_or(Node::Null);
                let got = flatten(&ids, &doc, &mut slots);
                any |= !got.is_empty();
                r.slots.extend(got);
                r.docs.push(doc);
            }
            if !any {
                //: a raw entry's port: the file may be a bare numeric array
                let text = String::from_utf8_lossy(&bytes);
                if let Some(v) = json::parse(&text).ok().and_then(|n| numbers_of(&n)) {
                    r.slots.push(b.port.clone());
                    slots.push((b.port.clone(), v));
                //: ★a YAML document (the generated device card, `<id>_device.yaml`) is not JSON:
                //: parsing it as JSON refused a complete card before the kernel saw it (PLAN H-21)
                } else if let Some(node) = json::parse(&text)
                    .ok()
                    .or_else(|| crate::data_ops::read_raw_path(&p))
                {
                    //: ★★A document with no leaf the FLAT door names is not an
                    //: error: the tree door takes documents whole, and the
                    //: documents it takes whole are exactly the ones with no
                    //: flat spelling.  A device description
                    //: (`@type: fylite:DeviceDescription/1`) is the case that
                    //: made this visible — it carries coils, a channel map and
                    //: a wall, none of which is an IDS leaf, and this branch
                    //: refused it before the kernel ever saw it (measured
                    //: 2026-09-07: `fy run design breakdown --bind device=…`
                    //: died at compose on a complete, correct device).
                    //:
                    //: ★So it is handed on, and the note says what happened.
                    //: A code that really needed leaves refuses by name, and
                    //: its sentence is the better one — `no profiles: bind
                    //: core_profiles/profiles_1d …` beats「holds no slot」.
                    r.unresolved = Some(format!(
                        "no leaf the flat door names; handed to the kernel whole ({})",
                        ids_of_doc(&node).unwrap_or_else(|| "an untyped document".into())
                    ));
                    r.docs.push(node);
                } else {
                    return err(format!(
                        "input `{}`: {} is neither a fyo document nor a numeric array",
                        b.port,
                        p.display()
                    ));
                }
            }
        }
        if r.slots.is_empty() && r.storage_uri.is_none() && r.docs.is_empty() {
            r.open = true;
        }
        resolved.push(r);
    }
    Ok((slots, resolved))
}
