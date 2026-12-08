//! Cross-process tight coupling and Flat Tree transfer over anonymous POSIX shared
//! memory (`memfd_create` / `shm_open` + `mmap`) and UDS (`socketpair` + `SCM_RIGHTS`)
//! 32-byte control frames matching `include/fy_tight_abi.h`.

use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::tight_coupling::{
    decode, CouplingNode, Doc, Equations, Error, Interval, Port, Stage, Val, Values, View, Buffers,
};

pub const FY_SHM_MAGIC: u64 = 0x4659_5443_5348_4D31;
pub const FY_SHM_ABI_VERSION: u32 = 1;
pub const FY_SHM_DEFAULT_SLOTS: u32 = 2;

const fn align8(n: usize) -> usize {
    (n + 7) & !7
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FyOpcode {
    Init = 1,
    EvalF64 = 2,
    EvalFlatTree = 3,
    EquationsF64 = 4,
    Commit = 5,
    Rollback = 6,
    Branch = 7,
    Shutdown = 99,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FyStatus {
    Ok = 0,
    DomainError = 1,
    BranchChanged = 2,
    NonFinite = 3,
    ContractError = 4,
    InternalError = 5,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FyControlFrame {
    pub eval_id: u64,
    pub opcode: u32,
    pub status: i32,
    pub slot_idx: u32,
    pub payload_bytes: u32,
    pub aux_u64: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FyShmHeader {
    pub magic: u64,
    pub version: u32,
    pub flags: u32,
    pub region_bytes: u64,
    pub slot_stride: u64,
    pub num_slots: u32,
    pub in_f64_count: u32,
    pub out_f64_count: u32,
    pub eq_f64_count: u32,
    pub in_offset: u64,
    pub out_offset: u64,
    pub eq_offset: u64,
    pub err_offset: u64,
    pub err_capacity: u32,
    pub reserved0: u32,
    pub time_start: f64,
    pub time_dt: f64,
    pub branch_id: u64,
    pub reserved: [u64; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FyFlatTreeSegs {
    pub nodes_offset: u64,
    pub names_offset: u64,
    pub f64s_offset: u64,
    pub ints_offset: u64,
    pub nodes_len: u32,
    pub names_len: u32,
    pub f64s_len: u32,
    pub ints_len: u32,
    pub reply_offset: u64,
    pub reply_max_bytes: u64,
}

const _: () = assert!(std::mem::size_of::<FyControlFrame>() == 32);
const _: () = assert!(std::mem::size_of::<FyShmHeader>() == 128);
const _: () = assert!(std::mem::size_of::<FyFlatTreeSegs>() == 64);

fn frame_to_bytes(frame: &FyControlFrame) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[0..8].copy_from_slice(&frame.eval_id.to_ne_bytes());
    bytes[8..12].copy_from_slice(&frame.opcode.to_ne_bytes());
    bytes[12..16].copy_from_slice(&frame.status.to_ne_bytes());
    bytes[16..20].copy_from_slice(&frame.slot_idx.to_ne_bytes());
    bytes[20..24].copy_from_slice(&frame.payload_bytes.to_ne_bytes());
    bytes[24..32].copy_from_slice(&frame.aux_u64.to_ne_bytes());
    bytes
}

fn frame_from_bytes(bytes: &[u8; 32]) -> FyControlFrame {
    FyControlFrame {
        eval_id: u64::from_ne_bytes(bytes[0..8].try_into().expect("8 bytes")),
        opcode: u32::from_ne_bytes(bytes[8..12].try_into().expect("4 bytes")),
        status: i32::from_ne_bytes(bytes[12..16].try_into().expect("4 bytes")),
        slot_idx: u32::from_ne_bytes(bytes[16..20].try_into().expect("4 bytes")),
        payload_bytes: u32::from_ne_bytes(bytes[20..24].try_into().expect("4 bytes")),
        aux_u64: u64::from_ne_bytes(bytes[24..32].try_into().expect("8 bytes")),
    }
}

static SHM_SEQ: AtomicU64 = AtomicU64::new(0);

/// Owned anonymous POSIX shared memory region (`memfd_create`, fallback `shm_open`).
pub struct SharedMemoryRegion {
    fd: OwnedFd,
    ptr: *mut u8,
    size: usize,
}

// Safety: `SharedMemoryRegion` exclusively owns its anonymous mapping and is synchronized
// by `Mutex<ShmSession>` before concurrent access.
unsafe impl Send for SharedMemoryRegion {}
unsafe impl Sync for SharedMemoryRegion {}

impl SharedMemoryRegion {
    pub fn create_anonymous(size: usize) -> Result<Self, String> {
        let alloc_size = align8(size.max(4096));
        let fd = create_anon_shm_fd()?;

        // Safety: valid writable FD created above.
        if unsafe { libc::ftruncate(fd.as_raw_fd(), alloc_size as libc::off_t) } != 0 {
            return Err(format!(
                "ftruncate({alloc_size}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        // Safety: page-aligned anonymous shared mapping over owned `fd`.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                alloc_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!(
                "mmap({alloc_size}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Zero-initialize so workers observe clean state.
        unsafe { std::ptr::write_bytes(ptr.cast::<u8>(), 0, alloc_size) };

        Ok(Self {
            fd,
            ptr: ptr.cast::<u8>(),
            size: alloc_size,
        })
    }

    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    pub fn size(&self) -> usize {
        self.size
    }

    fn slot_offset(&self, header: &FyShmHeader, slot_idx: u32) -> Result<usize, String> {
        if slot_idx >= header.num_slots {
            return Err(format!(
                "slot_idx {slot_idx} out of range (num_slots={})",
                header.num_slots
            ));
        }
        let base = std::mem::size_of::<FyShmHeader>() + slot_idx as usize * header.slot_stride as usize;
        let end = base + header.slot_stride as usize;
        if end > self.size {
            return Err(format!(
                "slot {slot_idx} exceeds region_bytes={} (end={end})",
                self.size
            ));
        }
        Ok(base)
    }

    fn write_header(&self, header: &FyShmHeader) {
        // Safety: `self.ptr` is page-aligned (`mmap`) and `size >= 4096 >= 128`.
        unsafe { std::ptr::write(self.ptr.cast::<FyShmHeader>(), *header) };
    }

    fn read_header(&self) -> FyShmHeader {
        // Safety: `self.ptr` is page-aligned (`mmap`) and `size >= 128`.
        unsafe { std::ptr::read(self.ptr.cast::<FyShmHeader>()) }
    }

    fn write_f64_slice(&self, byte_offset: usize, data: &[f64]) -> Result<(), String> {
        let byte_len = std::mem::size_of_val(data);
        if byte_offset % 8 != 0 || byte_offset + byte_len > self.size {
            return Err(format!(
                "invalid f64 write range offset={byte_offset} len={byte_len} region={}",
                self.size
            ));
        }
        if !data.is_empty() {
            // Safety: checked offset alignment and region bounds.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr().cast::<u8>(),
                    self.ptr.add(byte_offset),
                    byte_len,
                );
            }
        }
        Ok(())
    }

    fn read_f64_vec(&self, byte_offset: usize, elem_count: usize) -> Result<Vec<f64>, String> {
        let byte_len = elem_count * std::mem::size_of::<f64>();
        if byte_offset % 8 != 0 || byte_offset + byte_len > self.size {
            return Err(format!(
                "invalid f64 read range offset={byte_offset} count={elem_count} region={}",
                self.size
            ));
        }
        let mut out = vec![0.0f64; elem_count];
        if elem_count > 0 {
            // Safety: checked 8-byte alignment and bounds.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.ptr.add(byte_offset),
                    out.as_mut_ptr().cast::<u8>(),
                    byte_len,
                );
            }
        }
        Ok(out)
    }

    fn read_utf8_err(&self, byte_offset: usize, len: usize, cap: usize) -> String {
        let clamped = len.min(cap);
        if clamped == 0 || byte_offset + clamped > self.size {
            return String::new();
        }
        // Safety: checked bounds within mapped region.
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr.add(byte_offset), clamped) };
        String::from_utf8_lossy(bytes).into_owned()
    }
}

impl Drop for SharedMemoryRegion {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.size > 0 {
            // Safety: `self.ptr` and `self.size` originate from `mmap`.
            unsafe {
                let _ = libc::munmap(self.ptr.cast::<libc::c_void>(), self.size);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

fn create_anon_shm_fd() -> Result<OwnedFd, String> {
    let cname = CString::new("fy_tight_shm").expect("static name");
    // Safety: valid NUL-terminated static string.
    let memfd = unsafe { libc::memfd_create(cname.as_ptr(), libc::MFD_CLOEXEC) };
    if memfd >= 0 {
        return Ok(unsafe { OwnedFd::from_raw_fd(memfd) });
    }

    let seq = SHM_SEQ.fetch_add(1, Ordering::Relaxed);
    let shm_name = CString::new(format!("/fy_tight_{}_{}", std::process::id(), seq))
        .map_err(|e| format!("invalid shm_open name: {e}"))?;
    // Safety: valid POSIX shm object name starting with '/'.
    let fd = unsafe {
        libc::shm_open(
            shm_name.as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )
    };
    if fd < 0 {
        return Err(format!(
            "both memfd_create and shm_open failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // Unlink immediately so kernel reclaims the object when the last FD closes.
    unsafe {
        libc::shm_unlink(shm_name.as_ptr());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Configuration for spawning and connecting a resident shared-memory worker.
#[derive(Debug, Clone)]
pub struct ShmWorkerSpec {
    pub command: Vec<String>,
    pub workdir: Option<std::path::PathBuf>,
    pub env: Vec<(String, String)>,
    pub in_f64_count: usize,
    pub out_f64_count: usize,
    pub eq_dim: usize,
    pub slot_payload_bytes: usize,
    pub num_slots: u32,
}

impl Default for ShmWorkerSpec {
    fn default() -> Self {
        Self {
            command: Vec::new(),
            workdir: None,
            env: Vec::new(),
            in_f64_count: 0,
            out_f64_count: 0,
            eq_dim: 0,
            slot_payload_bytes: 256 * 1024,
            num_slots: FY_SHM_DEFAULT_SLOTS,
        }
    }
}

struct ShmSession {
    child: Child,
    sock: UnixStream,
    shm: SharedMemoryRegion,
    header: FyShmHeader,
    next_eval_id: u64,
    shutdown_sent: bool,
}

impl ShmSession {
    fn spawn(spec: &ShmWorkerSpec) -> Result<Self, String> {
        if spec.command.is_empty() {
            return Err("ShmWorkerSpec.command cannot be empty".to_string());
        }
        let num_slots = spec.num_slots.max(1);
        let err_cap: usize = 4096;

        let in_offset = align8(std::mem::size_of::<FyFlatTreeSegs>());
        let in_bytes = align8(spec.in_f64_count * 8);
        let out_offset = align8(in_offset + in_bytes);
        let out_bytes = align8(spec.out_f64_count * 8);
        let eq_f64_count = spec.eq_dim * 3;
        let eq_offset = align8(out_offset + out_bytes);
        let eq_bytes = align8(eq_f64_count * 8);
        let err_offset = align8(eq_offset + eq_bytes);
        let min_slot_stride = align8(err_offset + err_cap);
        let slot_stride = align8(spec.slot_payload_bytes.max(min_slot_stride));
        let region_bytes = align8(std::mem::size_of::<FyShmHeader>() + slot_stride * num_slots as usize);

        let shm = SharedMemoryRegion::create_anonymous(region_bytes)?;
        let header = FyShmHeader {
            magic: FY_SHM_MAGIC,
            version: FY_SHM_ABI_VERSION,
            flags: 0,
            region_bytes: shm.size() as u64,
            slot_stride: slot_stride as u64,
            num_slots,
            in_f64_count: spec.in_f64_count as u32,
            out_f64_count: spec.out_f64_count as u32,
            eq_f64_count: eq_f64_count as u32,
            in_offset: in_offset as u64,
            out_offset: out_offset as u64,
            eq_offset: eq_offset as u64,
            err_offset: err_offset as u64,
            err_capacity: err_cap as u32,
            reserved0: 0,
            time_start: 0.0,
            time_dt: 1.0,
            branch_id: 1,
            reserved: [0; 2],
        };
        shm.write_header(&header);

        let mut sv: [libc::c_int; 2] = [-1, -1];
        // Safety: standard UDS SOCK_STREAM socketpair with CLOEXEC on both ends.
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0, sv.as_mut_ptr()) }
            != 0
        {
            return Err(format!(
                "socketpair failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Safety: valid descriptors returned by `socketpair`.
        let parent_sock = unsafe { UnixStream::from_raw_fd(sv[0]) };
        let child_sock_owned = unsafe { OwnedFd::from_raw_fd(sv[1]) };
        let child_fd = child_sock_owned.as_raw_fd();

        let mut cmd = Command::new(&spec.command[0]);
        if spec.command.len() > 1 {
            cmd.args(&spec.command[1..]);
        }
        if let Some(dir) = &spec.workdir {
            cmd.current_dir(dir);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        cmd.env("FY_TIGHT_SOCK_FD", child_fd.to_string());
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        // Safety: async-signal-safe `fcntl` clears `FD_CLOEXEC` only on `child_fd`.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(child_fd, libc::F_SETFD, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("failed spawning resident worker `{}`: {e}", spec.command[0]))?;
        drop(child_sock_owned);

        let mut session = Self {
            child,
            sock: parent_sock,
            shm,
            header,
            next_eval_id: 1,
            shutdown_sent: false,
        };
        session.send_init_with_fd()?;
        Ok(session)
    }

    fn send_init_with_fd(&mut self) -> Result<(), String> {
        let init_frame = FyControlFrame {
            eval_id: 0,
            opcode: FyOpcode::Init as u32,
            status: 0,
            slot_idx: 0,
            payload_bytes: std::mem::size_of::<FyShmHeader>() as u32,
            aux_u64: self.header.region_bytes,
        };
        let mut frame_bytes = frame_to_bytes(&init_frame);
        let shm_fd = self.shm.fd();
        let mut iov = libc::iovec {
            iov_base: frame_bytes.as_mut_ptr().cast::<libc::c_void>(),
            iov_len: frame_bytes.len(),
        };
        #[repr(C)]
        union CmsgBuf {
            buf: [u8; 64],
            _align: libc::cmsghdr,
        }
        let mut cmsg_buf = CmsgBuf { buf: [0u8; 64] };
        let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as usize;
        assert!(space <= 64);

        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = unsafe { cmsg_buf.buf.as_mut_ptr().cast::<libc::c_void>() };
        msg.msg_controllen = space as _;

        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
            std::ptr::copy_nonoverlapping(
                (&shm_fd as *const RawFd).cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                std::mem::size_of::<RawFd>(),
            );
            let sent = libc::sendmsg(self.sock.as_raw_fd(), &msg, 0);
            if sent != 32 {
                return Err(format!(
                    "SCM_RIGHTS INIT sendmsg failed (sent={sent}): {}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        let resp = self.read_reply_frame(0)?;
        if resp.status != FyStatus::Ok as i32 {
            let msg = self.read_slot_error(resp.slot_idx, resp.payload_bytes);
            return Err(format!(
                "worker INIT rejected (status={}): {msg}",
                resp.status
            ));
        }
        Ok(())
    }

    fn read_reply_frame(&mut self, expected_eval_id: u64) -> Result<FyControlFrame, String> {
        let mut buf = [0u8; 32];
        self.sock
            .read_exact(&mut buf)
            .map_err(|e| format!("worker UDS read error (eval_id={expected_eval_id}): {e}"))?;
        let resp = frame_from_bytes(&buf);
        if resp.eval_id != expected_eval_id {
            return Err(format!(
                "worker control frame eval_id mismatch: expected {expected_eval_id}, got {}",
                resp.eval_id
            ));
        }
        Ok(resp)
    }

    fn rpc(&mut self, opcode: FyOpcode, slot_idx: u32, payload_bytes: u32, aux_u64: u64) -> Result<FyControlFrame, Error> {
        let eval_id = self.next_eval_id;
        self.next_eval_id += 1;
        let frame = FyControlFrame {
            eval_id,
            opcode: opcode as u32,
            status: 0,
            slot_idx,
            payload_bytes,
            aux_u64,
        };
        let bytes = frame_to_bytes(&frame);
        self.sock.write_all(&bytes).map_err(|e| Error::Node {
            node: "shm_worker".to_string(),
            reason: format!("UDS write failed: {e}"),
        })?;
        let resp = self.read_reply_frame(eval_id).map_err(|e| Error::Node {
            node: "shm_worker".to_string(),
            reason: e,
        })?;
        self.check_status(&resp)?;
        Ok(resp)
    }

    fn read_slot_error(&self, slot_idx: u32, payload_bytes: u32) -> String {
        let Ok(slot_base) = self.shm.slot_offset(&self.header, slot_idx) else {
            return "invalid slot index in error reply".to_string();
        };
        self.shm.read_utf8_err(
            slot_base + self.header.err_offset as usize,
            payload_bytes as usize,
            self.header.err_capacity as usize,
        )
    }

    fn check_status(&self, resp: &FyControlFrame) -> Result<(), Error> {
        if resp.status == FyStatus::Ok as i32 {
            return Ok(());
        }
        let reason = self.read_slot_error(resp.slot_idx, resp.payload_bytes);
        if resp.status == FyStatus::DomainError as i32 {
            return Err(Error::Domain {
                node: "shm_worker".to_string(),
                reason: if reason.is_empty() {
                    "worker reported DomainError".to_string()
                } else {
                    reason
                },
            });
        }
        if resp.status == FyStatus::BranchChanged as i32 {
            return Err(Error::BranchChanged(if reason.is_empty() {
                format!("worker branch changed (aux_u64={})", resp.aux_u64)
            } else {
                reason
            }));
        }
        if resp.status == FyStatus::NonFinite as i32 {
            return Err(Error::NonFinite(if reason.is_empty() {
                "shm_worker".to_string()
            } else {
                reason
            }));
        }
        if resp.status == FyStatus::ContractError as i32 {
            return Err(Error::Contract(if reason.is_empty() {
                "worker contract violation".to_string()
            } else {
                reason
            }));
        }
        Err(Error::Node {
            node: "shm_worker".to_string(),
            reason: if reason.is_empty() {
                format!("worker returned status {}", resp.status)
            } else {
                reason
            },
        })
    }

    fn shutdown(&mut self) {
        if self.shutdown_sent {
            return;
        }
        self.shutdown_sent = true;
        let eval_id = self.next_eval_id;
        self.next_eval_id += 1;
        let frame = FyControlFrame {
            eval_id,
            opcode: FyOpcode::Shutdown as u32,
            status: 0,
            slot_idx: 0,
            payload_bytes: 0,
            aux_u64: 0,
        };
        let _ = self.sock.write_all(&frame_to_bytes(&frame));
        let mut tmp = [0u8; 32];
        let _ = self.sock.read_exact(&mut tmp);
    }
}

impl Drop for ShmSession {
    fn drop(&mut self) {
        self.shutdown();
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            _ => {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

/// Thread-safe handle to a resident shared-memory worker process.
pub struct ShmWorkerClient {
    session: Mutex<ShmSession>,
}

impl ShmWorkerClient {
    pub fn spawn(spec: &ShmWorkerSpec) -> Result<Self, String> {
        let session = ShmSession::spawn(spec)?;
        Ok(Self {
            session: Mutex::new(session),
        })
    }

    /// Evaluate fixed-layout contiguous `f64` vectors over ping-pong shared memory slots.
    pub fn eval_f64(&self, inputs: &[f64], time: Interval) -> Result<Vec<f64>, Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        if inputs.len() != s.header.in_f64_count as usize {
            return Err(Error::Contract(format!(
                "eval_f64 input count mismatch: expected {}, got {}",
                s.header.in_f64_count,
                inputs.len()
            )));
        }
        let slot_idx = (s.next_eval_id % s.header.num_slots as u64) as u32;
        let slot_base = s
            .shm
            .slot_offset(&s.header, slot_idx)
            .map_err(Error::Contract)?;
        let mut h = s.header;
        h.time_start = time.start;
        h.time_dt = time.dt;
        s.shm.write_header(&h);
        s.header = h;

        s.shm
            .write_f64_slice(slot_base + h.in_offset as usize, inputs)
            .map_err(Error::Contract)?;

        s.rpc(
            FyOpcode::EvalF64,
            slot_idx,
            (inputs.len() * 8) as u32,
            h.out_f64_count as u64,
        )?;
        s.shm
            .read_f64_vec(slot_base + h.out_offset as usize, h.out_f64_count as usize)
            .map_err(Error::Contract)
    }

    /// Evaluate residual equations (`values`, `scales`, `budgets`) for candidate inputs+outputs.
    pub fn equations_f64(
        &self,
        inputs: &[f64],
        outputs: &[f64],
        time: Interval,
    ) -> Result<Equations, Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        if inputs.len() != s.header.in_f64_count as usize
            || outputs.len() != s.header.out_f64_count as usize
        {
            return Err(Error::Contract(format!(
                "equations_f64 vector count mismatch: in {}/{}, out {}/{}",
                inputs.len(),
                s.header.in_f64_count,
                outputs.len(),
                s.header.out_f64_count
            )));
        }
        let slot_idx = (s.next_eval_id % s.header.num_slots as u64) as u32;
        let slot_base = s
            .shm
            .slot_offset(&s.header, slot_idx)
            .map_err(Error::Contract)?;
        let mut h = s.header;
        h.time_start = time.start;
        h.time_dt = time.dt;
        s.shm.write_header(&h);
        s.header = h;

        s.shm
            .write_f64_slice(slot_base + h.in_offset as usize, inputs)
            .map_err(Error::Contract)?;
        s.shm
            .write_f64_slice(slot_base + h.out_offset as usize, outputs)
            .map_err(Error::Contract)?;

        s.rpc(
            FyOpcode::EquationsF64,
            slot_idx,
            ((inputs.len() + outputs.len()) * 8) as u32,
            h.eq_f64_count as u64,
        )?;
        let raw = s
            .shm
            .read_f64_vec(slot_base + h.eq_offset as usize, h.eq_f64_count as usize)
            .map_err(Error::Contract)?;
        let eq_dim = h.eq_f64_count as usize / 3;
        Ok(Equations {
            values: raw[0..eq_dim].to_vec(),
            scales: raw[eq_dim..2 * eq_dim].to_vec(),
            budgets: raw[2 * eq_dim..3 * eq_dim].to_vec(),
        })
    }

    /// Transmit 4-segment `tree::Buffers` over mmap and validate reply directly via `tree::Doc::new`.
    pub fn eval_flat_tree(&self, input: &Buffers) -> Result<Val, Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        let slot_idx = (s.next_eval_id % s.header.num_slots as u64) as u32;
        let slot_base = s
            .shm
            .slot_offset(&s.header, slot_idx)
            .map_err(Error::Contract)?;
        let slot_stride = s.header.slot_stride as usize;

        let seg_hdr_bytes = std::mem::size_of::<FyFlatTreeSegs>();
        let nodes_off = align8(seg_hdr_bytes);
        let nodes_bytes = input.nodes.len() * std::mem::size_of::<u32>();
        let names_off = align8(nodes_off + nodes_bytes);
        let names_bytes = input.names.len();
        let f64s_off = align8(names_off + names_bytes);
        let f64s_bytes = input.f64s.len() * std::mem::size_of::<f64>();
        let ints_off = align8(f64s_off + f64s_bytes);
        let ints_bytes = input.ints.len() * std::mem::size_of::<i64>();
        let reply_off = align8(ints_off + ints_bytes);

        let err_reserved = s.header.err_capacity as usize;
        let err_tail_off = slot_stride.saturating_sub(err_reserved);
        if reply_off + seg_hdr_bytes >= err_tail_off {
            return Err(Error::Contract(format!(
                "flat tree request too large for slot_stride={slot_stride} (reply_off={reply_off})"
            )));
        }

        // Redirect err_offset to tail of slot during variable-size FlatTree exchange so
        // error messages cannot collide with request/reply segment layout.
        let mut h = s.header;
        h.err_offset = err_tail_off as u64;
        s.shm.write_header(&h);
        s.header = h;

        let req_desc = FyFlatTreeSegs {
            nodes_offset: nodes_off as u64,
            names_offset: names_off as u64,
            f64s_offset: f64s_off as u64,
            ints_offset: ints_off as u64,
            nodes_len: input.nodes.len() as u32,
            names_len: input.names.len() as u32,
            f64s_len: input.f64s.len() as u32,
            ints_len: input.ints.len() as u32,
            reply_offset: reply_off as u64,
            reply_max_bytes: (err_tail_off - reply_off) as u64,
        };

        // Safety: checked `reply_off + seg_hdr_bytes < err_tail_off <= slot_stride`.
        unsafe {
            std::ptr::write(s.shm.ptr.add(slot_base).cast::<FyFlatTreeSegs>(), req_desc);
            if !input.nodes.is_empty() {
                std::ptr::copy_nonoverlapping(
                    input.nodes.as_ptr().cast::<u8>(),
                    s.shm.ptr.add(slot_base + nodes_off),
                    nodes_bytes,
                );
            }
            if !input.names.is_empty() {
                std::ptr::copy_nonoverlapping(
                    input.names.as_ptr(),
                    s.shm.ptr.add(slot_base + names_off),
                    names_bytes,
                );
            }
            if !input.f64s.is_empty() {
                std::ptr::copy_nonoverlapping(
                    input.f64s.as_ptr().cast::<u8>(),
                    s.shm.ptr.add(slot_base + f64s_off),
                    f64s_bytes,
                );
            }
            if !input.ints.is_empty() {
                std::ptr::copy_nonoverlapping(
                    input.ints.as_ptr().cast::<u8>(),
                    s.shm.ptr.add(slot_base + ints_off),
                    ints_bytes,
                );
            }
        }

        let _resp = s.rpc(
            FyOpcode::EvalFlatTree,
            slot_idx,
            reply_off as u32,
            req_desc.reply_max_bytes,
        )?;

        // Read reply descriptor written at `slot_base + reply_off` and verify bounds + 8B alignment.
        let reply_desc: FyFlatTreeSegs =
            unsafe { std::ptr::read(s.shm.ptr.add(slot_base + reply_off).cast::<FyFlatTreeSegs>()) };

        let check_seg = |off: u64, count: u32, elem_size: usize, require_align8: bool, label: &str| -> Result<(usize, usize), Error> {
            let off_usize = off as usize;
            let len_usize = count as usize;
            let bytes = len_usize.checked_mul(elem_size).ok_or_else(|| {
                Error::Contract(format!("flat tree reply `{label}` size overflow"))
            })?;
            if require_align8 && off_usize % 8 != 0 {
                return Err(Error::Contract(format!(
                    "flat tree reply `{label}` offset {off_usize} is not 8-byte aligned"
                )));
            }
            if off_usize < reply_off + seg_hdr_bytes || off_usize + bytes > err_tail_off {
                return Err(Error::Contract(format!(
                    "flat tree reply `{label}` out of bounds ({off_usize}..{})",
                    off_usize + bytes
                )));
            }
            Ok((off_usize, len_usize))
        };

        let (rn_off, rn_len) = check_seg(reply_desc.nodes_offset, reply_desc.nodes_len, 4, true, "nodes")?;
        let (rname_off, rname_len) = check_seg(reply_desc.names_offset, reply_desc.names_len, 1, false, "names")?;
        let (rf_off, rf_len) = check_seg(reply_desc.f64s_offset, reply_desc.f64s_len, 8, true, "f64s")?;
        let (ri_off, ri_len) = check_seg(reply_desc.ints_offset, reply_desc.ints_len, 8, true, "ints")?;

        // Zero-copy slices mapped directly over mmap, verified via O(n) `Doc::new`.
        let (nodes_slice, names_slice, f64s_slice, ints_slice) = unsafe {
            (
                std::slice::from_raw_parts(s.shm.ptr.add(slot_base + rn_off).cast::<u32>(), rn_len),
                std::slice::from_raw_parts(s.shm.ptr.add(slot_base + rname_off), rname_len),
                std::slice::from_raw_parts(s.shm.ptr.add(slot_base + rf_off).cast::<f64>(), rf_len),
                std::slice::from_raw_parts(s.shm.ptr.add(slot_base + ri_off).cast::<i64>(), ri_len),
            )
        };
        let doc = Doc::new(nodes_slice, names_slice, f64s_slice, ints_slice).map_err(|e| {
            Error::Contract(format!("flat tree reply Doc::new verification failed: {e}"))
        })?;
        let _ = doc.root();
        decode(nodes_slice, names_slice, f64s_slice, ints_slice)
            .map_err(|e| Error::Contract(format!("flat tree reply decode failed: {e}")))
    }

    pub fn branch(&self) -> Result<u64, Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        let resp = s.rpc(FyOpcode::Branch, 0, 0, 0)?;
        let h = s.shm.read_header();
        s.header = h;
        Ok(resp.aux_u64)
    }

    pub fn commit(&self, step_id: u64) -> Result<(), Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        let _ = s.rpc(FyOpcode::Commit, 0, 0, step_id)?;
        Ok(())
    }

    pub fn rollback(&self, step_id: u64) -> Result<(), Error> {
        let mut s = self.session.lock().map_err(|_| Error::Node {
            node: "shm_worker".to_string(),
            reason: "session mutex poisoned".to_string(),
        })?;
        let _ = s.rpc(FyOpcode::Rollback, 0, 0, step_id)?;
        Ok(())
    }
}

/// `fy_kernel::coupling::Node` backed by a resident cross-process `memfd`/`mmap` worker.
pub struct ShmWorkerNode {
    name: String,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    stage: Stage,
    eliminate: bool,
    client: ShmWorkerClient,
    last_branch: AtomicU64,
}

impl ShmWorkerNode {
    pub fn spawn(
        name: impl Into<String>,
        inputs: Vec<Port>,
        outputs: Vec<Port>,
        stage: Stage,
        eliminate: bool,
        eq_dim: usize,
        command: Vec<String>,
        workdir: Option<std::path::PathBuf>,
    ) -> Result<Self, String> {
        let in_f64_count: usize = inputs.iter().map(|p| p.width).sum();
        let out_f64_count: usize = outputs.iter().map(|p| p.width).sum();
        let client = ShmWorkerClient::spawn(&ShmWorkerSpec {
            command,
            workdir,
            env: Vec::new(),
            in_f64_count,
            out_f64_count,
            eq_dim,
            slot_payload_bytes: 128 * 1024,
            num_slots: FY_SHM_DEFAULT_SLOTS,
        })?;
        let initial_branch = client.branch().unwrap_or(1);
        Ok(Self {
            name: name.into(),
            inputs,
            outputs,
            stage,
            eliminate,
            client,
            last_branch: AtomicU64::new(initial_branch),
        })
    }

    pub fn client(&self) -> &ShmWorkerClient {
        &self.client
    }

    fn flatten_ports(&self, view: &View<'_>, ports: &[Port]) -> Result<Vec<f64>, Error> {
        let total: usize = ports.iter().map(|p| p.width).sum();
        let mut flat = Vec::with_capacity(total);
        for port in ports {
            let slice = view.get(&port.name)?;
            flat.extend_from_slice(slice);
        }
        Ok(flat)
    }

    fn map_node_err(&self, err: Error) -> Error {
        match err {
            Error::Domain { reason, .. } => Error::Domain {
                node: self.name.clone(),
                reason,
            },
            Error::Node { reason, .. } => Error::Node {
                node: self.name.clone(),
                reason,
            },
            other => other,
        }
    }
}

impl CouplingNode for ShmWorkerNode {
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
        match self.client.branch() {
            Ok(b) => {
                self.last_branch.store(b, Ordering::Relaxed);
                b
            }
            Err(_) => self.last_branch.load(Ordering::Relaxed).wrapping_add(1),
        }
    }

    fn stage(&self) -> Stage {
        self.stage
    }

    fn eliminate(&self) -> bool {
        self.eliminate
    }

    fn solve(&self, inputs: &View<'_>, time: Interval) -> Result<Values, Error> {
        let flat_in = self.flatten_ports(inputs, &self.inputs)?;
        let flat_out = self
            .client
            .eval_f64(&flat_in, time)
            .map_err(|e| self.map_node_err(e))?;
        let mut out = Values::new();
        let mut cursor = 0usize;
        for port in &self.outputs {
            let end = cursor + port.width;
            out.insert(port.name.clone(), flat_out[cursor..end].to_vec());
            cursor = end;
        }
        Ok(out)
    }

    fn equations(&self, candidate: &View<'_>, time: Interval) -> Result<Equations, Error> {
        let flat_in = self.flatten_ports(candidate, &self.inputs)?;
        let flat_out = self.flatten_ports(candidate, &self.outputs)?;
        self.client
            .equations_f64(&flat_in, &flat_out, time)
            .map_err(|e| self.map_node_err(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tight_coupling::{
        encode, verify_fixed_old_state_contract, Graph, HostClosureNode, JfnkOptions, Location,
    };
    use std::sync::Arc;
    use std::time::Instant;

    fn py_worker_bin() -> Option<String> {
        for cand in ["python3.14", "python3"] {
            if let Ok(status) = Command::new(cand).arg("--version").output() {
                if status.status.success() {
                    return Some(cand.to_string());
                }
            }
        }
        None
    }

    const PY_CLOSURE_WORKER: &str = r#"
import array, mmap, os, socket, struct

sock_fd = int(os.environ["FY_TIGHT_SOCK_FD"])
mode = os.environ.get("FY_TEST_MODE", "normal")
sock = socket.socket(fileno=sock_fd)

data, ancdata, _flags, _addr = sock.recvmsg(32, socket.CMSG_SPACE(4))
eval_id, opcode, _st, slot_idx, _pbytes, region_bytes = struct.unpack("=QIIIII", data[:24]) if False else struct.unpack("=QIiIIQ", data)
shm_fd = None
for level, ctype, cdata in ancdata:
    if level == socket.SOL_SOCKET and ctype == socket.SCM_RIGHTS:
        shm_fd = struct.unpack("i", cdata[:4])[0]
        break
assert shm_fd is not None
assert opcode == 1  # INIT

mm = mmap.mmap(shm_fd, region_bytes, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
os.close(shm_fd)

HDR_FMT = "=QIIQQIIIIQQQQIIddQ16s"
magic, version, _fl, _rb, slot_stride, num_slots, in_cnt, out_cnt, eq_cnt, in_off, out_off, eq_off, err_off, err_cap, _r0, _ts, _dt, branch_id, _res = struct.unpack(HDR_FMT, mm[:128])
assert magic == 0x4659544353484D31

def send_reply(eid, op, status, sidx, pbytes=0, aux=0):
    sock.sendall(struct.pack("=QIiIIQ", eid, op, status, sidx, pbytes, aux))

def write_err(sidx, msg):
    raw = msg.encode("utf-8")[:err_cap]
    base = 128 + sidx * slot_stride + err_off
    mm[base:base+len(raw)] = raw
    return len(raw)

send_reply(eval_id, opcode, 0, 0, 0, branch_id)

current_branch = 1
eval_counter = 0

while True:
    frame = sock.recv(32)
    if not frame or len(frame) < 32:
        break
    eid, op, _st, sidx, pbytes, aux = struct.unpack("=QIiIIQ", frame)
    if op == 99:  # SHUTDOWN
        send_reply(eid, op, 0, sidx, 0, 0)
        break
    slot_base = 128 + sidx * slot_stride
    if op == 7:  # BRANCH
        send_reply(eid, op, 0, sidx, 0, current_branch)
        continue
    if op in (5, 6):  # COMMIT / ROLLBACK
        send_reply(eid, op, 0, sidx, 0, aux)
        continue
    if op == 2:  # EVAL_F64
        eval_counter += 1
        vals = struct.unpack_from(f"={in_cnt}d", mm, slot_base + in_off)
        if mode == "branch_flip" and eval_counter >= 3:
            current_branch = 2
            n = write_err(sidx, "regime transition H->L")
            send_reply(eid, op, 2, sidx, n, current_branch)
            continue
        if any(v <= 0.0 for v in vals):
            n = write_err(sidx, "non-positive electron temperature")
            send_reply(eid, op, 1, sidx, n, 0)
            continue
        chi = [0.5 + 0.25 * (v / 100.0) ** 2 for v in vals]
        struct.pack_into(f"={out_cnt}d", mm, slot_base + out_off, *chi)
        send_reply(eid, op, 0, sidx, out_cnt * 8, 0)
    elif op == 4:  # EQUATIONS_F64
        te = struct.unpack_from(f"={in_cnt}d", mm, slot_base + in_off)
        chi = struct.unpack_from(f"={out_cnt}d", mm, slot_base + out_off)
        if any(v <= 0.0 for v in te):
            n = write_err(sidx, "negative temperature in equations")
            send_reply(eid, op, 1, sidx, n, 0)
            continue
        eq_dim = eq_cnt // 3
        res = [chi[i] - (0.5 + 0.25 * (te[i] / 100.0) ** 2) for i in range(eq_dim)]
        scales = [1.0] * eq_dim
        budgets = [1e-12] * eq_dim
        struct.pack_into(f"={eq_cnt}d", mm, slot_base + eq_off, *(res + scales + budgets))
        send_reply(eid, op, 0, sidx, eq_cnt * 8, 0)
    elif op == 3:  # EVAL_FLAT_TREE
        n_off, name_off, f_off, i_off, n_len, name_len, f_len, i_len, reply_off, reply_max = struct.unpack_from("=QQQQIIIIQQ", mm, slot_base)
        # Double every f64 leaf inside the mmap Flat Tree payload and return intact topology.
        nodes = mm[slot_base + n_off : slot_base + n_off + n_len * 4]
        names = mm[slot_base + name_off : slot_base + name_off + name_len]
        f64s = list(struct.unpack_from(f"={f_len}d", mm, slot_base + f_off)) if f_len else []
        f64s = [x * 2.0 + 1.0 for x in f64s]
        ints = mm[slot_base + i_off : slot_base + i_off + i_len * 8]

        def align8(x):
            return (x + 7) & ~7

        rn_off = align8(reply_off + 64)
        rname_off = align8(rn_off + len(nodes))
        rf_off = align8(rname_off + len(names))
        ri_off = align8(rf_off + f_len * 8)
        rend = align8(ri_off + len(ints))
        assert rend <= reply_off + reply_max
        mm[slot_base + rn_off : slot_base + rn_off + len(nodes)] = nodes
        mm[slot_base + rname_off : slot_base + rname_off + len(names)] = names
        if f_len:
            struct.pack_into(f"={f_len}d", mm, slot_base + rf_off, *f64s)
        mm[slot_base + ri_off : slot_base + ri_off + len(ints)] = ints
        struct.pack_into("=QQQQIIIIQQ", mm, slot_base + reply_off, rn_off, rname_off, rf_off, ri_off, n_len, name_len, f_len, i_len, 0, 0)
        send_reply(eid, op, 0, sidx, rend - reply_off, 0)
    else:
        n = write_err(sidx, f"unknown opcode {op}")
        send_reply(eid, op, 4, sidx, n, 0)
"#;

    fn make_port(name: &str, units: &str, width: usize, scale: f64) -> Port {
        Port {
            name: name.to_string(),
            units: units.to_string(),
            domain: "core_1d:rho_tor_norm:cocos17".to_string(),
            width,
            location: Location::Cell,
            scale,
        }
    }

    #[test]
    fn shm_worker_matches_in_process_jfnk_bit_exact_and_fast() {
        let Some(py) = py_worker_bin() else {
            return;
        };
        let n = 4usize;
        let p_te = make_port("te", "eV", n, 100.0);
        let p_chi = make_port("chi", "m^2.s^-1", n, 1.0);
        let p_te_old = make_port("te_old", "eV", n, 100.0);
        let time = Interval { start: 0.0, dt: 0.05 };

        let transport_node = HostClosureNode::new(
            "transport",
            vec![p_te_old.clone(), p_chi.clone()],
            vec![p_te.clone()],
            Stage::Transport,
            false,
            Arc::new(|| 1),
            Arc::new(move |view, t| {
                let te_old = view.get("te_old")?;
                let chi = view.get("chi")?;
                let te: Vec<f64> = te_old
                    .iter()
                    .zip(chi.iter())
                    .map(|(&to, &c)| (to + t.dt * 2000.0) / (1.0 + t.dt * c))
                    .collect();
                let mut out = Values::new();
                out.insert("te".to_string(), te);
                Ok(out)
            }),
            Arc::new(move |cand, t| {
                let te_old = cand.get("te_old")?;
                let chi = cand.get("chi")?;
                let te = cand.get("te")?;
                let values: Vec<f64> = (0..n)
                    .map(|i| te[i] * (1.0 + t.dt * chi[i]) - (te_old[i] + t.dt * 2000.0))
                    .collect();
                Ok(Equations {
                    values,
                    scales: vec![100.0; n],
                    budgets: vec![1e-10; n],
                })
            }),
        );

        let closure_inproc = HostClosureNode::new(
            "turbulence_closure",
            vec![p_te.clone()],
            vec![p_chi.clone()],
            Stage::Constitutive,
            false,
            Arc::new(|| 1),
            Arc::new(move |view, _t| {
                let te = view.get("te")?;
                let chi: Vec<f64> = te
                    .iter()
                    .map(|&v| 0.5 + 0.25 * (v / 100.0).powi(2))
                    .collect();
                let mut out = Values::new();
                out.insert("chi".to_string(), chi);
                Ok(out)
            }),
            Arc::new(move |cand, _t| {
                let te = cand.get("te")?;
                let chi = cand.get("chi")?;
                let values: Vec<f64> = (0..n)
                    .map(|i| chi[i] - (0.5 + 0.25 * (te[i] / 100.0).powi(2)))
                    .collect();
                Ok(Equations {
                    values,
                    scales: vec![1.0; n],
                    budgets: vec![1e-12; n],
                })
            }),
        );

        let closure_shm = ShmWorkerNode::spawn(
            "turbulence_closure",
            vec![p_te.clone()],
            vec![p_chi.clone()],
            Stage::Constitutive,
            false,
            n,
            vec![py, "-c".to_string(), PY_CLOSURE_WORKER.to_string()],
            None,
        )
        .expect("spawn shm worker");

        let mut probe_in = Values::new();
        probe_in.insert("te".to_string(), vec![100.0; n]);
        verify_fixed_old_state_contract(&closure_shm, &probe_in, time, 1e-7)
            .expect("shm worker passes fixed-old-state reentrancy contract");

        let mut initial = Values::new();
        initial.insert("te_old".to_string(), vec![80.0, 90.0, 100.0, 110.0]);
        initial.insert("te".to_string(), vec![100.0; n]);
        initial.insert("chi".to_string(), vec![1.0; n]);

        let g_inproc =
            Graph::new(vec![&transport_node, &closure_inproc], vec![p_te_old.clone()]).unwrap();
        let solved_inproc = g_inproc
            .solve_jfnk(&initial, time, &JfnkOptions::default())
            .expect("in-proc JFNK converges");

        let g_shm =
            Graph::new(vec![&transport_node, &closure_shm], vec![p_te_old]).unwrap();
        let solved_shm = g_shm
            .solve_jfnk(&initial, time, &JfnkOptions::default())
            .expect("shm JFNK converges");

        assert!(solved_shm.diagnostics.max_equation_budget_ratio <= 1.0);
        assert!(solved_shm.candidate.report.interface_defect < 1e-8);
        for k in ["te", "chi"] {
            let a = &solved_inproc.candidate.values[k];
            let b = &solved_shm.candidate.values[k];
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b.iter()) {
                assert_eq!(x.to_bits(), y.to_bits(), "bit-exact mismatch on {k}");
            }
        }

        // Measure 200 sequential IPC round-trips to verify us-level latency (no per-call spawn).
        let t0 = Instant::now();
        let sample_in = [100.0, 110.0, 120.0, 130.0];
        for _ in 0..200 {
            let out = closure_shm.client().eval_f64(&sample_in, time).unwrap();
            assert_eq!(out.len(), 4);
        }
        let per_call_us = t0.elapsed().as_micros() / 200;
        assert!(
            per_call_us < 2000,
            "unexpectedly slow shm RPC: {per_call_us} us/call"
        );
        closure_shm.client().commit(1).expect("commit works");
        closure_shm.client().rollback(1).expect("rollback works");
    }

    #[test]
    fn shm_worker_handles_flat_tree_domain_and_branch_errors() {
        let Some(py) = py_worker_bin() else {
            return;
        };
        let p_te = make_port("te", "eV", 2, 100.0);
        let p_chi = make_port("chi", "m^2.s^-1", 2, 1.0);
        let time = Interval { start: 0.0, dt: 0.1 };

        // 1. Flat Tree zero-copy round-trip & DomainError check
        let worker = ShmWorkerNode::spawn(
            "shm_test",
            vec![p_te.clone()],
            vec![p_chi.clone()],
            Stage::Constitutive,
            false,
            2,
            vec![py.clone(), "-c".to_string(), PY_CLOSURE_WORKER.to_string()],
            None,
        )
        .expect("spawn normal worker");

        let mut root_map = crate::node::Map::new();
        root_map.insert(
            "profiles".to_string(),
            Val::Array(crate::node::Array {
                shape: vec![3],
                data: crate::node::ArrayData::F64(vec![10.0, 20.0, 30.0]),
            }),
        );
        let input_val = Val::Map(root_map);
        let bufs = encode(&input_val);
        let reply_val = worker
            .client()
            .eval_flat_tree(&bufs)
            .expect("Flat Tree roundtrip succeeds");
        let Val::Map(reply_map) = reply_val else {
            panic!("expected Map reply");
        };
        assert_eq!(
            reply_map.get("profiles"),
            Some(&Val::Array(crate::node::Array {
                shape: vec![3],
                data: crate::node::ArrayData::F64(vec![21.0, 41.0, 61.0]),
            }))
        );

        let err = worker
            .client()
            .eval_f64(&[-5.0, 10.0], time)
            .expect_err("negative input triggers DomainError");
        assert!(matches!(err, Error::Domain { .. }), "got {err:?}");

        // 2. BranchChanged propagation
        let client_branch = ShmWorkerClient::spawn(&ShmWorkerSpec {
            command: vec![py, "-c".to_string(), PY_CLOSURE_WORKER.to_string()],
            workdir: None,
            env: vec![("FY_TEST_MODE".to_string(), "branch_flip".to_string())],
            in_f64_count: 2,
            out_f64_count: 2,
            eq_dim: 2,
            slot_payload_bytes: 64 * 1024,
            num_slots: 2,
        })
        .expect("spawn branch_flip worker");
        assert!(client_branch.eval_f64(&[100.0, 100.0], time).is_ok());
        assert!(client_branch.eval_f64(&[100.0, 100.0], time).is_ok());
        let b_err = client_branch
            .eval_f64(&[100.0, 100.0], time)
            .expect_err("3rd call flips branch");
        assert!(
            matches!(b_err, Error::BranchChanged(_)),
            "expected BranchChanged, got {b_err:?}"
        );
    }
}
