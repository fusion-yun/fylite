//! Consumer regression checks for the SpData Rust dependency.
//! Runs against both the pinned release and an explicitly staged candidate; no pin update.
#![forbid(unsafe_code)]

use fy_host::{data_ops, document::{Array, Node}, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::Instant,
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "fy-spdata-compat-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).expect("fresh scratch directory");
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> Node {
    json::parse(r#"{"@type":"fyo:magnetics","values":[[1.25,-0.0,3.5],[4.25,5.5,6.75]],"channels":[-9223372036854775808,0,9223372036854775807],"units":"T","provenance":"synthetic host compatibility fixture"}"#)
        .expect("fixture")
}

fn assert_values(n: &Node) {
    let field = n.get("values").and_then(Node::as_array).expect("f64 field");
    assert_eq!(field.shape, [2, 3]);
    assert_eq!(
        field
            .as_f64()
            .expect("f64 payload")
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        [1.25f64, -0.0, 3.5, 4.25, 5.5, 6.75]
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>()
    );
    let channels = n
        .get("channels")
        .and_then(Node::as_array)
        .expect("channel array");
    assert_eq!(channels.shape, [3]);
    assert_eq!(
        channels.as_i64().expect("i64 payload"),
        [i64::MIN, 0, i64::MAX]
    );
    assert_eq!(n.get("units").and_then(Node::as_str), Some("T"));
    assert_eq!(
        n.get("provenance").and_then(Node::as_str),
        Some("synthetic host compatibility fixture")
    );
}

#[test]
fn rust_identity_and_error_mapping() {
    if let Ok(expected) = std::env::var("FY_SPDATA_EXPECTED_ID") {
        assert_eq!(sp_data::IDENTITY, expected);
    }
    let error = sp_data::api::call("not-an-operation", &sp_data::document::Node::map())
        .expect_err("unknown operation");
    assert_eq!(error.status(), -1);
    assert!(!error.message().is_empty());
    assert!(data_ops::call("read", &Node::map()).is_err());
    let scratch = Scratch::new();
    let request = data_ops::request(data_ops::input_path(&scratch.0.join("missing.nc")), None);
    assert!(data_ops::call("read", &request).is_err());
}

#[test]
fn binary_side_channel_survives_result_release() {
    let request = r#"{"input":{"@type":"fyo:magnetics","values":[[1.25,-0.0,3.5],[4.25,5.5,6.75]],"channels":[-9223372036854775808,0,9223372036854775807],"units":"T","provenance":"synthetic host compatibility fixture"},"raw":true,"arrays":"binary"}"#;
    let input = sp_data::json::parse(request).expect("request");
    let response = sp_data::api::call("read", &input).expect("Rust response");
    assert_eq!(response.arrays.len(), 2);
    assert!(response.to_json().len() < 1024);
    drop(response);
    let request = json::parse(request).expect("request");
    assert_values(&data_ops::call("read", &request).expect("host tree reconstruction"));
}

#[test]
fn host_preserves_inlined_nonfinite_measurements() {
    let mut request = json::parse(
        r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"json"}"#,
    ).unwrap();
    request.set("input/scalar", Node::Float(f64::NAN)).unwrap();
    let array = fy_host::document::Array::f64(vec![2], vec![1.25, f64::NAN]).unwrap();
    request.set("input/values", Node::Array(array)).unwrap();
    let answer = data_ops::call("read", &request).unwrap();
    assert!(answer.get("scalar").and_then(Node::as_f64).unwrap().is_nan());
    let values = answer.get("values").and_then(Node::as_array).unwrap().to_f64().unwrap();
    assert_eq!(values[0], 1.25);
    assert!(values[1].is_nan());
}

#[test]
fn host_roundtrip_json_hdf5_netcdf_zarr() {
    let scratch = Scratch::new();
    for extension in ["json", "h5", "nc", "zarr"] {
        let path = scratch.0.join(format!("magnetics.{extension}"));
        let mut request = Node::map();
        request.set("input", fixture()).expect("input");
        request
            .set("output", path.to_str().expect("path").into())
            .expect("output");
        request.set("layout", "fyo".into()).expect("layout");
        data_ops::call("convert", &request).expect("host convert");
        let mut request = data_ops::request(data_ops::input_path(&path), None);
        request.set("path", "magnetics".into()).expect("IDS");
        request.set("arrays", "binary".into()).expect("binary");
        assert_values(&data_ops::call("read", &request).expect("host readback"));
        println!("host-roundtrip={extension} PASS");
    }
}

#[test]
fn thread_local_facts_roots_and_explicit_override() {
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let first = Scratch::new();
                let second = Scratch::new();
                for root in [&first.0, &second.0] {
                    let entry = root.join("device/compat");
                    std::fs::create_dir_all(&entry).expect("entry");
                    std::fs::write(entry.join("compat_device.yaml"), "name: compat\n")
                        .expect("card");
                }
                data_ops::set_roots(Some(vec![first.0.clone()]));
                assert_eq!(
                    data_ops::facts_locate("device", "compat")
                        .expect("thread root")
                        .root,
                    first.0
                );
                let mut request = json::parse(r#"{"locate":["device","compat"]}"#).expect("locate");
                request
                    .set(
                        "facts",
                        Node::List(vec![second.0.to_str().expect("path").into()]),
                    )
                    .expect("override");
                let found = data_ops::facts(&request).expect("explicit root");
                assert_eq!(found.get("root").and_then(Node::as_str), second.0.to_str());
                assert_eq!(
                    data_ops::facts_locate("device", "compat")
                        .expect("root unchanged")
                        .root,
                    first.0
                );
                data_ops::set_roots(None);
            });
        }
    });
}

