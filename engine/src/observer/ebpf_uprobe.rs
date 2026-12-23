use crate::types::CpuTopologyInfo;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub const BPF_MAP_TYPE_HASH: u32 = 1;
pub const BPF_MAP_TYPE_ARRAY: u32 = 2;
pub const BPF_MAP_TYPE_RINGBUF: u32 = 27;
pub const BPF_MAP_CREATE_ATTR_SIZE: usize = 64; // Linux 5.10 uapi/linux/bpf.h through btf_vmlinux_value_type_id
pub const BPF_OBJ_NAME_LEN: usize = 16;
pub const BPF_PSEUDO_MAP_FD: u8 = 1;
pub const BPF_RINGBUF_BUSY_BIT: u32 = 1 << 31;
pub const BPF_RINGBUF_DISCARD_BIT: u32 = 1 << 30;
pub const EBPF_WATCHDOG_TIMEOUT_MS: u64 = 2_500;
pub const EBPF_WATCHDOG_MIN_SF_FPS: f64 = 15.0;
pub const EBPF_WATCHDOG_MIN_SF_FRAMES: usize = 8;

/// Matches `struct frame_submit_event` in `ebpf/frame_uprobe.c` byte-for-byte.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameSubmitEvent {
    pub timestamp_ns: u64,
    pub producer_ptr: u64,
    pub pid: u32,
    pub tid: u32,
}

const _: () = assert!(std::mem::size_of::<FrameSubmitEvent>() == 24);

#[derive(Debug, Clone)]
pub struct EbpfCapability {
    pub tracefs_uprobes: bool,
    pub bpffs_mounted: bool,
    pub libgui_present: bool,
    pub btf_present: bool,
    pub probe_object_present: bool,
    pub status_summary: String,
}

