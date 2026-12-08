/*
 * fylite cross-process tight-coupling & zero-copy Flat Tree shared-memory ABI (C99).
 *
 * Control plane: UDS socketpair transmitting 32-byte `FyControlFrame` messages
 *                (initial handshake also receives the shared memory FD via SCM_RIGHTS).
 * Data plane:    Anonymous POSIX shared memory (`memfd_create` / `shm_open` + `mmap`)
 *                with a 128-byte `FyShmHeader` followed by `num_slots` ping-pong slots.
 *
 * Notice all structures use natural C alignment with explicit padding fields and zero
 * implicit compiler padding, matching Rust `#[repr(C)]` definitions byte-for-byte.
 */

#ifndef FY_TIGHT_ABI_H
#define FY_TIGHT_ABI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FY_SHM_MAGIC UINT64_C(0x4659544353484D31) /* "FYTCSHM1" */
#define FY_SHM_ABI_VERSION UINT32_C(1)
#define FY_SHM_DEFAULT_SLOTS UINT32_C(2)
#define FY_ALIGN8(n) (((uint64_t)(n) + UINT64_C(7)) & ~UINT64_C(7))

typedef enum FyOpcode {
    FY_OP_INIT = 1,
    FY_OP_EVAL_F64 = 2,
    FY_OP_EVAL_FLAT_TREE = 3,
    FY_OP_EQUATIONS_F64 = 4,
    FY_OP_COMMIT = 5,
    FY_OP_ROLLBACK = 6,
    FY_OP_BRANCH = 7,
    FY_OP_SHUTDOWN = 99
} FyOpcode;

typedef enum FyStatus {
    FY_STATUS_OK = 0,
    FY_STATUS_DOMAIN_ERROR = 1,
    FY_STATUS_BRANCH_CHANGED = 2,
    FY_STATUS_NON_FINITE = 3,
    FY_STATUS_CONTRACT_ERROR = 4,
    FY_STATUS_INTERNAL_ERROR = 5
} FyStatus;

/* 32-byte bidirectional control frame sent over UDS socketpair. */
typedef struct FyControlFrame {
    uint64_t eval_id;       /* 0..8: monotonic request/step identifier */
    uint32_t opcode;        /* 8..12: FyOpcode */
    int32_t status;         /* 12..16: 0 on request, FyStatus on response */
    uint32_t slot_idx;      /* 16..20: ping-pong slot index [0, num_slots) */
    uint32_t payload_bytes; /* 20..24: active bytes written in slot (diagnostic/reply span) */
    uint64_t aux_u64;       /* 24..32: branch_id (BRANCH), error byte len, or step id */
} FyControlFrame;

/* 128-byte header placed at byte offset 0 of the mmap region. */
typedef struct FyShmHeader {
    uint64_t magic;         /* 0..8: FY_SHM_MAGIC */
    uint32_t version;       /* 8..12: FY_SHM_ABI_VERSION */
    uint32_t flags;         /* 12..16: reserved (0) */
    uint64_t region_bytes;  /* 16..24: total mmap region size in bytes */
    uint64_t slot_stride;   /* 24..32: byte stride of each slot (8-byte aligned) */
    uint32_t num_slots;     /* 32..36: number of ping-pong slots (default 2) */
    uint32_t in_f64_count;  /* 36..40: total input f64 elements for EVAL_F64 / EQUATIONS_F64 */
    uint32_t out_f64_count; /* 40..44: total output f64 elements for EVAL_F64 / EQUATIONS_F64 */
    uint32_t eq_f64_count;  /* 44..48: total residual doubles (3 * eq_dim: values, scales, budgets) */
    uint64_t in_offset;     /* 48..56: offset from slot_base to input f64[] (8-byte aligned) */
    uint64_t out_offset;    /* 56..64: offset from slot_base to output f64[] (8-byte aligned) */
    uint64_t eq_offset;     /* 64..72: offset from slot_base to eq f64[] (8-byte aligned) */
    uint64_t err_offset;    /* 72..80: offset from slot_base to UTF-8 error message buffer */
    uint32_t err_capacity;  /* 80..84: UTF-8 error buffer capacity in bytes */
    uint32_t reserved0;     /* 84..88: explicit padding (0) */
    double time_start;      /* 88..96: coupling Interval.start */
    double time_dt;         /* 96..104: coupling Interval.dt */
    uint64_t branch_id;     /* 104..112: current topological branch_id */
    uint64_t reserved[2];   /* 112..128: reserved zero */
} FyShmHeader;

/* 64-byte 4-segment Flat Tree descriptor (`fy_kernel::document::tree::Buffers`). */
typedef struct FyFlatTreeSegs {
    uint64_t nodes_offset;    /* 0..8: offset from slot_base to u32 nodes[] (8-byte aligned) */
    uint64_t names_offset;    /* 8..16: offset from slot_base to uint8_t names[] */
    uint64_t f64s_offset;     /* 16..24: offset from slot_base to double f64s[] (8-byte aligned) */
    uint64_t ints_offset;     /* 24..32: offset from slot_base to int64_t ints[] (8-byte aligned) */
    uint32_t nodes_len;       /* 32..36: number of uint32_t words in nodes[] */
    uint32_t names_len;       /* 36..40: number of bytes in names[] */
    uint32_t f64s_len;        /* 40..44: number of double elements in f64s[] */
    uint32_t ints_len;        /* 44..48: number of int64_t elements in ints[] */
    uint64_t reply_offset;    /* 48..56: offset from slot_base where reply FyFlatTreeSegs begins */
    uint64_t reply_max_bytes; /* 56..64: capacity in bytes reserved for reply descriptor + segments */
} FyFlatTreeSegs;

#ifdef __cplusplus
}
#endif

#endif /* FY_TIGHT_ABI_H */