#[test]
fn large_arrays_use_binary_results_in_parallel() {
    std::thread::scope(|scope| {
        for thread in 0..4 {
            scope.spawn(move || {
                // The current host's request encoding is textual; this checks the RESULT path.
                let data = (0..100_003).map(|i| format!("{}.25", i + thread)).collect::<Vec<_>>().join(",");
                let request = format!(r#"{{"input":{{"@type":"fyo:magnetics","values":[{data}]}},"raw":true,"arrays":"binary"}}"#);
                let request = json::parse(&request).expect("request");
                let n = data_ops::call("read", &request).expect("binary host result");
                let a = n.get("values").and_then(Node::as_array).expect("array");
                assert_eq!(a.shape, [100_003]);
                let v = a.as_f64().expect("f64");
                assert_eq!(v[0], f64::from(thread) + 0.25);
                assert_eq!(v[100_002], f64::from(thread) + 100_002.25);
            });
        }
    });
}

fn record_evidence(section: &str, payload: serde_json::Value) {
    let Ok(path) = std::env::var("FYLITE_SP_SAFE_RUST_OUT") else {
        return;
    };
    if path.trim().is_empty() {
        return;
    }
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().expect("evidence lock");
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&s).ok())
        .unwrap_or_default();
    root.insert(section.to_string(), payload);
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&serde_json::Value::Object(root)).expect("json"),
    )
    .expect("write evidence");
}

fn proc_status_kb(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix(key)?
                    .trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
        })
        .unwrap_or(0)
}