impl EbpfCapability {
    pub fn probe(probe_object_path: &Path) -> Self {
        let tracefs_uprobes = Path::new("/sys/kernel/tracing/uprobe_events").exists();
        let bpffs_mounted = Path::new("/sys/fs/bpf").exists();
        let libgui_present = Path::new("/system/lib64/libgui.so").exists();
        let btf_present = Path::new("/sys/kernel/btf/vmlinux").exists();
        let probe_object_present = probe_object_path.exists();

        let status_summary = if !probe_object_present {
            "ebpf object missing (SurfaceFlinger primary active)".to_string()
        } else if (tracefs_uprobes
            || Path::new("/sys/bus/event_source/devices/uprobe/type").exists())
            && bpffs_mounted
            && libgui_present
        {
            if btf_present {
                "dual-plane eBPF ready (uprobes + bpffs + BTF)".to_string()
            } else {
                "dual-plane non-CO-RE eBPF ready (no kernel BTF required)".to_string()
            }
        } else {
            "kernel eBPF uprobe prerequisites missing (SurfaceFlinger fallback)".to_string()
        };

        Self {
            tracefs_uprobes,
            bpffs_mounted,
            libgui_present,
            btf_present,
            probe_object_present,
            status_summary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BpfMapSpec {
    pub name: String,
    pub sym_index: usize,
    pub map_type: u32,
    pub key_size: u32,
    pub value_size: u32,
    pub max_entries: u32,
    pub map_flags: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BpfReloc {
    pub offset: u64,
    pub sym_index: u32,
    pub rel_type: u32,
}

#[derive(Debug, Clone)]
pub struct ParsedBpfObject {
    pub prog_section: String,
    pub insns: Vec<u8>,
    pub maps: Vec<BpfMapSpec>,
    pub relocs: Vec<BpfReloc>,
    pub license: String,
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, String> {
    let slice = buf
        .get(off..off + 2)
        .ok_or_else(|| format!("ELF truncated at u16 offset {}", off))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, String> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| format!("ELF truncated at u32 offset {}", off))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, String> {
    let slice = buf
        .get(off..off + 8)
        .ok_or_else(|| format!("ELF truncated at u64 offset {}", off))?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_cstr(buf: &[u8], off: usize) -> String {
    if off >= buf.len() {
        return String::new();
    }
    let slice = &buf[off..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).to_string()
}

#[derive(Debug, Clone, Copy)]
struct Elf64Shdr {
    sh_name: u32,
    sh_type: u32,
    sh_offset: u64,
    sh_size: u64,
    sh_link: u32,
    sh_info: u32,
    sh_entsize: u64,
}

fn parse_elf64_shdrs(elf: &[u8]) -> Result<(u16, Vec<Elf64Shdr>, usize), String> {
    if elf.len() < 64 || &elf[0..4] != b"\x7fELF" {
        return Err("Not a valid ELF binary".to_string());
    }
    if elf[4] != 2 || elf[5] != 1 {
        return Err("Unsupported ELF class/endianness (expected ELF64 LE)".to_string());
    }
    let e_machine = read_u16_le(elf, 18)?;
    let e_shoff = read_u64_le(elf, 40)? as usize;
    let e_shentsize = read_u16_le(elf, 58)? as usize;
    let e_shnum = read_u16_le(elf, 60)? as usize;
    let e_shstrndx = read_u16_le(elf, 62)? as usize;
    if e_shentsize < 64 || e_shnum == 0 {
        return Err("ELF contains no section headers".to_string());
    }
    let mut shdrs = Vec::with_capacity(e_shnum);
    for i in 0..e_shnum {
        let base = e_shoff
            .checked_add(i * e_shentsize)
            .ok_or("ELF section header overflow")?;
        if base + 64 > elf.len() {
            return Err("ELF section header truncated".to_string());
        }
        shdrs.push(Elf64Shdr {
            sh_name: read_u32_le(elf, base)?,
            sh_type: read_u32_le(elf, base + 4)?,
            sh_offset: read_u64_le(elf, base + 24)?,
            sh_size: read_u64_le(elf, base + 32)?,
            sh_link: read_u32_le(elf, base + 40)?,
            sh_info: read_u32_le(elf, base + 44)?,
            sh_entsize: read_u64_le(elf, base + 56)?,
        });
    }
    Ok((e_machine, shdrs, e_shstrndx))
}

fn sh_slice<'a>(elf: &'a [u8], sh: &Elf64Shdr) -> Result<&'a [u8], String> {
    let start = sh.sh_offset as usize;
    let end = start
        .checked_add(sh.sh_size as usize)
        .ok_or("ELF section range overflow")?;
    elf.get(start..end)
        .ok_or_else(|| "ELF section truncated".to_string())
}

/// Resolves ordered uprobe symbol candidates from ELF64 `.dynsym` + `PT_LOAD` mapping:
/// primary `BufferQueueProducer::queueBuffer`, followed by secondary BLAST fallback `Surface::queueBuffer`.
pub fn resolve_elf_symbol_candidates(elf: &[u8]) -> Result<Vec<(String, u64)>, String> {
    const PT_LOAD: u32 = 1;
    const PF_X: u32 = 1;
    const SHT_DYNSYM: u32 = 11;
    const STT_FUNC: u8 = 2;

    let (_machine, shdrs, _shstrndx) = parse_elf64_shdrs(elf)?;
    let e_phoff = read_u64_le(elf, 32)? as usize;
    let e_phentsize = read_u16_le(elf, 54)? as usize;
    let e_phnum = read_u16_le(elf, 56)? as usize;
    if e_phnum > 0 && e_phentsize < 56 {
        return Err(format!("ELF e_phentsize too small: {}", e_phentsize));
    }

    let mut loads: Vec<(u64, u64, u64)> = Vec::new(); // (p_vaddr, p_filesz, p_offset) for executable PT_LOAD
    for i in 0..e_phnum {
        let off = i
            .checked_mul(e_phentsize)
            .ok_or("ELF program header index overflow")?;
        let base = e_phoff
            .checked_add(off)
            .ok_or("ELF program header overflow")?;
        let end = base
            .checked_add(56)
            .ok_or("ELF program header bounds overflow")?;
        if end > elf.len() {
            return Err("ELF program header truncated".to_string());
        }
        let p_type = read_u32_le(elf, base)?;
        let p_flags = read_u32_le(elf, base + 4)?;
        if p_type == PT_LOAD && (p_flags & PF_X) != 0 {
            let p_offset = read_u64_le(elf, base + 8)?;
            let p_vaddr = read_u64_le(elf, base + 16)?;
            let p_filesz = read_u64_le(elf, base + 32)?;
            loads.push((p_vaddr, p_filesz, p_offset));
        }
    }
    if loads.is_empty() {
        return Err("ELF has no executable PT_LOAD segments".to_string());
    }

    let dynsym = shdrs
        .iter()
        .find(|s| s.sh_type == SHT_DYNSYM)
        .ok_or_else(|| "ELF missing SHT_DYNSYM section".to_string())?;
    let strtab_sh = shdrs
        .get(dynsym.sh_link as usize)
        .ok_or_else(|| "ELF SHT_DYNSYM linked strtab invalid".to_string())?;
    let sym_bytes = sh_slice(elf, dynsym)?;
    let str_bytes = sh_slice(elf, strtab_sh)?;
    let entsize = if dynsym.sh_entsize >= 24 {
        dynsym.sh_entsize as usize
    } else {
        24
    };

    let mut primary: Option<(String, u64)> = None;
    let mut secondary_exact: Option<(String, u64)> = None;
    let mut secondary_any: Option<(String, u64)> = None;
    let count = sym_bytes.len() / entsize;
    for i in 0..count {
        let base = i.checked_mul(entsize).ok_or("ELF symtab index overflow")?;
        if base.checked_add(24).is_none_or(|e| e > sym_bytes.len()) {
            break;
        }
        let st_name = read_u32_le(sym_bytes, base)? as usize;
        let st_info = sym_bytes[base + 4];
        if (st_info & 0x0f) != STT_FUNC {
            continue;
        }
        let st_value = read_u64_le(sym_bytes, base + 8)?;
        if st_value == 0 {
            continue;
        }
        let name = read_cstr(str_bytes, st_name);
        if !name.contains("queueBuffer")
            || name.contains("dequeue")
            || name.contains("cancel")
            || name.contains("queueBuffers")
        {
            continue;
        }
        let is_primary = name.contains("BufferQueueProducer");
        let is_surface_exact = name.contains("Surface11queueBuffer");
        let is_surface_any = name.contains("Surface") && name.contains("queueBuffer");
        if !is_primary && !is_surface_any {
            continue;
        }
        if let Some((vaddr, _filesz, offset)) = loads
            .iter()
            .copied()
            .find(|&(va, fsz, _)| st_value >= va && st_value < va.saturating_add(fsz))
        {
            let file_off = st_value - vaddr + offset;
            if is_primary && primary.is_none() {
                primary = Some((name, file_off));
            } else if is_surface_exact && secondary_exact.is_none() {
                secondary_exact = Some((name, file_off));
            } else if is_surface_any && secondary_any.is_none() {
                secondary_any = Some((name, file_off));
            }
        }
    }

    let mut candidates = Vec::new();
    if let Some(p) = primary {
        candidates.push(p);
    }
    if let Some(s) = secondary_exact.or(secondary_any) {
        if !candidates.iter().any(|(_, off)| *off == s.1) {
            candidates.push(s);
        }
    }
    if candidates.is_empty() {
        return Err(
            "queueBuffer STT_FUNC symbol not found in executable PT_LOAD (tried BufferQueueProducer & Surface)"
                .to_string(),
        );
    }
    Ok(candidates)
}

/// Resolves the highest-priority file offset for `BufferQueueProducer::queueBuffer` (primary) or
/// `Surface::queueBuffer` (secondary BLAST fallback) using ELF64 `.dynsym` + `PT_LOAD` mapping.
pub fn resolve_elf_symbol_file_offset(elf: &[u8]) -> Result<(String, u64), String> {
    resolve_elf_symbol_candidates(elf).map(|mut c| c.remove(0))
}

/// Parses a Linux CPU list string such as `"0-7"` or `"0-3,5,7"` into sorted unique CPU indices.
pub fn parse_online_cpus_list(raw: &str) -> Vec<i32> {
    let mut cpus: Vec<i32> = Vec::new();
    for part in raw.trim().split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = token.split_once('-') {
            if let (Ok(start), Ok(end)) =
                (start_s.trim().parse::<i32>(), end_s.trim().parse::<i32>())
            {
                if start >= 0 && end >= start && end - start <= 256 {
                    for c in start..=end {
                        cpus.push(c);
                    }
                }
            }
        } else if let Ok(cpu) = token.parse::<i32>() {
            if cpu >= 0 {
                cpus.push(cpu);
            }
        }
    }
    cpus.sort_unstable();
    cpus.dedup();
    if cpus.is_empty() {
        vec![0]
    } else {
        cpus
    }
}

/// Computes deterministic `(to_insert, to_delete)` PID transitions between two tracked PID sets.
pub fn diff_pid_sets(prev: &HashSet<u32>, next: &HashSet<u32>) -> (Vec<u32>, Vec<u32>) {
    let mut to_insert: Vec<u32> = next
        .iter()
        .copied()
        .filter(|pid| *pid > 0 && !prev.contains(pid))
        .collect();
    let mut to_delete: Vec<u32> = prev
        .iter()
        .copied()
        .filter(|pid| *pid > 0 && !next.contains(pid))
        .collect();
    to_insert.sort_unstable();
    to_delete.sort_unstable();
    (to_insert, to_delete)
}

/// Returns `true` iff `ev_pid` belongs to the non-empty active foreground package PID set.
pub fn should_accept_event_pid(active_pids: &HashSet<u32>, ev_pid: u32) -> bool {
    !active_pids.is_empty() && active_pids.contains(&ev_pid)
}

/// Selects a single CPU index for `perf_event_open(type=uprobe, pid=-1, cpu=target_cpu)` so the
/// kernel registers one global `local_trace_uprobe` consumer instead of N duplicate consumers.
pub fn select_single_uprobe_cpu(online_cpus: &[i32]) -> i32 {
    if online_cpus.contains(&0) {
        0
    } else {
        online_cpus.first().copied().unwrap_or(0)
    }
}

pub const EBPF_MIN_FRAME_GAP_NS: u64 = 1_000_000; // 1.0 ms safety net (supports up to 240 FPS)
pub const EBPF_PRODUCER_WINDOW_NS: u64 = 2_000_000_000; // 2.0 s rolling dominant-producer window
pub const EBPF_PRODUCER_STALE_NS: u64 = 1_500_000_000; // 1.5 s silence allows re-locking producer

/// Tracks per-`BufferQueueProducer*` (`x0`) submission counts over a rolling 2 s window and
/// locks frame-interval ingestion to the dominant game surface producer so secondary UI overlays
/// never interleave and inflate measured FPS.
#[derive(Debug, Default)]
pub struct DominantProducerTracker {
    window: VecDeque<(u64, u64)>, // (timestamp_ns, producer_ptr)
    locked_ptr: Option<u64>,
    locked_last_ts_ns: u64,
}

impl DominantProducerTracker {
    pub fn reset(&mut self) {
        self.window.clear();
        self.locked_ptr = None;
        self.locked_last_ts_ns = 0;
    }

    pub fn locked_producer(&self) -> Option<u64> {
        self.locked_ptr
    }

    /// Records `(timestamp_ns, producer_ptr)` and returns `true` iff this event belongs to the
    /// dominant active producer (or if `producer_ptr == 0`, in which case locking is bypassed).
    pub fn accept(&mut self, timestamp_ns: u64, producer_ptr: u64) -> bool {
        if timestamp_ns == 0 {
            return false;
        }
        if producer_ptr == 0 {
            return true;
        }
        while let Some(&(front_ts, _)) = self.window.front() {
            if timestamp_ns.saturating_sub(front_ts) > EBPF_PRODUCER_WINDOW_NS {
                self.window.pop_front();
            } else {
                break;
            }
        }
        if self.window.len() >= 1024 {
            self.window.pop_front();
        }
        self.window.push_back((timestamp_ns, producer_ptr));

        // Tally per-producer counts in a small linear vector (typically 1-5 producers).
        let mut counts: Vec<(u64, usize)> = Vec::with_capacity(8);
        for &(_, ptr) in &self.window {
            if let Some(entry) = counts.iter_mut().find(|(p, _)| *p == ptr) {
                entry.1 += 1;
            } else {
                counts.push((ptr, 1));
            }
        }

        let mut best_ptr = producer_ptr;
        let mut best_cnt = 0usize;
        let mut cur_cnt = 0usize;
        for &(ptr, cnt) in &counts {
            if Some(ptr) == self.locked_ptr {
                cur_cnt = cnt;
            }
            if cnt > best_cnt || (cnt == best_cnt && Some(ptr) == self.locked_ptr) {
                best_ptr = ptr;
                best_cnt = cnt;
            }
        }

        if let Some(cur) = self.locked_ptr {
            if producer_ptr == cur && timestamp_ns > self.locked_last_ts_ns {
                self.locked_last_ts_ns = timestamp_ns;
            }
            let stale =
                timestamp_ns.saturating_sub(self.locked_last_ts_ns) >= EBPF_PRODUCER_STALE_NS;
            if stale && producer_ptr != cur {
                self.window.retain(|&(_, p)| p != cur);
                self.locked_ptr = Some(producer_ptr);
                self.locked_last_ts_ns = timestamp_ns;
            } else if best_ptr != cur {
                let clearly_dominant = best_cnt >= 10 && best_cnt >= cur_cnt.saturating_mul(2);
                if clearly_dominant {
                    self.locked_ptr = Some(best_ptr);
                    self.locked_last_ts_ns = self
                        .window
                        .iter()
                        .rev()
                        .find(|(_, p)| *p == best_ptr)
                        .map(|(t, _)| *t)
                        .unwrap_or(timestamp_ns);
                }
            }
        } else if counts.len() == 1 || best_cnt >= 3 {
            self.locked_ptr = Some(best_ptr);
            self.locked_last_ts_ns = self
                .window
                .iter()
                .rev()
                .find(|(_, p)| *p == best_ptr)
                .map(|(t, _)| *t)
                .unwrap_or(timestamp_ns);
        }

        match self.locked_ptr {
            Some(locked) => producer_ptr == locked,
            None => producer_ptr == best_ptr,
        }
    }
}

/// Filters and enqueues a single ringbuf event against the full active package PID set.
/// Returns `true` if the event timestamp was accepted.
pub fn ingest_ringbuf_event(
    active_pids: &HashSet<u32>,
    queue: &mut VecDeque<u64>,
    ev: &FrameSubmitEvent,
) -> bool {
    ingest_ringbuf_event_deduped(active_pids, queue, ev, 0)
}

/// Filters, isolates the dominant `BufferQueueProducer*`, deduplicates within `min_gap_ns`,
/// and enqueues a ringbuf event.
pub fn ingest_ringbuf_event_with_producer(
    active_pids: &HashSet<u32>,
    producer_tracker: &mut DominantProducerTracker,
    queue: &mut VecDeque<u64>,
    ev: &FrameSubmitEvent,
    min_gap_ns: u64,
) -> bool {
    if !should_accept_event_pid(active_pids, ev.pid) || ev.timestamp_ns == 0 {
        return false;
    }
    if !producer_tracker.accept(ev.timestamp_ns, ev.producer_ptr) {
        return false;
    }
    ingest_ringbuf_event_deduped(active_pids, queue, ev, min_gap_ns)
}

/// Filters, deduplicates within `min_gap_ns`, and enqueues a ringbuf event.
pub fn ingest_ringbuf_event_deduped(
    active_pids: &HashSet<u32>,
    queue: &mut VecDeque<u64>,
    ev: &FrameSubmitEvent,
    min_gap_ns: u64,
) -> bool {
    if !should_accept_event_pid(active_pids, ev.pid) || ev.timestamp_ns == 0 {
        return false;
    }
    if min_gap_ns > 0
        && queue
            .back()
            .is_some_and(|&prev| ev.timestamp_ns <= prev || ev.timestamp_ns - prev < min_gap_ns)
    {
        return false;
    }
    if queue.len() >= 512 {
        queue.pop_front();
    }
    queue.push_back(ev.timestamp_ns);
    true
}

/// Formats diagnostic context for eBPF watchdog timeout logs.
pub fn format_watchdog_timeout_details(
    symbol: Option<&str>,
    offset: Option<u64>,
    active_pids: &HashSet<u32>,
    events_seen: u64,
    reason: &str,
    next_action: &str,
) -> String {
    let mut sorted_pids: Vec<u32> = active_pids.iter().copied().collect();
    sorted_pids.sort_unstable();
    format!(
        "eBPF watchdog triggered ({}) symbol={} offset={:#x} pids={:?} events={}; {}",
        reason,
        symbol.unwrap_or("unknown"),
        offset.unwrap_or(0),
        sorted_pids,
        events_seen,
        next_action
    )
}

/// Parses a non-CO-RE BPF ELF object (`ebpf/frame_uprobe.o`) with zero libbpf dependency.
pub fn parse_bpf_object(elf: &[u8]) -> Result<ParsedBpfObject, String> {
    const EM_BPF: u16 = 247;
    const SHT_SYMTAB: u32 = 2;
    const SHT_REL: u32 = 9;

    let (e_machine, shdrs, shstrndx) = parse_elf64_shdrs(elf)?;
    if e_machine != EM_BPF {
        return Err(format!(
            "Expected EM_BPF (247) object, got machine={}",
            e_machine
        ));
    }
    let shstrtab = sh_slice(
        elf,
        shdrs
            .get(shstrndx)
            .ok_or_else(|| "Invalid shstrndx".to_string())?,
    )?;

    let sec_name = |sh: &Elf64Shdr| -> String { read_cstr(shstrtab, sh.sh_name as usize) };

    let (prog_idx, prog_sh) = shdrs
        .iter()
        .enumerate()
        .find(|(_, s)| sec_name(s).starts_with("uprobe/"))
        .ok_or_else(|| "BPF object missing uprobe/* section".to_string())?;
    let prog_section = sec_name(prog_sh);
    let insns = sh_slice(elf, prog_sh)?.to_vec();
    if insns.is_empty() || !insns.len().is_multiple_of(8) {
        return Err("BPF program section has invalid instruction length".to_string());
    }

    let (maps_idx, maps_sh) = shdrs
        .iter()
        .enumerate()
        .find(|(_, s)| {
            let n = sec_name(s);
            n == "maps" || n == ".maps"
        })
        .ok_or_else(|| "BPF object missing maps/.maps section".to_string())?;
    let maps_bytes = sh_slice(elf, maps_sh)?;

    let license = shdrs
        .iter()
        .find(|s| sec_name(s) == "license")
        .and_then(|s| sh_slice(elf, s).ok())
        .map(|b| read_cstr(b, 0))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Apache-2.0".to_string());

    let symtab_sh = shdrs
        .iter()
        .find(|s| s.sh_type == SHT_SYMTAB)
        .ok_or_else(|| "BPF object missing .symtab".to_string())?;
    let strtab_sh = shdrs
        .get(symtab_sh.sh_link as usize)
        .ok_or_else(|| "BPF .symtab strtab link invalid".to_string())?;
    let sym_bytes = sh_slice(elf, symtab_sh)?;
    let str_bytes = sh_slice(elf, strtab_sh)?;
    let sym_entsz = if symtab_sh.sh_entsize >= 24 {
        symtab_sh.sh_entsize as usize
    } else {
        24
    };

    let mut maps = Vec::new();
    let sym_count = sym_bytes.len() / sym_entsz;
    for i in 0..sym_count {
        let base = i * sym_entsz;
        let st_name = read_u32_le(sym_bytes, base)? as usize;
        let st_shndx = read_u16_le(sym_bytes, base + 6)? as usize;
        let st_value = read_u64_le(sym_bytes, base + 8)? as usize;
        if st_shndx != maps_idx {
            continue;
        }
        let name = read_cstr(str_bytes, st_name);
        if name.is_empty() || st_value + 20 > maps_bytes.len() {
            continue;
        }
        maps.push(BpfMapSpec {
            name,
            sym_index: i,
            map_type: read_u32_le(maps_bytes, st_value)?,
            key_size: read_u32_le(maps_bytes, st_value + 4)?,
            value_size: read_u32_le(maps_bytes, st_value + 8)?,
            max_entries: read_u32_le(maps_bytes, st_value + 12)?,
            map_flags: read_u32_le(maps_bytes, st_value + 16)?,
        });
    }
    maps.sort_by_key(|m| m.sym_index);

    let mut relocs = Vec::new();
    for sh in &shdrs {
        if sh.sh_type == SHT_REL && sh.sh_info as usize == prog_idx {
            let rbytes = sh_slice(elf, sh)?;
            let rents = if sh.sh_entsize >= 16 {
                sh.sh_entsize as usize
            } else {
                16
            };
            for i in 0..(rbytes.len() / rents) {
                let base = i * rents;
                let r_offset = read_u64_le(rbytes, base)?;
                let r_info = read_u64_le(rbytes, base + 8)?;
                relocs.push(BpfReloc {
                    offset: r_offset,
                    sym_index: (r_info >> 32) as u32,
                    rel_type: (r_info & 0xffff_ffff) as u32,
                });
            }
        }
    }

    Ok(ParsedBpfObject {
        prog_section,
        insns,
        maps,
        relocs,
        license,
    })
}

/// Sanitizes a BPF map name to at most 15 ASCII `[A-Za-z0-9_.]` characters plus NUL terminator.
pub fn sanitize_bpf_map_name(name: &str) -> [u8; BPF_OBJ_NAME_LEN] {
    let mut out = [0u8; BPF_OBJ_NAME_LEN];
    let mut idx = 0usize;
    for b in name.bytes() {
        if idx >= BPF_OBJ_NAME_LEN - 1 {
            break;
        }
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' {
            out[idx] = b;
            idx += 1;
        }
    }
    out
}

/// Builds the exact Linux 5.10 `union bpf_attr` payload for `BPF_MAP_CREATE` (64 bytes).
/// Offsets per `include/uapi/linux/bpf.h`:
///   0..4   map_type
///   4..8   key_size
///   8..12  value_size
///  12..16  max_entries
///  16..20  map_flags
///  20..24  inner_map_fd
///  24..28  numa_node
///  28..44  map_name[16]
///  44..48  map_ifindex
///  48..52  btf_fd
///  52..56  btf_key_type_id
///  56..60  btf_value_type_id
///  60..64  btf_vmlinux_value_type_id
pub fn build_bpf_map_create_attr(
    map: &BpfMapSpec,
    max_entries: u32,
) -> [u8; BPF_MAP_CREATE_ATTR_SIZE] {
    let mut attr = [0u8; BPF_MAP_CREATE_ATTR_SIZE];
    attr[0..4].copy_from_slice(&map.map_type.to_le_bytes());
    attr[4..8].copy_from_slice(&map.key_size.to_le_bytes());
    attr[8..12].copy_from_slice(&map.value_size.to_le_bytes());
    attr[12..16].copy_from_slice(&max_entries.to_le_bytes());
    attr[16..20].copy_from_slice(&map.map_flags.to_le_bytes());
    let name_buf = sanitize_bpf_map_name(&map.name);
    attr[28..44].copy_from_slice(&name_buf);
    attr
}

/// Patches a 64-bit `BPF_LD | BPF_DW | BPF_IMM` (`0x18`) map-FD relocation in-place.
pub fn patch_bpf_lddw_reloc(
    insns: &mut [u8],
    byte_offset: usize,
    map_fd: i32,
) -> Result<(), String> {
    if byte_offset + 16 > insns.len() {
        return Err(format!("BPF reloc offset {} out of bounds", byte_offset));
    }
    if insns[byte_offset] != 0x18 {
        return Err(format!(
            "Expected BPF_LD_IMM64 opcode 0x18 at offset {}, got 0x{:02x}",
            byte_offset, insns[byte_offset]
        ));
    }
    let dst_reg = insns[byte_offset + 1] & 0x0f;
    insns[byte_offset + 1] = (BPF_PSEUDO_MAP_FD << 4) | dst_reg;
    insns[byte_offset + 4..byte_offset + 8].copy_from_slice(&map_fd.to_le_bytes());
    Ok(())
}

/// Validates the `dropped_events` BPF array map layout (`BPF_MAP_TYPE_ARRAY=2`, 4B key, 8B u64 val, 1 entry).
pub fn validate_dropped_events_map_spec(map: &BpfMapSpec) -> Result<(), String> {
    const BPF_MAP_TYPE_ARRAY: u32 = 2;
    if map.map_type != BPF_MAP_TYPE_ARRAY
        || map.key_size != 4
        || map.value_size != 8
        || map.max_entries != 1
    {
        return Err(format!(
            "Invalid dropped_events layout (type={}, key={}, value={}, max_entries={}); expected ARRAY(2), 4, 8, 1",
            map.map_type, map.key_size, map.value_size, map.max_entries
        ));
    }
    Ok(())
}

/// Tracks cumulative ring-buffer drop counts from BPF without resetting the underlying counter.
#[derive(Debug, Clone, Default)]
pub struct DroppedEventsTracker {
    pub cumulative: u64,
    pub interval_delta: u64,
    pub batch_incomplete: bool,
}

impl DroppedEventsTracker {
    pub fn record_cumulative(&mut self, latest_cumulative: u64) -> (u64, u64, bool) {
        let delta = latest_cumulative.saturating_sub(self.cumulative);
        self.cumulative = latest_cumulative.max(self.cumulative);
        self.interval_delta = delta;
        self.batch_incomplete = delta > 0;
        (self.cumulative, self.interval_delta, self.batch_incomplete)
    }

    pub fn reset(&mut self) {
        self.cumulative = 0;
        self.interval_delta = 0;
        self.batch_incomplete = false;
    }
}

/// Builds a compact 32-byte `union bpf_attr` payload for `BPF_MAP_LOOKUP_ELEM` (`cmd=1`).
pub fn build_bpf_map_lookup_attr(map_fd: i32, key_ptr: u64, value_ptr: u64) -> [u8; 32] {
    let mut attr = [0u8; 32];
    attr[0..4].copy_from_slice(&(map_fd as u32).to_le_bytes());
    attr[8..16].copy_from_slice(&key_ptr.to_le_bytes());
    attr[16..24].copy_from_slice(&value_ptr.to_le_bytes());
    attr
}

/// Watchdog tracking whether an attached eBPF uprobe is emitting events during corroborated
/// active rendering (`SurfaceFlinger` truth-anchor prevents cold-launch/loading false positives).
#[derive(Debug, Clone, Default)]
pub struct EbpfWatchdog {
    active_since_ms: u64,
    last_event_ms: u64,
    corroborated_zero_since_ms: u64,
    pub events_seen: u64,
}

impl EbpfWatchdog {
    pub fn reset(&mut self) {
        self.active_since_ms = 0;
        self.last_event_ms = 0;
        self.corroborated_zero_since_ms = 0;
        self.events_seen = 0;
    }

    /// Resets the silence/corroboration grace clock (e.g. when a new subprocess PID like
    /// `:UnityKillsMe` spawns mid-launch) while preserving `events_seen`.
    pub fn reset_grace(&mut self, now_ms: u64) {
        self.active_since_ms = now_ms;
        self.corroborated_zero_since_ms = 0;
    }

    pub fn has_proven_events(&self) -> bool {
        self.events_seen > 0
    }

    pub fn is_quiet_since(&self, now_ms: u64, threshold_ms: u64) -> bool {
        let ref_ms = if self.last_event_ms > 0 {
            self.last_event_ms
        } else {
            self.active_since_ms
        };
        ref_ms > 0 && now_ms.saturating_sub(ref_ms) >= threshold_ms
    }

    pub fn record_game_active(&mut self, now_ms: u64) {
        if self.active_since_ms == 0 {
            self.active_since_ms = now_ms;
        }
    }

    pub fn record_events(&mut self, count: usize, now_ms: u64) {
        if count > 0 {
            self.events_seen = self.events_seen.saturating_add(count as u64);
            self.last_event_ms = now_ms;
            self.corroborated_zero_since_ms = 0;
        }
    }

    /// Returns `Some(reason)` only when SurfaceFlinger proves active rendering
    /// (`sf_observed_fps >= 15.0` or `sf_new_frames >= 8`) while eBPF delivered zero events
    /// continuously for `>= 2500 ms`. Idle/loading/splash gaps always reset the failure clock.
    pub fn check_corroborated_fallback(
        &mut self,
        now_ms: u64,
        sf_observed_fps: f64,
        sf_new_frames: usize,
    ) -> Option<&'static str> {
        if self.active_since_ms == 0 {
            return None;
        }
        let sf_active = sf_observed_fps >= EBPF_WATCHDOG_MIN_SF_FPS
            || sf_new_frames >= EBPF_WATCHDOG_MIN_SF_FRAMES;
        if !sf_active {
            self.corroborated_zero_since_ms = 0;
            return None;
        }
        if self.last_event_ms > 0 && self.last_event_ms >= now_ms {
            self.corroborated_zero_since_ms = 0;
            return None;
        }
        if self.corroborated_zero_since_ms == 0 {
            self.corroborated_zero_since_ms = now_ms;
            return None;
        }
        if now_ms.saturating_sub(self.corroborated_zero_since_ms) >= EBPF_WATCHDOG_TIMEOUT_MS {
            Some("ebpf_watchdog_zero_events_sf_active_2500ms")
        } else {
            None
        }
    }

    /// Legacy raw-timer fallback check (`>= 2500 ms` without events). Prefer
    /// `check_corroborated_fallback` for runtime cold-launch/loading immunity.
    pub fn check_fallback(&self, now_ms: u64) -> Option<&'static str> {
        if self.active_since_ms == 0 {
            return None;
        }
        let ref_ms = if self.last_event_ms > 0 {
            self.last_event_ms
        } else {
            self.active_since_ms
        };
        if now_ms.saturating_sub(ref_ms) >= EBPF_WATCHDOG_TIMEOUT_MS {
            Some("ebpf_watchdog_zero_events_sf_active_2500ms")
        } else {
            None
        }
    }
}

