use std::cell::UnsafeCell;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use fy_host::node::{parse as parse_node, to_string as node_to_string};
use fy_host::tight_coupling::{
    decode, encode, verify_fixed_old_state_contract, Buffers, CouplingNode, Doc, Equations, Error,
    Graph, Interval, JfnkOptions, Location, Port, Stage, Val, Values, View,
};
use pyo3::buffer::PyBuffer;
use pyo3::create_exception;
use pyo3::exceptions::{PyBufferError, PyRuntimeError, PyValueError};
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use pyo3::PyClass;

create_exception!(_native, DomainError, PyValueError);
create_exception!(_native, BranchChangedError, PyRuntimeError);

struct BufferExportMeta {
    shape_and_stride: [ffi::Py_ssize_t; 2],
    active_exports: Arc<AtomicUsize>,
}

/// Shared CPython Buffer Protocol (`__getbuffer__`) export helper for 1D contiguous buffers.
/// Safety: caller must ensure `data_ptr` stays valid for `elem_count * itemsize` bytes until
/// the matching `__releasebuffer__` decrements `active_exports` (or guard rejects callback return).
unsafe fn fill_buffer_view<T: PyClass>(
    slf: Bound<'_, T>,
    view: *mut ffi::Py_buffer,
    flags: c_int,
    data_ptr: *mut u8,
    elem_count: usize,
    itemsize: usize,
    readonly: bool,
    format_str: &str,
    valid: Option<&AtomicBool>,
    active_exports: &Arc<AtomicUsize>,
) -> PyResult<()> {
    if view.is_null() {
        return Err(PyBufferError::new_err("null Py_buffer pointer"));
    }
    if let Some(flag) = valid {
        if !flag.load(Ordering::Acquire) {
            return Err(PyBufferError::new_err(
                "scoped coupling buffer view expired after callback return",
            ));
        }
    }
    if readonly && (flags & ffi::PyBUF_WRITABLE) != 0 {
        return Err(PyBufferError::new_err("buffer is read-only"));
    }

    let c_format = if (flags & ffi::PyBUF_FORMAT) != 0 {
        CString::new(format_str)
            .map_err(|e| PyBufferError::new_err(format!("invalid buffer format: {e}")))?
            .into_raw()
    } else {
        std::ptr::null_mut()
    };

    let meta = Box::new(BufferExportMeta {
        shape_and_stride: [
            elem_count as ffi::Py_ssize_t,
            itemsize as ffi::Py_ssize_t,
        ],
        active_exports: Arc::clone(active_exports),
    });
    let meta_ptr = Box::into_raw(meta);
    active_exports.fetch_add(1, Ordering::AcqRel);

    unsafe {
        (*view).obj = slf.into_ptr();
        (*view).buf = data_ptr.cast::<c_void>();
        (*view).len = (elem_count * itemsize) as ffi::Py_ssize_t;
        (*view).readonly = if readonly { 1 } else { 0 };
        (*view).itemsize = itemsize as ffi::Py_ssize_t;
        (*view).format = c_format;
        (*view).ndim = if (flags & ffi::PyBUF_ND) != 0 { 1 } else { 0 };
        (*view).shape = if (flags & ffi::PyBUF_ND) != 0 {
            (&raw mut (*meta_ptr).shape_and_stride[0]).cast()
        } else {
            std::ptr::null_mut()
        };
        (*view).strides = if (flags & ffi::PyBUF_STRIDES) != 0 {
            (&raw mut (*meta_ptr).shape_and_stride[1]).cast()
        } else {
            std::ptr::null_mut()
        };
        (*view).suboffsets = std::ptr::null_mut();
        (*view).internal = meta_ptr.cast::<c_void>();
    }
    Ok(())
}

/// Shared CPython Buffer Protocol (`__releasebuffer__`) release helper.
unsafe fn release_buffer_view(view: *mut ffi::Py_buffer) {
    if view.is_null() {
        return;
    }
    unsafe {
        if !(*view).format.is_null() {
            let _ = CString::from_raw((*view).format);
            (*view).format = std::ptr::null_mut::<c_char>();
        }
        if !(*view).internal.is_null() {
            let meta = Box::from_raw((*view).internal.cast::<BufferExportMeta>());
            meta.active_exports.fetch_sub(1, Ordering::AcqRel);
            (*view).internal = std::ptr::null_mut();
        }
    }
}