#[test]
fn safe_api_contract_send_sync_and_blob_boundaries() {
    use sp_data::api::{self, ApiError, Blob, Context, Response};
    use sp_data::document::{Array as SpArray, ArrayData as SpArrayData, Node as SpNode};

    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Context>();
    assert_send_sync::<ApiError>();
    assert_send_sync::<Blob>();
    assert_send_sync::<Response>();
    assert_send_sync::<SpNode>();
    assert_send_sync::<SpArray>();
    assert_send_sync::<SpArrayData>();

    assert_eq!(data_ops::api_contract_version(), 1);
    assert_eq!(sp_data::VERSION, "0.4.1");
    assert_eq!(sp_data::BUILD_COMMIT, "21295d86");
    let expected_id =
        std::env::var("FY_SPDATA_EXPECTED_ID").unwrap_or_else(|_| "0.4.1+21295d86".into());
    assert_eq!(data_ops::identity(), expected_id);

    // Rank-0 scalar f64 (-0.0 bit-exact)
    let neg_zero_bytes = (-0.0f64).to_le_bytes();
    let rank0 = Blob::from_le_bytes("f64", vec![], &neg_zero_bytes).expect("rank-0 f64 blob");
    assert_eq!(rank0.shape, Vec::<usize>::new());
    assert_eq!(rank0.as_f64_slice().unwrap()[0].to_bits(), (-0.0f64).to_bits());

    // Zero-extent 2D f64
    let zero_ext = Blob::from_le_bytes("f64", vec![0, 3], &[]).expect("zero-extent f64 blob");
    assert_eq!(zero_ext.shape, vec![0, 3]);
    assert_eq!(zero_ext.len(), 0);
    assert!(zero_ext.validate().is_ok());

    // 2D non-finite f64 and 1D extremal i64 blobs
    let f64_vals = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0f64];
    let f64_bytes: Vec<u8> = f64_vals.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mat_blob = Blob::from_le_bytes("f64", vec![2, 2], &f64_bytes).expect("2D f64 blob");
    let mat_slice = mat_blob.as_f64_slice().unwrap();
    assert_eq!(mat_slice.len(), 4);
    for (got, want) in mat_slice.iter().zip(f64_vals.iter()) {
        assert_eq!(got.to_bits(), want.to_bits());
    }
    let i64_vals = [i64::MIN, 0, i64::MAX];
    let i64_bytes: Vec<u8> = i64_vals.iter().flat_map(|v| v.to_le_bytes()).collect();
    let int_blob = Blob::from_le_bytes("i64", vec![3], &i64_bytes).expect("1D i64 blob");
    assert_eq!(int_blob.as_i64_slice().unwrap(), &i64_vals);

    // Rejections: unsupported dtype, short byte length, shape-product overflow
    assert!(Blob::from_le_bytes("f32", vec![1], &[0u8; 4]).is_err());
    assert!(Blob::from_le_bytes("f64", vec![1], &[0u8; 7]).is_err());
    assert!(Blob::from_le_bytes("f64", vec![usize::MAX, 2], &[]).is_err());

    // Public mutable Blob::shape guard
    let mut bad_blob =
        Blob::from_le_bytes("f64", vec![2], &[0u8; 16]).expect("valid 2-elem blob");
    bad_blob.shape = vec![99];
    assert!(bad_blob.validate().is_err());
    let mut bad_req = sp_data::json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true}"#).unwrap();
    let ph = bad_blob.placeholder(0);
    bad_req.set("input/values", ph).unwrap();
    let mut bad_attached = BTreeMap::new();
    bad_attached.insert(0u32, bad_blob);
    let err = api::call_with(&Context::sp(), "read", &bad_req, &bad_attached)
        .expect_err("mutated Blob::shape must be refused");
    assert_eq!(err.status(), -1);

    // String arrays stay out of numeric Blob side channel, preserved in Node::Array
    let str_arr = SpArray::str(vec![2], vec!["alpha".into(), "beta".into()]).unwrap();
    assert!(Blob::from_array(str_arr).is_none());
    let mut str_req = json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true}"#).unwrap();
    str_req
        .set(
            "input/labels",
            Node::Array(Array::str(vec![2], vec!["coil_a".into(), "coil_b".into()]).unwrap()),
        )
        .unwrap();
    let str_resp = data_ops::call("read", &str_req).expect("read string array");
    assert_eq!(
        str_resp.get("labels").and_then(Node::as_array).unwrap().as_str().unwrap(),
        &["coil_a".to_string(), "coil_b".to_string()]
    );

    // Explicit Context + attached Blob round-trip via call_with without JSON bloat
    let mut ok_req =
        sp_data::json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"binary"}"#)
            .unwrap();
    ok_req.set("input/values", mat_blob.placeholder(0)).unwrap();
    ok_req.set("input/channels", int_blob.placeholder(1)).unwrap();
    let mut attached = BTreeMap::new();
    attached.insert(0u32, mat_blob);
    attached.insert(1u32, int_blob);
    let resp = api::call_with(&Context::sp(), "read", &ok_req, &attached).expect("call_with");
    let json_len = resp.to_json().len();
    assert!(json_len < 1024, "unexpected JSON bloat: {json_len}");
    assert_eq!(resp.arrays.len(), 2);
    for (got, want) in resp.arrays[0].as_f64_slice().unwrap().iter().zip(f64_vals.iter()) {
        assert_eq!(got.to_bits(), want.to_bits());
    }
    assert_eq!(resp.arrays[1].as_i64_slice().unwrap(), &i64_vals);

    record_evidence(
        "contract",
        serde_json::json!({
            "api_contract_version": data_ops::api_contract_version(),
            "identity": data_ops::identity(),
            "version": sp_data::VERSION,
            "commit": sp_data::BUILD_COMMIT,
            "msrv": "1.98.1",
            "send_sync_verified": true,
            "rank0_neg_zero_bit_exact": true,
            "zero_extent_verified": true,
            "mutated_shape_status": err.status(),
            "call_with_json_bytes": json_len,
            "str_array_preserved": true
        }),
    );
}