/// Runtime eBPF uprobe observer with multi-PID package filtering, all-CPU attachment,
/// secondary `Surface::queueBuffer` fallback, and graceful SurfaceFlinger degradation.
pub struct EbpfFrameObserver {
    pub active: bool,
    pub fallback_reason: Option<String>,
    pub fallback_was_watchdog: bool,
    pub resolved_symbol: Option<String>,
    pub resolved_offset: Option<u64>,
    pub attached_cpus: Vec<i32>,
    symbol_candidates: Vec<(String, u64)>,
    active_candidate_idx: usize,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    probe_object_path: Option<PathBuf>,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    libgui_path: PathBuf,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    little_topo: Option<CpuTopologyInfo>,
    active_pid_set: HashSet<u32>,
    target_pids: Arc<RwLock<HashSet<u32>>>,
    producer_tracker: Arc<Mutex<DominantProducerTracker>>,
    events_ns: Arc<Mutex<VecDeque<u64>>>,
    stop_flag: Arc<AtomicBool>,
    pub watchdog: EbpfWatchdog,
    pub dropped: DroppedEventsTracker,
    last_drained_ts_ns: Option<u64>,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    runtime: Option<LinuxEbpfHandle>,
}

impl Default for EbpfFrameObserver {
    fn default() -> Self {
        Self::inactive("not initialized")
    }
}