struct ReadOnlySliceState {
    ptr: *const f64,
    len: usize,
    valid: AtomicBool,
    active_exports: Arc<AtomicUsize>,
}

// Safety: `ReadOnlySliceState` exposes immutable memory only while `valid == true`
// during a scoped `CouplingNode` invocation under the caller's stack frame.
unsafe impl Send for ReadOnlySliceState {}
unsafe impl Sync for ReadOnlySliceState {}

/// Scoped zero-copy read-only view of an `f64` coupling port slice (`&[f64]`).
#[pyclass(name = "ReadOnlyF64View", frozen, module = "fylite._native")]
pub struct PyReadOnlyF64View {
    state: Arc<ReadOnlySliceState>,
}

impl PyReadOnlyF64View {
    fn new(slice: &[f64]) -> (Self, Arc<ReadOnlySliceState>) {
        let state = Arc::new(ReadOnlySliceState {
            ptr: slice.as_ptr(),
            len: slice.len(),
            valid: AtomicBool::new(true),
            active_exports: Arc::new(AtomicUsize::new(0)),
        });
        (
            Self {
                state: Arc::clone(&state),
            },
            state,
        )
    }

    fn require_valid(&self) -> PyResult<()> {
        if !self.state.valid.load(Ordering::Acquire) {
            return Err(PyBufferError::new_err(
                "ReadOnlyF64View expired after coupling callback returned",
            ));
        }
        Ok(())
    }
}

#[pymethods]
impl PyReadOnlyF64View {
    #[getter]
    fn ptr_addr(&self) -> PyResult<usize> {
        self.require_valid()?;
        Ok(self.state.ptr as usize)
    }

    #[getter]
    fn nbytes(&self) -> PyResult<usize> {
        self.require_valid()?;
        Ok(self.state.len * std::mem::size_of::<f64>())
    }

    fn is_valid(&self) -> bool {
        self.state.valid.load(Ordering::Acquire)
    }

    fn __len__(&self) -> PyResult<usize> {
        self.require_valid()?;
        Ok(self.state.len)
    }

    unsafe fn __getbuffer__(
        slf: Bound<'_, Self>,
        view: *mut ffi::Py_buffer,
        flags: c_int,
    ) -> PyResult<()> {
        let state = Arc::clone(&slf.borrow().state);
        unsafe {
            fill_buffer_view(
                slf,
                view,
                flags,
                state.ptr.cast::<u8>().cast_mut(),
                state.len,
                std::mem::size_of::<f64>(),
                true,
                "d",
                Some(&state.valid),
                &state.active_exports,
            )
        }
    }

    unsafe fn __releasebuffer__(&self, view: *mut ffi::Py_buffer) {
        unsafe { release_buffer_view(view) };
    }
}

struct WritableSliceState {
    data: UnsafeCell<Vec<f64>>,
    len: usize,
    valid: AtomicBool,
    active_exports: Arc<AtomicUsize>,
}

// Safety: While `valid == true`, elements are mutated exclusively by the active Python
// callback under the GIL without reallocating `Vec<f64>`; after `valid` flips false and
// `active_exports == 0`, Rust reclaims ownership uniquely.
unsafe impl Send for WritableSliceState {}
unsafe impl Sync for WritableSliceState {}

/// Scoped zero-copy writable view backed by pre-allocated `Vec<f64>` output storage.
#[pyclass(name = "WritableF64View", frozen, module = "fylite._native")]
pub struct PyWritableF64View {
    state: Arc<WritableSliceState>,
}

impl PyWritableF64View {
    fn new(width: usize) -> (Self, Arc<WritableSliceState>) {
        let state = Arc::new(WritableSliceState {
            data: UnsafeCell::new(vec![0.0; width]),
            len: width,
            valid: AtomicBool::new(true),
            active_exports: Arc::new(AtomicUsize::new(0)),
        });
        (
            Self {
                state: Arc::clone(&state),
            },
            state,
        )
    }

    fn require_valid(&self) -> PyResult<()> {
        if !self.state.valid.load(Ordering::Acquire) {
            return Err(PyBufferError::new_err(
                "WritableF64View expired after coupling callback returned",
            ));
        }
        Ok(())
    }
}

#[pymethods]
impl PyWritableF64View {
    #[getter]
    fn ptr_addr(&self) -> PyResult<usize> {
        self.require_valid()?;
        // Safety: capacity/ptr of `Vec<f64>` is fixed while `valid == true`.
        let ptr = unsafe { (*self.state.data.get()).as_ptr() };
        Ok(ptr as usize)
    }