#[test]
fn resource_guards_and_error_containment() {
    let scratch = Scratch::new();

    // Native Node::Array exact bit preservation (no request JSON text serialization)
    let f64_vals = vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0f64];
    let i64_vals = vec![i64::MIN, 0, i64::MAX];
    let mut req = json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"binary"}"#).unwrap();
    req.set(
        "input/values",
        Node::Array(Array::f64(vec![2, 2], f64_vals.clone()).unwrap()),
    )
    .unwrap();
    req.set(
        "input/channels",
        Node::Array(Array::i64(vec![3], i64_vals.clone()).unwrap()),
    )
    .unwrap();
    let res = data_ops::call("read", &req).expect("native Node::Array read");
    let got_f64 = res.get("values").and_then(Node::as_array).unwrap().as_f64().unwrap();
    for (g, w) in got_f64.iter().zip(f64_vals.iter()) {
        assert_eq!(g.to_bits(), w.to_bits());
    }
    assert_eq!(
        res.get("channels").and_then(Node::as_array).unwrap().as_i64().unwrap(),
        &i64_vals[..]
    );

    // zarr_write + zarr_read round-trip + refuse overwriting existing store
    let zarr_store = scratch.0.join("guarded.zarr");
    let mut zw_req = Node::map();
    zw_req.set("output", zarr_store.to_str().unwrap().into()).unwrap();
    zw_req.set("path", "/signal".into()).unwrap();
    zw_req
        .set(
            "metadata",
            json::parse(
                r#"{"zarr_format":3,"node_type":"array","shape":[2,2],"data_type":"float64","chunk_grid":{"name":"regular","configuration":{"chunk_shape":[2,2]}},"chunk_key_encoding":{"name":"default","configuration":{"separator":"/"}},"fill_value":0.0,"codecs":[{"name":"bytes","configuration":{"endian":"little"}}]}"#,
            )
            .unwrap(),
        )
        .unwrap();
    zw_req
        .set(
            "data",
            Node::Array(Array::f64(vec![2, 2], vec![1.0, -0.0, 3.5, 4.25]).unwrap()),
        )
        .unwrap();
    data_ops::call("zarr_write", &zw_req).expect("zarr_write fresh store");

    let mut zr_req = Node::map();
    zr_req.set("source", zarr_store.to_str().unwrap().into()).unwrap();
    zr_req.set("path", "/signal".into()).unwrap();
    zr_req.set("arrays", "binary".into()).unwrap();
    let zr_res = data_ops::call("zarr_read", &zr_req).expect("zarr_read back");
    let read_vals = zr_res.get("data").and_then(Node::as_array).unwrap().as_f64().unwrap();
    assert_eq!(
        read_vals.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        [1.0f64, -0.0, 3.5, 4.25].iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );

    let overwrite_err = data_ops::call("zarr_write", &zw_req).expect_err("refuse overwrite");
    assert!(overwrite_err.contains("exists") || !overwrite_err.is_empty());
    let zr_after = data_ops::call("zarr_read", &zr_req).expect("original store preserved");
    assert_eq!(
        zr_after.get("data").and_then(Node::as_array).unwrap().as_f64().unwrap()[0],
        1.0
    );

    // Structured ApiError containment (status -1 / -2, no panics)
    let e_op = sp_data::api::call("no_such_op", &sp_data::document::Node::map()).unwrap_err();
    assert_eq!(e_op.status(), -1);
    let mut bad_time = sp_data::document::Node::map();
    bad_time.set("text", "not-a-time-selection".into()).unwrap();
    let e_time = sp_data::api::call("time_sel", &bad_time).unwrap_err();
    assert_eq!(e_time.status(), -1);
    let mut bad_zarr = sp_data::document::Node::map();
    bad_zarr.set("source", zarr_store.to_str().unwrap().into()).unwrap();
    bad_zarr.set("path", "/signal".into()).unwrap();
    bad_zarr.set("start", sp_data::json::parse("[0,0]").unwrap()).unwrap();
    let e_zarr_bounds = sp_data::api::call("zarr_read", &bad_zarr).unwrap_err();
    assert_eq!(e_zarr_bounds.status(), -1);
    let e_missing = sp_data::api::call(
        "read",
        &sp_data::json::parse(
            &format!(r#"{{"input":{{"path":"{}"}}}}"#, scratch.0.join("absent.nc").display()),
        )
        .unwrap(),
    )
    .unwrap_err();
    assert_eq!(e_missing.status(), -2);

    record_evidence(
        "guards",
        serde_json::json!({
            "native_nonfinite_bit_exact": true,
            "zarr_roundtrip_and_no_overwrite": true,
            "unknown_op_status": e_op.status(),
            "bad_time_sel_status": e_time.status(),
            "zarr_start_without_shape_status": e_zarr_bounds.status(),
            "missing_file_status": e_missing.status()
        }),
    );
}