impl EbpfFrameObserver {
    pub fn inactive(reason: impl Into<String>) -> Self {
        Self {
            active: false,
            fallback_reason: Some(reason.into()),
            fallback_was_watchdog: false,
            resolved_symbol: None,
            resolved_offset: None,
            attached_cpus: Vec::new(),
            symbol_candidates: Vec::new(),
            active_candidate_idx: 0,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            probe_object_path: None,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            libgui_path: PathBuf::from("/system/lib64/libgui.so"),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            little_topo: None,
            active_pid_set: HashSet::new(),
            target_pids: Arc::new(RwLock::new(HashSet::new())),
            producer_tracker: Arc::new(Mutex::new(DominantProducerTracker::default())),
            events_ns: Arc::new(Mutex::new(VecDeque::with_capacity(256))),
            stop_flag: Arc::new(AtomicBool::new(false)),
            watchdog: EbpfWatchdog::default(),
            dropped: DroppedEventsTracker::default(),
            last_drained_ts_ns: None,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            runtime: None,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn try_attach(probe_object_path: &Path, little_topo: &CpuTopologyInfo) -> Self {
        let libgui_path = Path::new("/system/lib64/libgui.so");
        let libgui_bytes = match std::fs::read(libgui_path) {
            Ok(b) => b,
            Err(e) => return Self::inactive(format!("Failed reading libgui.so: {}", e)),
        };
        let candidates = match resolve_elf_symbol_candidates(&libgui_bytes) {
            Ok(c) => c,
            Err(e) => return Self::inactive(e),
        };
        let mut errors = Vec::new();
        for (idx, (sym, offset)) in candidates.iter().enumerate() {
            match LinuxEbpfHandle::attach_symbol(
                probe_object_path,
                libgui_path,
                sym,
                *offset,
                little_topo,
            ) {
                Ok((
                    handle,
                    attached_cpus,
                    target_pids,
                    producer_tracker,
                    events_ns,
                    stop_flag,
                    partial_warn,
                )) => {
                    if let Some(ref w) = partial_warn {
                        eprintln!("garnet-fasd ebpf warning: {}", w);
                    }
                    return Self {
                        active: true,
                        fallback_reason: partial_warn,
                        fallback_was_watchdog: false,
                        resolved_symbol: Some(sym.clone()),
                        resolved_offset: Some(*offset),
                        attached_cpus,
                        symbol_candidates: candidates,
                        active_candidate_idx: idx,
                        probe_object_path: Some(probe_object_path.to_path_buf()),
                        libgui_path: libgui_path.to_path_buf(),
                        little_topo: Some(little_topo.clone()),
                        active_pid_set: HashSet::new(),
                        target_pids,
                        producer_tracker,
                        events_ns,
                        stop_flag,
                        watchdog: EbpfWatchdog::default(),
                        dropped: DroppedEventsTracker::default(),
                        last_drained_ts_ns: None,
                        runtime: Some(handle),
                    };
                }
                Err(reason) => {
                    errors.push(format!("{}: {}", sym, reason));
                }
            }
        }
        Self::inactive(errors.join(" | "))
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub fn try_attach(_probe_object_path: &Path, _little_topo: &CpuTopologyInfo) -> Self {
        Self::inactive("eBPF uprobe loader unavailable on non-Linux host")
    }

    pub fn active_target_pids(&self) -> HashSet<u32> {
        self.active_pid_set.clone()
    }

    pub fn locked_producer_ptr(&self) -> Option<u64> {
        self.producer_tracker
            .lock()
            .ok()
            .and_then(|t| t.locked_producer())
    }

    pub fn has_fallback_symbol(&self) -> bool {
        self.active_candidate_idx + 1 < self.symbol_candidates.len()
    }

    /// Returns `true` when eBPF should be automatically re-armed on the next game session
    /// (only after a transient watchdog fallback, never after a permanent kernel/load error).
    pub fn should_rearm_next_session(&self, use_ebpf_cfg: bool) -> bool {
        use_ebpf_cfg && !self.active && self.fallback_was_watchdog
    }

    /// Updates `target_pid_map` and the userspace ringbuf filter with the full active package PID set.
    /// Enforces the BPF map capacity cap (`<= 32` PIDs), inserts newly spawned subprocess PIDs
    /// (resetting the watchdog grace clock while keeping `events_seen`), deletes exited PIDs,
    /// and clears all entries when empty.
    pub fn set_target_pids_at(&mut self, pids: HashSet<u32>, now_ms: u64) -> (Vec<u32>, Vec<u32>) {
        let mut sorted: Vec<u32> = pids.into_iter().filter(|&p| p > 0).collect();
        sorted.sort_unstable();
        if sorted.len() > 32 {
            sorted.truncate(32);
        }
        let next: HashSet<u32> = sorted.into_iter().collect();
        let (to_insert, to_delete) = diff_pid_sets(&self.active_pid_set, &next);
        if to_insert.is_empty() && to_delete.is_empty() {
            return (to_insert, to_delete);
        }
        let was_empty = self.active_pid_set.is_empty();
        self.active_pid_set = next.clone();
        if let Ok(mut guard) = self.target_pids.write() {
            *guard = next;
        }
        if was_empty || self.active_pid_set.is_empty() {
            self.watchdog.reset();
            if let Ok(mut t) = self.producer_tracker.lock() {
                t.reset();
            }
            if let Ok(mut q) = self.events_ns.lock() {
                q.clear();
            }
        } else if !to_insert.is_empty() {
            self.watchdog.reset_grace(now_ms);
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(ref rt) = self.runtime {
            let errs = rt.update_target_pid_map_diff(&to_insert, &to_delete);
            for e in errs {
                eprintln!("garnet-fasd ebpf map update error: {}", e);
            }
        }
        (to_insert, to_delete)
    }

    pub fn set_target_pids(&mut self, pids: HashSet<u32>) -> (Vec<u32>, Vec<u32>) {
        self.set_target_pids_at(pids, crate::monotonic_ms())
    }

    pub fn set_target_pid(&mut self, pid: u32) {
        let mut set = HashSet::new();
        if pid > 0 {
            set.insert(pid);
        }
        let _ = self.set_target_pids(set);
    }

    /// Attempts to switch to the next ELF symbol candidate (e.g. `Surface::queueBuffer`)
    /// while preserving the active tracked package PID set.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub fn try_fallback_symbol(&mut self) -> Result<Option<(String, u64)>, String> {
        if self.active_candidate_idx + 1 >= self.symbol_candidates.len() {
            return Ok(None);
        }
        let Some(ref obj_path) = self.probe_object_path.clone() else {
            return Ok(None);
        };
        let Some(ref topo) = self.little_topo.clone() else {
            return Ok(None);
        };
        let next_idx = self.active_candidate_idx + 1;
        let (next_sym, next_offset) = self.symbol_candidates[next_idx].clone();
        let preserved_pids = self.active_pid_set.clone();

        // Tear down prior uprobe cleanly before attaching secondary symbol.
        self.stop_flag.store(true, Ordering::Release);
        self.runtime = None;

        match LinuxEbpfHandle::attach_symbol(
            obj_path,
            &self.libgui_path,
            &next_sym,
            next_offset,
            topo,
        ) {
            Ok((
                handle,
                attached_cpus,
                target_pids,
                producer_tracker,
                events_ns,
                stop_flag,
                partial_warn,
            )) => {
                let to_insert: Vec<u32> = {
                    let mut v: Vec<u32> = preserved_pids.iter().copied().collect();
                    v.sort_unstable();
                    v.truncate(32);
                    v
                };
                if let Ok(mut guard) = target_pids.write() {
                    *guard = to_insert.iter().copied().collect();
                }
                let map_errs = handle.update_target_pid_map_diff(&to_insert, &[]);
                for e in map_errs {
                    eprintln!("garnet-fasd ebpf fallback map update error: {}", e);
                }
                self.active = true;
                self.fallback_reason = partial_warn;
                self.resolved_symbol = Some(next_sym.clone());
                self.resolved_offset = Some(next_offset);
                self.attached_cpus = attached_cpus;
                self.active_candidate_idx = next_idx;
                self.target_pids = target_pids;
                self.producer_tracker = producer_tracker;
                self.events_ns = events_ns;
                self.stop_flag = stop_flag;
                self.watchdog.reset();
                self.runtime = Some(handle);
                Ok(Some((next_sym, next_offset)))
            }
            Err(e) => {
                self.active = false;
                self.fallback_was_watchdog = true;
                self.active_pid_set.clear();
                if let Ok(mut guard) = self.target_pids.write() {
                    guard.clear();
                }
                if let Ok(mut t) = self.producer_tracker.lock() {
                    t.reset();
                }
                self.fallback_reason = Some(e.clone());
                Err(e)
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub fn try_fallback_symbol(&mut self) -> Result<Option<(String, u64)>, String> {
        Ok(None)
    }

    /// Reads the cumulative `dropped_events` BPF array map counter and updates per-interval delta.
    /// Never resets the kernel counter.
    pub fn poll_dropped_events(&mut self) -> (u64, u64, bool) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(ref rt) = self.runtime {
            if let Some(cum) = rt.read_dropped_events() {
                return self.dropped.record_cumulative(cum);
            }
        }
        self.dropped.interval_delta = 0;
        self.dropped.batch_incomplete = false;
        (self.dropped.cumulative, 0, false)
    }

    /// Drains timestamps received from the ringbuf and converts them to raw inter-frame intervals (ms),
    /// including the cross-batch interval from the previous drained timestamp without pre-filtering
    /// gaps above `idle_gap_threshold_ms`.
    pub fn drain_timestamps_and_raw_intervals(&mut self) -> (Vec<u64>, Vec<f64>) {
        if !self.active {
            return (Vec::new(), Vec::new());
        }
        let drained: Vec<u64> = match self.events_ns.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        let mut intervals = Vec::with_capacity(drained.len());
        let mut prev = self.last_drained_ts_ns;
        for &ts in &drained {
            if let Some(p) = prev {
                if ts > p {
                    let dt_ms = (ts - p) as f64 / 1_000_000.0;
                    if dt_ms > 0.1 {
                        intervals.push(dt_ms);
                    }
                }
            }
            if ts > 0 {
                prev = Some(ts);
            }
        }
        self.last_drained_ts_ns = prev;
        (drained, intervals)
    }

    /// Drains timestamps received from the ringbuf and converts them to inter-frame intervals (ms).
    pub fn drain_timestamps_and_intervals(
        &mut self,
        idle_gap_threshold_ms: f64,
        now_ms: u64,
    ) -> (Vec<u64>, Vec<f64>) {
        let (drained, raw) = self.drain_timestamps_and_raw_intervals();
        if !drained.is_empty() {
            self.watchdog.record_events(drained.len(), now_ms);
        }
        let intervals = raw
            .into_iter()
            .filter(|&dt_ms| dt_ms > 0.1 && dt_ms <= idle_gap_threshold_ms)
            .collect();
        (drained, intervals)
    }

    pub fn deactivate_for_watchdog(&mut self, reason: impl Into<String>) {
        self.deactivate_inner(reason, true);
    }

    pub fn deactivate(&mut self, reason: impl Into<String>) {
        self.deactivate_inner(reason, false);
    }

    fn deactivate_inner(&mut self, reason: impl Into<String>, is_watchdog: bool) {
        self.stop_flag.store(true, Ordering::Release);
        self.active = false;
        self.fallback_reason = Some(reason.into());
        self.fallback_was_watchdog = is_watchdog;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(ref rt) = self.runtime {
            let all_pids: Vec<u32> = self.active_pid_set.iter().copied().collect();
            rt.update_target_pid_map_diff(&[], &all_pids);
        }
        self.active_pid_set.clear();
        if let Ok(mut guard) = self.target_pids.write() {
            guard.clear();
        }
        if let Ok(mut t) = self.producer_tracker.lock() {
            t.reset();
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            self.runtime = None;
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
struct LinuxEbpfHandle {
    prog_fd: i32,
    pid_map_fd: i32,
    ringbuf_fd: i32,
    dropped_events_fd: i32,
    perf_fds: Vec<i32>,
    cons_ptr: *mut u8,
    cons_len: usize,
    data_ptr: *mut u8,
    data_len: usize,
    stop_flag: Arc<AtomicBool>,
    consumer_thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe impl Send for LinuxEbpfHandle {}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl LinuxEbpfHandle {
    fn sys_bpf(cmd: u32, attr: *mut u8, size: u32) -> i64 {
        #[cfg(target_arch = "aarch64")]
        const SYS_BPF: i64 = 280;
        #[cfg(not(target_arch = "aarch64"))]
        const SYS_BPF: i64 = 321;
        extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }
        unsafe { syscall(SYS_BPF, cmd as i64, attr, size as i64) }
    }

    fn sys_perf_event_open(attr: *const u8, pid: i32, cpu: i32, group_fd: i32, flags: u64) -> i32 {
        #[cfg(target_arch = "aarch64")]
        const SYS_PERF_EVENT_OPEN: i64 = 241;
        #[cfg(not(target_arch = "aarch64"))]
        const SYS_PERF_EVENT_OPEN: i64 = 298;
        extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }
        unsafe {
            syscall(
                SYS_PERF_EVENT_OPEN,
                attr,
                pid as i64,
                cpu as i64,
                group_fd as i64,
                flags,
            ) as i32
        }
    }

    fn read_dropped_events(&self) -> Option<u64> {
        if self.dropped_events_fd < 0 {
            return None;
        }
        const BPF_MAP_LOOKUP_ELEM: u32 = 1;
        let key: u32 = 0;
        let mut value: u64 = 0;
        let mut attr = build_bpf_map_lookup_attr(
            self.dropped_events_fd,
            &key as *const u32 as u64,
            &mut value as *mut u64 as u64,
        );
        let rc = Self::sys_bpf(BPF_MAP_LOOKUP_ELEM, attr.as_mut_ptr(), attr.len() as u32);
        if rc == 0 {
            Some(value)
        } else {
            None
        }
    }

    fn update_target_pid_map_diff(&self, to_insert: &[u32], to_delete: &[u32]) -> Vec<String> {
        let mut errs = Vec::new();
        if self.pid_map_fd < 0 {
            return errs;
        }
        const BPF_MAP_UPDATE_ELEM: u32 = 2;
        const BPF_MAP_DELETE_ELEM: u32 = 3;
        let val: u32 = 1;
        for &pid in to_delete {
            if pid == 0 {
                continue;
            }
            let key: u32 = pid;
            let mut attr = [0u8; 32];
            attr[0..4].copy_from_slice(&(self.pid_map_fd as u32).to_le_bytes());
            attr[8..16].copy_from_slice(&(&key as *const u32 as u64).to_le_bytes());
            let rc = Self::sys_bpf(BPF_MAP_DELETE_ELEM, attr.as_mut_ptr(), attr.len() as u32);
            if rc < 0 {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
                if errno != 2 {
                    // Ignore ENOENT when deleting already-absent PID
                    errs.push(format!("BPF_MAP_DELETE_ELEM pid={} errno={}", pid, errno));
                }
            }
        }
        for &pid in to_insert {
            if pid == 0 {
                continue;
            }
            let key: u32 = pid;
            let mut attr = [0u8; 32];
            attr[0..4].copy_from_slice(&(self.pid_map_fd as u32).to_le_bytes());
            attr[8..16].copy_from_slice(&(&key as *const u32 as u64).to_le_bytes());
            attr[16..24].copy_from_slice(&(&val as *const u32 as u64).to_le_bytes());
            let rc = Self::sys_bpf(BPF_MAP_UPDATE_ELEM, attr.as_mut_ptr(), attr.len() as u32);
            if rc < 0 {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
                errs.push(format!("BPF_MAP_UPDATE_ELEM pid={} errno={}", pid, errno));
            }
        }
        errs
    }

    #[allow(clippy::type_complexity)]
    fn attach_symbol(
        probe_obj_path: &Path,
        libgui_path: &Path,
        _sym_name: &str,
        file_offset: u64,
        little_topo: &CpuTopologyInfo,
    ) -> Result<
        (
            Self,
            Vec<i32>,
            Arc<RwLock<HashSet<u32>>>,
            Arc<Mutex<DominantProducerTracker>>,
            Arc<Mutex<VecDeque<u64>>>,
            Arc<AtomicBool>,
            Option<String>,
        ),
        String,
    > {
        use std::ffi::CString;
        use std::fs;
        use std::ptr;

        extern "C" {
            fn close(fd: i32) -> i32;
            fn ioctl(fd: i32, request: u64, ...) -> i32;
            fn mmap(
                addr: *mut std::ffi::c_void,
                length: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                offset: i64,
            ) -> *mut std::ffi::c_void;
            fn munmap(addr: *mut std::ffi::c_void, length: usize) -> i32;
            fn sysconf(name: i32) -> i64;
        }

        const BPF_MAP_CREATE: u32 = 0;
        const BPF_PROG_LOAD: u32 = 5;
        const BPF_PROG_TYPE_KPROBE: u32 = 2;
        const PERF_FLAG_FD_CLOEXEC: u64 = 1 << 3;
        const PERF_EVENT_IOC_ENABLE: u64 = 0x2400;
        const PERF_EVENT_IOC_SET_BPF: u64 = 0x4004_2408;
        const PROT_READ: i32 = 1;
        const PROT_WRITE: i32 = 2;
        const MAP_SHARED: i32 = 1;
        const _SC_PAGESIZE: i32 = if cfg!(target_os = "android") { 39 } else { 30 };

        let libgui_c = CString::new(libgui_path.to_string_lossy().as_bytes())
            .map_err(|e| format!("Invalid libgui path: {}", e))?;

        let obj_bytes =
            fs::read(probe_obj_path).map_err(|e| format!("Failed reading BPF object: {}", e))?;
        let mut obj = parse_bpf_object(&obj_bytes)?;

        let uprobe_type: u32 = fs::read_to_string("/sys/bus/event_source/devices/uprobe/type")
            .map_err(|e| format!("uprobe PMU type unavailable: {}", e))?
            .trim()
            .parse()
            .map_err(|e| format!("Invalid uprobe PMU type: {}", e))?;

        let page_size = unsafe { sysconf(_SC_PAGESIZE) }.max(4096) as usize;
        let mut created_fds: Vec<(usize, i32, String, u32)> = Vec::new();
        let mut pid_map_fd: i32 = -1;
        let mut ringbuf_fd: i32 = -1;
        let mut dropped_events_fd: i32 = -1;
        let mut ringbuf_size: usize = 16_384;

        for map in &obj.maps {
            let max_entries = if map.map_type == BPF_MAP_TYPE_RINGBUF {
                let raw = map.max_entries.max(page_size as u32) as usize;
                let aligned = raw.next_power_of_two().max(page_size);
                ringbuf_size = aligned;
                aligned as u32
            } else {
                map.max_entries
            };
            let mut attr = build_bpf_map_create_attr(map, max_entries);
            let sanitized_name = read_cstr(&attr[28..44], 0);

            let fd = Self::sys_bpf(BPF_MAP_CREATE, attr.as_mut_ptr(), attr.len() as u32) as i32;
            if fd < 0 {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
                for &(_, old_fd, _, _) in &created_fds {
                    unsafe { close(old_fd) };
                }
                return Err(format!(
                    "BPF_MAP_CREATE failed for {} (errno={}, map_type={}, key_size={}, value_size={}, max_entries={}, map_flags={}, map_name=\"{}\", attr_size={})",
                    map.name,
                    errno,
                    map.map_type,
                    map.key_size,
                    map.value_size,
                    max_entries,
                    map.map_flags,
                    sanitized_name,
                    attr.len()
                ));
            }
            if map.map_type == BPF_MAP_TYPE_RINGBUF {
                ringbuf_fd = fd;
            } else if map.name.contains("target_pid") {
                if map.map_type != 1 || map.key_size != 4 || map.value_size != 4 {
                    unsafe { close(fd) };
                    for &(_, old_fd, _, _) in &created_fds {
                        unsafe { close(old_fd) };
                    }
                    return Err(format!(
                        "Invalid target_pid_map layout (type={}, key={}, value={}); expected HASH(1), 4, 4",
                        map.map_type, map.key_size, map.value_size
                    ));
                }
                pid_map_fd = fd;
            } else if map.name.contains("dropped_events") {
                if let Err(e) = validate_dropped_events_map_spec(map) {
                    unsafe { close(fd) };
                    for &(_, old_fd, _, _) in &created_fds {
                        unsafe { close(old_fd) };
                    }
                    return Err(e);
                }
                dropped_events_fd = fd;
            }
            created_fds.push((map.sym_index, fd, map.name.clone(), max_entries));
        }

        if ringbuf_fd < 0 || pid_map_fd < 0 {
            for &(_, old_fd, _, _) in &created_fds {
                unsafe { close(old_fd) };
            }
            return Err(format!(
                "BPF object missing required maps (ringbuf_fd={}, pid_map_fd={})",
                ringbuf_fd, pid_map_fd
            ));
        }

        for rel in &obj.relocs {
            if let Some(&(_, fd, _, _)) = created_fds
                .iter()
                .find(|(sym_idx, _, _, _)| *sym_idx == rel.sym_index as usize)
            {
                if let Err(e) = patch_bpf_lddw_reloc(&mut obj.insns, rel.offset as usize, fd) {
                    for &(_, old_fd, _, _) in &created_fds {
                        unsafe { close(old_fd) };
                    }
                    return Err(e);
                }
            }
        }

        let license_c =
            CString::new(obj.license.as_str()).unwrap_or_else(|_| CString::new("GPL").unwrap());
        let mut log_buf = vec![0u8; 8192];
        let mut prog_attr = [0u8; 128];
        let insn_cnt = (obj.insns.len() / 8) as u32;
        prog_attr[0..4].copy_from_slice(&BPF_PROG_TYPE_KPROBE.to_le_bytes());
        prog_attr[4..8].copy_from_slice(&insn_cnt.to_le_bytes());
        prog_attr[8..16].copy_from_slice(&(obj.insns.as_ptr() as u64).to_le_bytes());
        prog_attr[16..24].copy_from_slice(&(license_c.as_ptr() as u64).to_le_bytes());
        prog_attr[24..28].copy_from_slice(&1u32.to_le_bytes()); // log_level=1
        prog_attr[28..32].copy_from_slice(&(log_buf.len() as u32).to_le_bytes());
        prog_attr[32..40].copy_from_slice(&(log_buf.as_mut_ptr() as u64).to_le_bytes());

        let prog_fd = Self::sys_bpf(
            BPF_PROG_LOAD,
            prog_attr.as_mut_ptr(),
            prog_attr.len() as u32,
        ) as i32;
        if prog_fd < 0 {
            let log_str = read_cstr(&log_buf, 0);
            for &(_, old_fd, _, _) in &created_fds {
                unsafe { close(old_fd) };
            }
            return Err(format!(
                "BPF_PROG_LOAD failed (errno={}): {}",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
                log_str.lines().take(3).collect::<Vec<_>>().join(" | ")
            ));
        }

        let mut pe_attr = [0u8; 128];
        let pe_attr_len = pe_attr.len() as u32;
        pe_attr[0..4].copy_from_slice(&uprobe_type.to_le_bytes());
        pe_attr[4..8].copy_from_slice(&pe_attr_len.to_le_bytes());
        // config1 (offset 56) = uprobe_path pointer, config2 (offset 64) = probe_offset
        pe_attr[56..64].copy_from_slice(&(libgui_c.as_ptr() as u64).to_le_bytes());
        pe_attr[64..72].copy_from_slice(&file_offset.to_le_bytes());

        let online_raw = fs::read_to_string("/sys/devices/system/cpu/online")
            .unwrap_or_else(|_| "0".to_string());
        let online_cpus = parse_online_cpus_list(&online_raw);
        // Attach ONE perf_event_open(type=uprobe, pid=-1, cpu=target_cpu) FD so Linux 5.10
        // registers a single global local_trace_uprobe consumer instead of N duplicate traps.
        let target_cpu = select_single_uprobe_cpu(&online_cpus);
        let pfd =
            Self::sys_perf_event_open(pe_attr.as_ptr(), -1, target_cpu, -1, PERF_FLAG_FD_CLOEXEC);
        if pfd < 0 {
            let last_errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
            unsafe { close(prog_fd) };
            for &(_, old_fd, _, _) in &created_fds {
                unsafe { close(old_fd) };
            }
            return Err(format!(
                "perf_event_open(uprobe) failed on cpu={} (errno={})",
                target_cpu, last_errno
            ));
        }
        let perf_fds = vec![pfd];
        let attached_cpus = vec![target_cpu];
        let partial_warn: Option<String> = None;

        for &fd in &perf_fds {
            if unsafe { ioctl(fd, PERF_EVENT_IOC_SET_BPF, prog_fd as i64) } < 0
                || unsafe { ioctl(fd, PERF_EVENT_IOC_ENABLE, 0i64) } < 0
            {
                for &open_fd in &perf_fds {
                    unsafe { close(open_fd) };
                }
                unsafe { close(prog_fd) };
                for &(_, old_fd, _, _) in &created_fds {
                    unsafe { close(old_fd) };
                }
                return Err("ioctl(PERF_EVENT_IOC_SET_BPF/ENABLE) failed".to_string());
            }
        }

        let cons_len = page_size;
        let data_len = page_size + 2 * ringbuf_size;
        let cons_raw = unsafe {
            mmap(
                ptr::null_mut(),
                cons_len,
                PROT_READ | PROT_WRITE,
                MAP_SHARED,
                ringbuf_fd,
                0,
            )
        };
        let data_raw = unsafe {
            mmap(
                ptr::null_mut(),
                data_len,
                PROT_READ,
                MAP_SHARED,
                ringbuf_fd,
                page_size as i64,
            )
        };
        if cons_raw == (-1isize as *mut std::ffi::c_void)
            || data_raw == (-1isize as *mut std::ffi::c_void)
        {
            if cons_raw != (-1isize as *mut std::ffi::c_void) {
                unsafe { munmap(cons_raw, cons_len) };
            }
            if data_raw != (-1isize as *mut std::ffi::c_void) {
                unsafe { munmap(data_raw, data_len) };
            }
            for &open_fd in &perf_fds {
                unsafe { close(open_fd) };
            }
            unsafe { close(prog_fd) };
            for &(_, old_fd, _, _) in &created_fds {
                unsafe { close(old_fd) };
            }
            return Err("ringbuf mmap failed".to_string());
        }

        let target_pids = Arc::new(RwLock::new(HashSet::new()));
        let producer_tracker = Arc::new(Mutex::new(DominantProducerTracker::default()));
        let events_ns = Arc::new(Mutex::new(VecDeque::with_capacity(256)));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let t_pids = Arc::clone(&target_pids);
        let t_producer = Arc::clone(&producer_tracker);
        let t_events = Arc::clone(&events_ns);
        let t_stop = Arc::clone(&stop_flag);
        let cons_addr = cons_raw as usize;
        let data_addr = data_raw as usize;
        let mask = ringbuf_size - 1;
        let topo_clone = little_topo.clone();

        let consumer_thread = std::thread::Builder::new()
            .name("gfas-ebpf".to_string())
            .spawn(move || {
                use std::sync::atomic::{AtomicU32, AtomicU64, Ordering as AtomOrd};
                #[repr(C)]
                struct PollFd {
                    fd: i32,
                    events: i16,
                    revents: i16,
                }
                extern "C" {
                    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
                }
                const POLLIN: i16 = 0x0001;

                let _ = crate::cpu::core_ctl::apply_daemon_little_affinity(&topo_clone);
                let cons_pos = unsafe { &*(cons_addr as *const AtomicU64) };
                let prod_pos = unsafe { &*(data_addr as *const AtomicU64) };
                let ring_data = (data_addr + page_size) as *const u8;

                while !t_stop.load(AtomOrd::Acquire) {
                    let mut cons = cons_pos.load(AtomOrd::Relaxed);
                    let prod = prod_pos.load(AtomOrd::Acquire);
                    let mut drained_any = false;
                    while cons < prod {
                        drained_any = true;
                        let off = (cons as usize) & mask;
                        let hdr_ptr = unsafe { ring_data.add(off) as *const AtomicU32 };
                        let len = unsafe { (*hdr_ptr).load(AtomOrd::Acquire) };
                        if (len & BPF_RINGBUF_BUSY_BIT) != 0 {
                            break;
                        }
                        let payload_len = len & 0x3fff_ffff;
                        let step = ((payload_len as usize + 8) + 7) & !7;
                        if (len & BPF_RINGBUF_DISCARD_BIT) == 0
                            && payload_len as usize >= std::mem::size_of::<FrameSubmitEvent>()
                        {
                            let mut ev = FrameSubmitEvent::default();
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    ring_data.add(off + 8),
                                    &mut ev as *mut FrameSubmitEvent as *mut u8,
                                    std::mem::size_of::<FrameSubmitEvent>(),
                                );
                            }
                            if let Ok(active_set) = t_pids.read() {
                                if let Ok(mut pt) = t_producer.lock() {
                                    if let Ok(mut q) = t_events.lock() {
                                        ingest_ringbuf_event_with_producer(
                                            &active_set,
                                            &mut pt,
                                            &mut q,
                                            &ev,
                                            EBPF_MIN_FRAME_GAP_NS,
                                        );
                                    }
                                }
                            }
                        }
                        cons = cons.wrapping_add(step as u64);
                        cons_pos.store(cons, AtomOrd::Release);
                    }
                    if !drained_any {
                        // Event-driven epoll/poll wait on ringbuf_fd (50ms max for responsive stop)
                        // instead of spinning on an 8ms sleep timer.
                        let mut pfd = PollFd {
                            fd: ringbuf_fd,
                            events: POLLIN,
                            revents: 0,
                        };
                        let rc = unsafe { poll(&mut pfd as *mut PollFd, 1, 50) };
                        if rc < 0 {
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                    }
                }
            })
            .ok();

        let _ = created_fds;
        let caller_stop_flag = Arc::clone(&stop_flag);
        Ok((
            Self {
                prog_fd,
                pid_map_fd,
                ringbuf_fd,
                dropped_events_fd,
                perf_fds,
                cons_ptr: cons_raw as *mut u8,
                cons_len,
                data_ptr: data_raw as *mut u8,
                data_len,
                stop_flag,
                consumer_thread,
            },
            attached_cpus,
            target_pids,
            producer_tracker,
            events_ns,
            caller_stop_flag,
            partial_warn,
        ))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Drop for LinuxEbpfHandle {
    fn drop(&mut self) {
        extern "C" {
            fn close(fd: i32) -> i32;
            fn ioctl(fd: i32, request: u64, ...) -> i32;
            fn munmap(addr: *mut std::ffi::c_void, length: usize) -> i32;
        }
        const PERF_EVENT_IOC_DISABLE: u64 = 0x2401;
        self.stop_flag.store(true, Ordering::Release);
        if let Some(th) = self.consumer_thread.take() {
            let _ = th.join();
        }
        for &fd in &self.perf_fds {
            unsafe {
                ioctl(fd, PERF_EVENT_IOC_DISABLE, 0i64);
                close(fd);
            }
        }
        if !self.cons_ptr.is_null() {
            unsafe { munmap(self.cons_ptr as *mut std::ffi::c_void, self.cons_len) };
        }
        if !self.data_ptr.is_null() {
            unsafe { munmap(self.data_ptr as *mut std::ffi::c_void, self.data_len) };
        }
        if self.prog_fd >= 0 {
            unsafe { close(self.prog_fd) };
        }
        if self.pid_map_fd >= 0 {
            unsafe { close(self.pid_map_fd) };
        }
        if self.ringbuf_fd >= 0 {
            unsafe { close(self.ringbuf_fd) };
        }
        if self.dropped_events_fd >= 0 {
            unsafe { close(self.dropped_events_fd) };
        }
    }
}
