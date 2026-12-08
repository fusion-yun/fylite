//! Which devices does the **linked** corpus carry?  (the machine-readable half of
//! `tools/facts-publish.py --list`, which the site build used to ask python for.)
//!
//! ★★2026-10-01 (user ruling "finish removing python"): `build-site.sh` compares every case's
//! `fylite:device` against "the devices this build ships".  That list is a fact of the **library**
//! (its compiled-in corpus plus whatever the facts path names), so it is asked here — one call to
//! the same operation the rest of the host uses — rather than through a python publisher.
//!
//! Prints one `device/<id>` per line, sorted; nothing when the corpus is empty.
fn main() {
    let mut ids: Vec<String> = fy_host::data_ops::facts_entries("device")
        .into_iter()
        .map(|e| e.id)
        .filter(|id| id != "catalogue")
        .collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        println!("device/{id}");
    }
}