#[test]
fn production_perf_rss_and_8thread_concurrency() {
    use sp_data::api::{self, Blob, Context};

    const N: usize = 1_000_000;
    let payload: Vec<f64> = (0..N).map(|i| (i as f64) * 0.125 - 10.0).collect();

    // Native Node::Array 1M benchmark
    let mut native_req =
        json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"binary"}"#).unwrap();
    native_req
        .set("input/values", Node::Array(Array::f64(vec![N], payload.clone()).unwrap()))
        .unwrap();
    let t0 = Instant::now();
    let native_res = data_ops::call("read", &native_req).expect("native 1M read");
    let native_1m_ms = t0.elapsed().as_secs_f64() * 1e3;
    let native_got = native_res.get("values").and_then(Node::as_array).unwrap().as_f64().unwrap();
    assert_eq!(native_got.len(), N);
    assert_eq!(native_got[0], payload[0]);
    assert_eq!(native_got[N - 1], payload[N - 1]);

    // Attached Blob 1M benchmark
    let blob_bytes: Vec<u8> = payload.iter().flat_map(|v| v.to_le_bytes()).collect();
    let blob = Blob::from_le_bytes("f64", vec![N], &blob_bytes).expect("1M blob");
    let mut blob_req =
        sp_data::json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"binary"}"#)
            .unwrap();
    blob_req.set("input/values", blob.placeholder(0)).unwrap();
    let mut attached = BTreeMap::new();
    attached.insert(0u32, blob);
    let t1 = Instant::now();
    let blob_res = api::call_with(&Context::sp(), "read", &blob_req, &attached).expect("blob 1M read");
    let blob_1m_ms = t1.elapsed().as_secs_f64() * 1e3;
    let blob_1m_json_bytes = blob_res.to_json().len();
    assert!(blob_1m_json_bytes < 1024);
    assert_eq!(blob_res.arrays[0].as_f64_slice().unwrap().len(), N);
    let blob_1m_throughput_mb_s = ((N * 8) as f64 / (1024.0 * 1024.0)) / (blob_1m_ms / 1e3).max(1e-6);

    // 4-format canonical fixture round-trip
    let fixture_text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/libsp_compat/input.json"
    ))
    .expect("canonical fixture");
    let fixture_node = json::parse(&fixture_text).expect("parse canonical fixture");
    let fixture_scratch = Scratch::new();
    let mut fixture_roundtrip_ms = serde_json::Map::new();
    for ext in ["json", "h5", "nc", "zarr"] {
        let out_path = fixture_scratch.0.join(format!("eq.{ext}"));
        let t_fmt = Instant::now();
        let mut c_req = Node::map();
        c_req.set("input", fixture_node.clone()).unwrap();
        c_req.set("output", out_path.to_str().unwrap().into()).unwrap();
        c_req.set("layout", "fyo".into()).unwrap();
        data_ops::call("convert", &c_req).expect("convert canonical fixture");
        let mut r_req = data_ops::request(data_ops::input_path(&out_path), None);
        r_req.set("path", "equilibrium".into()).unwrap();
        r_req.set("arrays", "binary".into()).unwrap();
        let read_back = data_ops::call("read", &r_req).expect("readback canonical fixture");
        let elapsed_ms = t_fmt.elapsed().as_secs_f64() * 1e3;
        let bphi = read_back
            .get("time_slice/0/profiles_2d/0/b_field_phi")
            .and_then(Node::as_array)
            .unwrap();
        assert_eq!(bphi.shape, [2, 3]);
        assert_eq!(bphi.as_f64().unwrap(), &[2.0, 2.0, 2.0, 1.5, 1.5, 1.5]);
        fixture_roundtrip_ms.insert(ext.to_string(), serde_json::json!(elapsed_ms));
    }

    // 8-thread concurrency stress test (facts isolation + h5/nc/zarr + binary + error path)
    std::thread::scope(|scope| {
        for tid in 0..8usize {
            let fx = fixture_node.clone();
            scope.spawn(move || {
                let s = Scratch::new();
                let dev_id = format!("dev_t{tid}");
                let card_dir = s.0.join("device").join(&dev_id);
                std::fs::create_dir_all(&card_dir).unwrap();
                std::fs::write(
                    card_dir.join(format!("{dev_id}_device.yaml")),
                    format!("name: {dev_id}\n"),
                )
                .unwrap();
                data_ops::set_roots(Some(vec![s.0.clone()]));
                let loc = data_ops::facts_locate("device", &dev_id).expect("locate thread card");
                assert_eq!(loc.root, s.0);

                for ext in ["h5", "nc", "zarr"] {
                    let p = s.0.join(format!("t{tid}.{ext}"));
                    let mut c = Node::map();
                    c.set("input", fx.clone()).unwrap();
                    c.set("output", p.to_str().unwrap().into()).unwrap();
                    c.set("layout", "fyo".into()).unwrap();
                    data_ops::call("convert", &c).expect("thread convert");
                    let mut r = data_ops::request(data_ops::input_path(&p), None);
                    r.set("path", "equilibrium".into()).unwrap();
                    r.set("arrays", "binary".into()).unwrap();
                    let back = data_ops::call("read", &r).expect("thread read");
                    let bphi = back
                        .get("time_slice/0/profiles_2d/0/b_field_phi")
                        .and_then(Node::as_array)
                        .unwrap()
                        .as_f64()
                        .unwrap();
                    assert_eq!(bphi, &[2.0, 2.0, 2.0, 1.5, 1.5, 1.5]);
                }

                let arr_vals: Vec<f64> = (0..65_536).map(|k| (k as f64) + (tid as f64) * 0.5).collect();
                let mut breq = json::parse(r#"{"input":{"@type":"fyo:magnetics"},"raw":true,"arrays":"binary"}"#).unwrap();
                breq.set("input/values", Node::Array(Array::f64(vec![65_536], arr_vals.clone()).unwrap())).unwrap();
                let bres = data_ops::call("read", &breq).expect("thread binary read");
                let bgot = bres.get("values").and_then(Node::as_array).unwrap().as_f64().unwrap();
                assert_eq!(bgot[0], arr_vals[0]);
                assert_eq!(bgot[65_535], arr_vals[65_535]);

                assert!(data_ops::call("not-an-op", &Node::map()).is_err());
                data_ops::set_roots(None);
            });
        }
    });

    let vm_hwm_kb = proc_status_kb("VmHWM:");
    let vm_rss_kb = proc_status_kb("VmRSS:");
    record_evidence(
        "perf_concurrency",
        serde_json::json!({
            "threads": 8,
            "vm_hwm_kb": vm_hwm_kb,
            "vm_rss_kb": vm_rss_kb,
            "native_1m_ms": native_1m_ms,
            "blob_1m_ms": blob_1m_ms,
            "blob_1m_throughput_mb_s": blob_1m_throughput_mb_s,
            "blob_1m_json_bytes": blob_1m_json_bytes,
            "fixture_roundtrip_ms": fixture_roundtrip_ms
        }),
    );
}