    #[getter]
    fn nbytes(&self) -> PyResult<usize> {
        self.require_valid()?;
        Ok(self.state.len * std::mem::size_of::<f64>())
    }

    fn is_valid(&self) -> bool {
        self.state.valid.load(Ordering::Acquire)
    }

    fn __len__(&self) -> PyResult<usize> {
        self.require_valid()?;
        Ok(self.state.len)
    }

    unsafe fn __getbuffer__(
        slf: Bound<'_, Self>,
        view: *mut ffi::Py_buffer,
        flags: c_int,
    ) -> PyResult<()> {
        let state = Arc::clone(&slf.borrow().state);
        // Safety: `data` never reallocates; `mut_ptr` stays valid until `state` drops.
        let mut_ptr = unsafe { (*state.data.get()).as_mut_ptr() };
        unsafe {
            fill_buffer_view(
                slf,
                view,
                flags,
                mut_ptr.cast::<u8>(),
                state.len,
                std::mem::size_of::<f64>(),
                false,
                "d",
                Some(&state.valid),
                &state.active_exports,
            )
        }
    }

    unsafe fn __releasebuffer__(&self, view: *mut ffi::Py_buffer) {
        unsafe { release_buffer_view(view) };
    }
}

#[derive(Clone, Copy)]
enum FlatSegmentKind {
    Nodes,
    Names,
    F64s,
    Ints,
}

impl FlatSegmentKind {
    fn slice_info(self, buf: &Buffers) -> (*const u8, usize, usize, &'static str) {
        match self {
            Self::Nodes => (
                buf.nodes.as_ptr().cast::<u8>(),
                buf.nodes.len(),
                std::mem::size_of::<u32>(),
                "I",
            ),
            Self::Names => (
                buf.names.as_ptr(),
                buf.names.len(),
                std::mem::size_of::<u8>(),
                "B",
            ),
            Self::F64s => (
                buf.f64s.as_ptr().cast::<u8>(),
                buf.f64s.len(),
                std::mem::size_of::<f64>(),
                "d",
            ),
            Self::Ints => (
                buf.ints.as_ptr().cast::<u8>(),
                buf.ints.len(),
                std::mem::size_of::<i64>(),
                "q",
            ),
        }
    }
}

/// Zero-copy read-only Python Buffer Protocol view over one segment of `tree::Buffers`.
#[pyclass(name = "FlatSegmentView", frozen, module = "fylite._native")]
pub struct PyFlatSegmentView {
    buf: Arc<Buffers>,
    kind: FlatSegmentKind,
    active_exports: Arc<AtomicUsize>,
}

// Safety: `Arc<Buffers>` is immutable and lives at least as long as this wrapper (held by `view.obj`).
unsafe impl Send for PyFlatSegmentView {}
unsafe impl Sync for PyFlatSegmentView {}

#[pymethods]
impl PyFlatSegmentView {
    #[getter]
    fn ptr_addr(&self) -> usize {
        let (ptr, _, _, _) = self.kind.slice_info(&self.buf);
        ptr as usize
    }

    #[getter]
    fn itemsize(&self) -> usize {
        let (_, _, itemsize, _) = self.kind.slice_info(&self.buf);
        itemsize
    }

    #[getter]
    fn format(&self) -> &'static str {
        let (_, _, _, fmt) = self.kind.slice_info(&self.buf);
        fmt
    }

    fn __len__(&self) -> usize {
        let (_, len, _, _) = self.kind.slice_info(&self.buf);
        len
    }

    unsafe fn __getbuffer__(
        slf: Bound<'_, Self>,
        view: *mut ffi::Py_buffer,
        flags: c_int,
    ) -> PyResult<()> {
        let (buf, kind, active_exports) = {
            let borrowed = slf.borrow();
            (
                Arc::clone(&borrowed.buf),
                borrowed.kind,
                Arc::clone(&borrowed.active_exports),
            )
        };
        let (ptr, elem_count, itemsize, fmt) = kind.slice_info(&buf);
        unsafe {
            fill_buffer_view(
                slf,
                view,
                flags,
                ptr.cast_mut(),
                elem_count,
                itemsize,
                true,
                fmt,
                None,
                &active_exports,
            )
        }
    }

    unsafe fn __releasebuffer__(&self, view: *mut ffi::Py_buffer) {
        unsafe { release_buffer_view(view) };
    }
}

