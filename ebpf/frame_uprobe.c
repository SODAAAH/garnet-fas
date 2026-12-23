/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Non-CO-RE eBPF uprobe program for Garnet FAS (Linux 5.10.272 without CONFIG_DEBUG_INFO_BTF).
 * Attached optionally to /system/lib64/libgui.so (BufferQueueProducer::queueBuffer primary,
 * Surface::queueBuffer secondary BLAST fallback) to capture app-side frame submission timestamps
 * across all processes of the active foreground package via BPF_MAP_TYPE_RINGBUF.
 *
 * Compile with Android NDK Clang:
 *   clang -O2 -g -target bpf -c frame_uprobe.c -o frame_uprobe.o
 */

typedef unsigned char __u8;
typedef unsigned short __u16;
typedef unsigned int __u32;
typedef unsigned long long __u64;

#define BPF_MAP_TYPE_HASH 1
#define BPF_MAP_TYPE_ARRAY 2
#define BPF_MAP_TYPE_RINGBUF 27

#define SEC(NAME) __attribute__((section(NAME), used))

struct bpf_map_def {
    __u32 type;
    __u32 key_size;
    __u32 value_size;
    __u32 max_entries;
    __u32 map_flags;
};

static __u64 (*bpf_ktime_get_ns)(void) = (void *)5;
static __u64 (*bpf_get_current_pid_tgid)(void) = (void *)14;
static void *(*bpf_map_lookup_elem)(void *map, const void *key) = (void *)1;
static void *(*bpf_ringbuf_reserve)(void *ringbuf, __u64 size, __u64 flags) = (void *)131;
static void (*bpf_ringbuf_submit)(void *data, __u64 flags) = (void *)132;

struct user_pt_regs {
    __u64 regs[31];
    __u64 sp;
    __u64 pc;
    __u64 pstate;
};

struct frame_submit_event {
    __u64 timestamp_ns;
    __u64 producer_ptr;
    __u32 pid;
    __u32 tid;
};

struct bpf_map_def SEC("maps") target_pid_map = {
    .type = BPF_MAP_TYPE_HASH,
    .key_size = sizeof(__u32),
    .value_size = sizeof(__u32),
    .max_entries = 32,
    .map_flags = 0,
};

struct bpf_map_def SEC("maps") frame_events = {
    .type = BPF_MAP_TYPE_RINGBUF,
    .key_size = 0,
    .value_size = 0,
    .max_entries = 1 << 14, /* 16 KB ring buffer */
    .map_flags = 0,
};

/* Cumulative dropped-event counter incremented atomically on bpf_ringbuf_reserve failure. */
struct bpf_map_def SEC("maps") dropped_events = {
    .type = BPF_MAP_TYPE_ARRAY,
    .key_size = sizeof(__u32),
    .value_size = sizeof(__u64),
    .max_entries = 1,
    .map_flags = 0,
};

SEC("uprobe/queue_buffer")
int handle_queue_buffer(struct user_pt_regs *ctx)
{
    __u64 pid_tgid = bpf_get_current_pid_tgid();
    __u32 pid = (__u32)(pid_tgid >> 32);
    __u32 tid = (__u32)pid_tgid;

    __u32 *target_val = bpf_map_lookup_elem(&target_pid_map, &pid);
    if (!target_val || *target_val == 0) {
        return 0;
    }

    struct frame_submit_event *ev = bpf_ringbuf_reserve(&frame_events, sizeof(*ev), 0);
    if (!ev) {
        __u32 zero_key = 0;
        __u64 *drops = bpf_map_lookup_elem(&dropped_events, &zero_key);
        if (drops) {
            __sync_fetch_and_add(drops, 1);
        }
        return 0;
    }
    ev->timestamp_ns = bpf_ktime_get_ns();
    ev->producer_ptr = ctx->regs[0];
    ev->pid = pid;
    ev->tid = tid;
    bpf_ringbuf_submit(ev, 0);
    return 0;
}

char LICENSE[] SEC("license") = "Apache-2.0";