#[test]
fn graph_resume_keeps_the_original_directory_and_revalidates_artifacts() {
    let scratch = Scratch::new();
    let input_dir = scratch.0.join("inputs");
    std::fs::create_dir(&input_dir).unwrap();
    let source = input_dir.join("seed.jsonld");
    let input = r#"{"@type":"fyo:equilibrium","time":[0.25],"time_slice":[{"time":0.25,"global_quantities":{"ip":500000.0}}]}"#;
    std::fs::write(&source, input).unwrap();
    let workflow = input_dir.join("workflow.jsonld");
    std::fs::write(&workflow, r#"{
        "@type":"spo:Workflow",
        "@graph":[
          {
            "@id":"read","operator":"code/spdata_read","settings":{"path":"seed.jsonld"},
            "spo:flows_to":{"@id":"write","@annotation":{"from_port":"equilibrium","to_port":"equilibrium"}}
          },
          {"@id":"write","operator":"code/spdata_write","settings":{"output":"roundtrip.fyo.jsonld"}}
        ]
    }"#).unwrap();

    let record = scratch.0.join("record");
    let artifact = record.join("roundtrip.fyo.jsonld");
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_fy"))
            .args(args)
            .current_dir(&scratch.0)
            .env("FYLITE_OFFLINE", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let summary = std::fs::read_to_string(record.join("workflow_record.jsonld")).unwrap();
        json::parse(&summary).unwrap().get("reused_steps").unwrap().as_i64().unwrap()
    };

    assert_eq!(run(&["run", workflow.to_str().unwrap(), "--record", record.to_str().unwrap()]), 0);
    let resume = ["run", "resume", "--resume-from", record.to_str().unwrap()];
    assert_eq!(run(&resume), 2);

    std::fs::remove_file(&artifact).unwrap();
    assert_eq!(run(&resume), 1);
    std::fs::write(&artifact, "corrupted").unwrap();
    assert_eq!(run(&resume), 1);

    std::fs::write(&source, input.replace("500000.0", "750000.0")).unwrap();
    assert_eq!(run(&resume), 0);
    let updated = json::parse(&std::fs::read_to_string(artifact).unwrap()).unwrap();
    assert_eq!(
        updated.get("time_slice/0/global_quantities/ip").and_then(Node::as_f64),
        Some(750000.0)
    );
}