/// Zero-copy Python container holding all 4 Flat Tree segments (`nodes`, `names`, `f64s`, `ints`).
#[pyclass(name = "FlatTreeView", frozen, module = "fylite._native")]
pub struct PyFlatTreeView {
    buf: Arc<Buffers>,
}

#[pymethods]
impl PyFlatTreeView {
    fn nodes(&self) -> PyFlatSegmentView {
        PyFlatSegmentView {
            buf: Arc::clone(&self.buf),
            kind: FlatSegmentKind::Nodes,
            active_exports: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn names(&self) -> PyFlatSegmentView {
        PyFlatSegmentView {
            buf: Arc::clone(&self.buf),
            kind: FlatSegmentKind::Names,
            active_exports: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn f64s(&self) -> PyFlatSegmentView {
        PyFlatSegmentView {
            buf: Arc::clone(&self.buf),
            kind: FlatSegmentKind::F64s,
            active_exports: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn ints(&self) -> PyFlatSegmentView {
        PyFlatSegmentView {
            buf: Arc::clone(&self.buf),
            kind: FlatSegmentKind::Ints,
            active_exports: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn segment_ptrs(&self) -> (usize, usize, usize, usize) {
        (
            self.buf.nodes.as_ptr() as usize,
            self.buf.names.as_ptr() as usize,
            self.buf.f64s.as_ptr() as usize,
            self.buf.ints.as_ptr() as usize,
        )
    }

    fn segment_lens(&self) -> (usize, usize, usize, usize) {
        (
            self.buf.nodes.len(),
            self.buf.names.len(),
            self.buf.f64s.len(),
            self.buf.ints.len(),
        )
    }

    fn validate_roundtrip(&self) -> PyResult<bool> {
        let doc = Doc::new(
            &self.buf.nodes,
            &self.buf.names,
            &self.buf.f64s,
            &self.buf.ints,
        )
        .map_err(|e| PyValueError::new_err(format!("flat tree doc validation failed: {e}")))?;
        let val = decode(
            &self.buf.nodes,
            &self.buf.names,
            &self.buf.f64s,
            &self.buf.ints,
        )
        .map_err(|e| PyValueError::new_err(format!("flat tree decode failed: {e}")))?;
        let _ = doc.root();
        let re = encode(&val);
        Ok(re.nodes == self.buf.nodes
            && re.names == self.buf.names
            && re.f64s.len() == self.buf.f64s.len()
            && re.ints == self.buf.ints)
    }

    fn to_json(&self) -> PyResult<String> {
        let val = decode(
            &self.buf.nodes,
            &self.buf.names,
            &self.buf.f64s,
            &self.buf.ints,
        )
        .map_err(|e| PyValueError::new_err(format!("flat tree decode failed: {e}")))?;
        Ok(node_to_string(&val, false))
    }
}

/// Encode a JSON-serialized `sp_doc::Node` into a zero-copy 4-segment `FlatTreeView`.
#[pyfunction]
pub fn encode_flat_tree(payload_json: &str) -> PyResult<PyFlatTreeView> {
    let val: Val = parse_node(payload_json)
        .map_err(|e| PyValueError::new_err(format!("invalid JSON node payload: {e:?}")))?;
    let buffers = encode(&val);
    Ok(PyFlatTreeView {
        buf: Arc::new(buffers),
    })
}

struct ScopedViewGuard {
    readonly_states: Vec<Arc<ReadOnlySliceState>>,
    writable_states: Vec<(String, Arc<WritableSliceState>)>,
}

impl ScopedViewGuard {
    fn new() -> Self {
        Self {
            readonly_states: Vec::new(),
            writable_states: Vec::new(),
        }
    }

    fn add_readonly(&mut self, slice: &[f64]) -> PyReadOnlyF64View {
        let (view, state) = PyReadOnlyF64View::new(slice);
        self.readonly_states.push(state);
        view
    }

    fn add_writable(&mut self, name: String, width: usize) -> PyWritableF64View {
        let (view, state) = PyWritableF64View::new(width);
        self.writable_states.push((name, state));
        view
    }

    fn invalidate_all(&self) {
        for s in &self.readonly_states {
            s.valid.store(false, Ordering::Release);
        }
        for (_, s) in &self.writable_states {
            s.valid.store(false, Ordering::Release);
        }
    }

    fn finish_and_take_outputs(mut self, node_name: &str) -> Result<Values, Error> {
        self.invalidate_all();
        let leaked_ro: usize = self
            .readonly_states
            .iter()
            .map(|s| s.active_exports.load(Ordering::Acquire))
            .sum();
        let leaked_wo: usize = self
            .writable_states
            .iter()
            .map(|(_, s)| s.active_exports.load(Ordering::Acquire))
            .sum();
        let total_leaked = leaked_ro + leaked_wo;
        if total_leaked > 0 {
            return Err(Error::Contract(format!(
                "{node_name}: Python callback retained {total_leaked} active buffer export(s) after return"
            )));
        }

        let mut out = Values::new();
        for (name, state) in self.writable_states.drain(..) {
            // Safety: `valid == false` and `active_exports == 0` under GIL ensures exclusive access.
            let vec = unsafe { std::mem::take(&mut *state.data.get()) };
            out.insert(name, vec);
        }
        Ok(out)
    }

    fn finish_readonly_only(self, node_name: &str) -> Result<(), Error> {
        let _ = self.finish_and_take_outputs(node_name)?;
        Ok(())
    }
}

impl Drop for ScopedViewGuard {
    fn drop(&mut self) {
        self.invalidate_all();
    }
}

fn map_py_err(py: Python<'_>, node_name: &str, err: PyErr) -> Error {
    if err.is_instance_of::<DomainError>(py) {
        return Error::Domain {
            node: node_name.to_string(),
            reason: err.to_string(),
        };
    }
    if err.is_instance_of::<BranchChangedError>(py) {
        return Error::BranchChanged(format!("{node_name}: {err}"));
    }
    Error::Node {
        node: node_name.to_string(),
        reason: err.to_string(),
    }
}

fn extract_f64_vec(any: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
    if let Ok(buf) = PyBuffer::<f64>::get(any) {
        let len = buf.item_count();
        let mut out = Vec::with_capacity(len);
        // Safety: PyBuffer is valid for current GIL acquisition.
        let slice = buf
            .as_slice(any.py())
            .ok_or_else(|| PyValueError::new_err("non-contiguous float64 buffer"))?;
        for cell in slice {
            out.push(cell.get());
        }
        return Ok(out);
    }
    any.extract::<Vec<f64>>()
}

struct PyCouplingNode {
    name: String,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    stage: Stage,
    eliminate: bool,
    solve_fn: Py<PyAny>,
    equations_fn: Py<PyAny>,
    branch_fn: Option<Py<PyAny>>,
    callback_count: Arc<AtomicUsize>,
}

impl CouplingNode for PyCouplingNode {
    fn name(&self) -> &str {
        &self.name
    }

    fn inputs(&self) -> &[Port] {
        &self.inputs
    }

    fn outputs(&self) -> &[Port] {
        &self.outputs
    }

    fn branch(&self) -> u64 {
        let Some(ref bf) = self.branch_fn else {
            return 1;
        };
        Python::attach(|py| {
            bf.call0(py)
                .and_then(|v| v.extract::<u64>(py))
                .unwrap_or(0)
        })
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    fn eliminate(&self) -> bool {
        self.eliminate
    }

    fn solve(&self, inputs: &View<'_>, time: Interval) -> Result<Values, Error> {
        self.callback_count.fetch_add(1, Ordering::Relaxed);
        Python::attach(|py| {
            let mut guard = ScopedViewGuard::new();
            let in_dict = PyDict::new(py);
            for port in &self.inputs {
                let slice = inputs.get(&port.name)?;
                let view_obj = Py::new(py, guard.add_readonly(slice))
                    .map_err(|e| map_py_err(py, &self.name, e))?;
                in_dict
                    .set_item(&port.name, view_obj)
                    .map_err(|e| map_py_err(py, &self.name, e))?;
            }

            let out_dict = PyDict::new(py);
            for port in &self.outputs {
                let view_obj = Py::new(py, guard.add_writable(port.name.clone(), port.width))
                    .map_err(|e| map_py_err(py, &self.name, e))?;
                out_dict
                    .set_item(&port.name, view_obj)
                    .map_err(|e| map_py_err(py, &self.name, e))?;
            }

            let res = self.solve_fn.call1(py, (in_dict, out_dict, time.start, time.dt));
            let res_bound = match res {
                Ok(obj) => obj.into_bound(py),
                Err(err) => {
                    // Always check whether buffers leaked before reporting Python exception.
                    let _ = guard.finish_readonly_only(&self.name);
                    return Err(map_py_err(py, &self.name, err));
                }
            };

            let mut values = guard.finish_and_take_outputs(&self.name)?;
            if !res_bound.is_none() {
                if let Ok(ret_dict) = res_bound.cast::<PyDict>() {
                    for port in &self.outputs {
                        if let Some(val_obj) = ret_dict
                            .get_item(&port.name)
                            .map_err(|e| map_py_err(py, &self.name, e))?
                        {
                            let vec = extract_f64_vec(&val_obj)
                                .map_err(|e| map_py_err(py, &self.name, e))?;
                            values.insert(port.name.clone(), vec);
                        }
                    }
                } else {
                    return Err(Error::Contract(format!(
                        "{}: solve callback must return None or dict[str, sequence]",
                        self.name
                    )));
                }
            }
            Ok(values)
        })
    }

    fn equations(&self, candidate: &View<'_>, time: Interval) -> Result<Equations, Error> {
        self.callback_count.fetch_add(1, Ordering::Relaxed);
        Python::attach(|py| {
            let mut guard = ScopedViewGuard::new();
            let cand_dict = PyDict::new(py);
            for port in self.inputs.iter().chain(self.outputs.iter()) {
                let slice = candidate.get(&port.name)?;
                let view_obj = Py::new(py, guard.add_readonly(slice))
                    .map_err(|e| map_py_err(py, &self.name, e))?;
                cand_dict
                    .set_item(&port.name, view_obj)
                    .map_err(|e| map_py_err(py, &self.name, e))?;
            }

            let res = self.equations_fn.call1(py, (cand_dict, time.start, time.dt));
            let res_bound = match res {
                Ok(obj) => obj.into_bound(py),
                Err(err) => {
                    let _ = guard.finish_readonly_only(&self.name);
                    return Err(map_py_err(py, &self.name, err));
                }
            };
            guard.finish_readonly_only(&self.name)?;

            if let Ok(d) = res_bound.cast::<PyDict>() {
                let vals_obj = d
                    .get_item("values")
                    .map_err(|e| map_py_err(py, &self.name, e))?
                    .ok_or_else(|| {
                        Error::Contract(format!("{}: equations dict missing `values`", self.name))
                    })?;
                let values =
                    extract_f64_vec(&vals_obj).map_err(|e| map_py_err(py, &self.name, e))?;
                let n = values.len();
                let scales = if let Some(s_obj) = d
                    .get_item("scales")
                    .map_err(|e| map_py_err(py, &self.name, e))?
                {
                    extract_f64_vec(&s_obj).map_err(|e| map_py_err(py, &self.name, e))?
                } else {
                    vec![1.0; n]
                };
                let budgets = if let Some(b_obj) = d
                    .get_item("budgets")
                    .map_err(|e| map_py_err(py, &self.name, e))?
                {
                    extract_f64_vec(&b_obj).map_err(|e| map_py_err(py, &self.name, e))?
                } else {
                    vec![1e-10; n]
                };
                return Ok(Equations {
                    values,
                    scales,
                    budgets,
                });
            }

            if let Ok((v_obj, s_obj, b_obj)) =
                res_bound.extract::<(Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>)>()
            {
                let values = extract_f64_vec(&v_obj).map_err(|e| map_py_err(py, &self.name, e))?;
                let scales = extract_f64_vec(&s_obj).map_err(|e| map_py_err(py, &self.name, e))?;
                let budgets = extract_f64_vec(&b_obj).map_err(|e| map_py_err(py, &self.name, e))?;
                return Ok(Equations {
                    values,
                    scales,
                    budgets,
                });
            }

            let values = extract_f64_vec(&res_bound).map_err(|e| {
                Error::Contract(format!(
                    "{}: equations callback must return dict, (values, scales, budgets), or 1D sequence: {e}",
                    self.name
                ))
            })?;
            let n = values.len();
            Ok(Equations {
                values,
                scales: vec![1.0; n],
                budgets: vec![1e-10; n],
            })
        })
    }
}

fn parse_port_spec(obj: &Bound<'_, PyAny>) -> PyResult<Port> {
    let name: String = obj.getattr("name")?.extract()?;
    let units: String = obj.getattr("units")?.extract()?;
    let domain: String = obj.getattr("domain")?.extract()?;
    let width: usize = obj.getattr("width")?.extract()?;
    let loc_str: String = obj.getattr("location")?.extract()?;
    let scale: f64 = obj.getattr("scale")?.extract()?;
    let location = match loc_str.to_ascii_lowercase().as_str() {
        "scalar" => Location::Scalar,
        "cell" => Location::Cell,
        "face" => Location::Face,
        other => {
            return Err(PyValueError::new_err(format!(
                "invalid Location `{other}` (expected scalar/cell/face)"
            )))
        }
    };
    Ok(Port {
        name,
        units,
        domain,
        width,
        location,
        scale,
    })
}

fn parse_port_list(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Port>> {
    let mut out = Vec::new();
    for item in obj.try_iter()? {
        out.push(parse_port_spec(&item?)?);
    }
    Ok(out)
}

fn parse_stage_str(s: &str) -> PyResult<Stage> {
    match s.to_ascii_lowercase().as_str() {
        "geometry" => Ok(Stage::Geometry),
        "constitutive" => Ok(Stage::Constitutive),
        "transport" => Ok(Stage::Transport),
        "current" => Ok(Stage::Current),
        "circuit" => Ok(Stage::Circuit),
        "other" => Ok(Stage::Other),
        other => Err(PyValueError::new_err(format!("invalid Stage `{other}`"))),
    }
}

fn parse_jfnk_options(options_json: Option<&str>) -> PyResult<JfnkOptions> {
    let mut opts = JfnkOptions::default();
    let Some(raw) = options_json else {
        return Ok(opts);
    };
    if raw.trim().is_empty() {
        return Ok(opts);
    }
    let val: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| PyValueError::new_err(format!("invalid JFNK options JSON: {e}")))?;
    let Some(obj) = val.as_object() else {
        return Err(PyValueError::new_err("JFNK options JSON must be an object"));
    };
    if let Some(v) = obj.get("max_iterations").and_then(|v| v.as_u64()) {
        opts.max_iterations = v as usize;
    }
    if let Some(v) = obj.get("max_evaluations").and_then(|v| v.as_u64()) {
        opts.max_evaluations = v as usize;
    }
    if let Some(v) = obj.get("krylov_restart").and_then(|v| v.as_u64()) {
        opts.krylov_restart = v as usize;
    }
    if let Some(v) = obj.get("max_gmres_restarts").and_then(|v| v.as_u64()) {
        opts.max_gmres_restarts = v as usize;
    }
    if let Some(v) = obj.get("forcing_eta").and_then(|v| v.as_f64()) {
        opts.forcing_eta = v;
    }
    if let Some(v) = obj.get("difference_step").and_then(|v| v.as_f64()) {
        opts.difference_step = v;
    }
    if let Some(v) = obj.get("max_backtracks").and_then(|v| v.as_u64()) {
        opts.max_backtracks = v as usize;
    }
    if let Some(v) = obj.get("tolerance").and_then(|v| v.as_f64()) {
        opts.tolerance = v;
    }
    Ok(opts)
}

fn map_coupling_error(err: Error) -> PyErr {
    match err {
        Error::Domain { node, reason } => {
            DomainError::new_err(format!("{node}: {reason}"))
        }
        Error::BranchChanged(msg) => BranchChangedError::new_err(msg),
        Error::Contract(msg) if msg.contains("active buffer export") => {
            PyBufferError::new_err(msg)
        }
        Error::Contract(msg) | Error::NonFinite(msg) => PyValueError::new_err(msg),
        other => PyRuntimeError::new_err(other.to_string()),
    }
}

/// Solve a coupled `fy_kernel::coupling::Graph` using JFNK with zero-copy Python callbacks.
#[pyfunction]
#[pyo3(signature = (
    node_specs,
    prescribed_specs,
    initial,
    start,
    dt,
    options_json = None,
    check_reentrancy = false,
    reentrancy_eps = 1e-7,
))]
pub fn solve_coupled_jfnk(
    py: Python<'_>,
    node_specs: Vec<Bound<'_, PyAny>>,
    prescribed_specs: Vec<Bound<'_, PyAny>>,
    initial: Bound<'_, PyDict>,
    start: f64,
    dt: f64,
    options_json: Option<&str>,
    check_reentrancy: bool,
    reentrancy_eps: f64,
) -> PyResult<Py<PyDict>> {
    let callback_count = Arc::new(AtomicUsize::new(0));
    let mut py_nodes = Vec::with_capacity(node_specs.len());
    for spec in &node_specs {
        let name: String = spec.getattr("name")?.extract()?;
        let inputs = parse_port_list(&spec.getattr("inputs")?)?;
        let outputs = parse_port_list(&spec.getattr("outputs")?)?;
        let stage_str: String = spec.getattr("stage")?.extract()?;
        let stage = parse_stage_str(&stage_str)?;
        let eliminate: bool = spec.getattr("eliminate")?.extract()?;
        let solve_fn = spec.getattr("solve")?.unbind();
        let equations_fn = spec.getattr("equations")?.unbind();
        let branch_attr = spec.getattr("branch")?;
        let branch_fn = if branch_attr.is_none() {
            None
        } else {
            Some(branch_attr.unbind())
        };
        py_nodes.push(PyCouplingNode {
            name,
            inputs,
            outputs,
            stage,
            eliminate,
            solve_fn,
            equations_fn,
            branch_fn,
            callback_count: Arc::clone(&callback_count),
        });
    }

    let mut prescribed = Vec::with_capacity(prescribed_specs.len());
    for spec in &prescribed_specs {
        prescribed.push(parse_port_spec(spec)?);
    }

    let mut init_values = Values::new();
    for (k_obj, v_obj) in initial.iter() {
        let key: String = k_obj.extract()?;
        let vec = extract_f64_vec(&v_obj)?;
        init_values.insert(key, vec);
    }

    let opts = parse_jfnk_options(options_json)?;
    let time = Interval { start, dt };

    let result = py.detach(|| -> Result<(fy_host::tight_coupling::JfnkCandidate, u128), Error> {
        let t0 = Instant::now();
        let node_refs: Vec<&dyn CouplingNode> =
            py_nodes.iter().map(|n| n as &dyn CouplingNode).collect();
        if check_reentrancy {
            for &node in &node_refs {
                let mut probe_in = Values::new();
                for p in node.inputs() {
                    let v = init_values.get(&p.name).cloned().unwrap_or_else(|| vec![1.0; p.width]);
                    probe_in.insert(p.name.clone(), v);
                }
                verify_fixed_old_state_contract(node, &probe_in, time, reentrancy_eps)?;
            }
        }
        let graph = Graph::new(node_refs, prescribed)?;
        let solved = graph.solve_jfnk(&init_values, time, &opts)?;
        Ok((solved, t0.elapsed().as_nanos()))
    });

    let (solved, elapsed_ns) = result.map_err(map_coupling_error)?;

    let out = PyDict::new(py);
    let val_dict = PyDict::new(py);
    for (k, v) in &solved.candidate.values {
        val_dict.set_item(k, PyList::new(py, v)?)?;
    }
    out.set_item("values", val_dict)?;
    out.set_item("interface_defect", solved.candidate.report.interface_defect)?;
    out.set_item("merit", solved.candidate.report.merit)?;
    out.set_item("node_solves", solved.candidate.report.node_solves)?;
    out.set_item(
        "max_equation_budget_ratio",
        solved.diagnostics.max_equation_budget_ratio,
    )?;
    out.set_item("newton_iterations", solved.diagnostics.iterations)?;
    out.set_item(
        "residual_evaluations",
        solved.diagnostics.residual_evaluations,
    )?;
    out.set_item("jvp_evaluations", solved.diagnostics.jvp_evaluations)?;
    out.set_item("gmres_iterations", solved.diagnostics.gmres_iterations)?;
    out.set_item("backtracks", solved.diagnostics.backtracks)?;
    out.set_item("elapsed_ns", elapsed_ns as u64)?;
    out.set_item(
        "callback_count",
        callback_count.load(Ordering::Relaxed) as u64,
    )?;
    Ok(out.unbind())
}

pub fn register_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("DomainError", m.py().get_type::<DomainError>())?;
    m.add(
        "BranchChangedError",
        m.py().get_type::<BranchChangedError>(),
    )?;
    m.add_class::<PyReadOnlyF64View>()?;
    m.add_class::<PyWritableF64View>()?;
    m.add_class::<PyFlatSegmentView>()?;
    m.add_class::<PyFlatTreeView>()?;
    m.add_function(wrap_pyfunction!(encode_flat_tree, m)?)?;
    m.add_function(wrap_pyfunction!(solve_coupled_jfnk, m)?)?;
    Ok(())
}
