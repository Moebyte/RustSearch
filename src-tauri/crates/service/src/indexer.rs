use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use pinyin::ToPinyin;
use rayon::prelude::*;
use rustsearch_protocol::{FileHit, ServiceStatus, VolumeStat};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_HANDLE_EOF, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
    READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0, USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE,
    USN_REASON_RENAME_NEW_NAME, USN_RECORD_V2,
};

const DRIVE_FIXED: u32 = 3;
const FRN_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
const ROOT_FRN: u64 = 5;

struct FileNode {
    frn: u64,
    parent_frn: u64,
    name: Box<str>,
    name_lower: Box<str>,
    pinyin_initials: Box<str>,
    char_mask: u64,
    is_dir: bool,
    deleted: bool,
}

struct VolumeIndex {
    drive: char,
    journal_id: u64,
    next_usn: i64,
    entries: Vec<FileNode>,
    frn_to_idx: HashMap<u64, u32>,
}

#[derive(Default)]
struct StoreInner {
    volumes: Vec<VolumeIndex>,
    ready: bool,
    scanning: bool,
    last_scan_ms: u64,
}

pub struct MftEngine {
    inner: Arc<RwLock<StoreInner>>,
    stop_flag: Arc<AtomicBool>,
}

struct ParsedQuery {
    folders_only: bool,
    files_only: bool,
    ext_filter: Option<String>, // e.g. ".pdf"
    primary_token: String,
    primary_mask: u64,
    extra_tokens: Vec<String>,
}

fn parse_query(raw: &str) -> Option<ParsedQuery> {
    let mut folders_only = false;
    let mut files_only = false;
    let mut ext_filter: Option<String> = None;
    let mut tokens: Vec<String> = Vec::new();

    for part in raw.split_whitespace() {
        let lower = part.to_lowercase();
        if lower == "f:" || lower == "folder:" || lower == "dir:" {
            folders_only = true;
            continue;
        }
        if let Some(rest) = lower
            .strip_prefix("f:")
            .or_else(|| lower.strip_prefix("folder:"))
            .or_else(|| lower.strip_prefix("dir:"))
        {
            folders_only = true;
            if !rest.is_empty() {
                tokens.push(rest.to_string());
            }
            continue;
        }
        if lower == "file:" {
            files_only = true;
            continue;
        }
        if let Some(rest) = lower.strip_prefix("file:") {
            files_only = true;
            if !rest.is_empty() {
                tokens.push(rest.to_string());
            }
            continue;
        }
        if let Some(ext) = lower
            .strip_prefix("ext:")
            .or_else(|| lower.strip_prefix("*."))
        {
            let clean = ext.trim_start_matches('.');
            if !clean.is_empty() {
                ext_filter = Some(format!(".{clean}"));
                files_only = true;
            }
            continue;
        }
        tokens.push(lower);
    }

    if tokens.is_empty() && ext_filter.is_none() {
        return None;
    }

    // 选最长的 token 作为文件名主过滤词，其余 token 可匹配文件名或父路径（Listary 经典路径分词搜）
    let primary_token = if tokens.is_empty() {
        ext_filter.clone().unwrap_or_default()
    } else {
        let mut best_idx = 0;
        for (i, t) in tokens.iter().enumerate() {
            if t.len() > tokens[best_idx].len() {
                best_idx = i;
            }
        }
        tokens.remove(best_idx)
    };

    let primary_mask = compute_char_mask(&primary_token);

    Some(ParsedQuery {
        folders_only,
        files_only,
        ext_filter,
        primary_token,
        primary_mask,
        extra_tokens: tokens,
    })
}

impl MftEngine {
    pub fn new(stop_flag: Arc<AtomicBool>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(StoreInner::default())),
            stop_flag,
        }
    }

    pub fn start_background(&self) {
        let inner = Arc::clone(&self.inner);
        let stop = Arc::clone(&self.stop_flag);
        thread::spawn(move || {
            Self::run_full_scan(&inner);
            Self::run_usn_watcher(&inner, &stop);
        });
    }

    pub fn trigger_reindex(&self) {
        let inner = Arc::clone(&self.inner);
        thread::spawn(move || {
            Self::run_full_scan(&inner);
        });
    }

    pub fn scan_sync(&self) -> ServiceStatus {
        Self::run_full_scan(&self.inner);
        self.status()
    }

    pub fn status(&self) -> ServiceStatus {
        let st = self.inner.read();
        let volumes: Vec<VolumeStat> = st
            .volumes
            .iter()
            .map(|v| VolumeStat {
                drive: format!("{}:\\", v.drive),
                count: v.entries.iter().filter(|e| !e.deleted).count(),
                usn_active: v.journal_id != 0,
            })
            .collect();
        let total_entries = volumes.iter().map(|v| v.count).sum();
        ServiceStatus {
            ready: st.ready,
            scanning: st.scanning,
            total_entries,
            volumes,
            last_scan_ms: st.last_scan_ms,
        }
    }

    /// Rayon 并行 + 64-bit 字符位掩码预过滤 + Listary 风格多词路径联合过滤 (`f:` / `ext:` / `*.pdf` / 多关键词)。
    pub fn search(&self, query: &str, limit: usize, exclude_patterns: &[String]) -> Vec<FileHit> {
        let Some(pq) = parse_query(query.trim()) else {
            return Vec::new();
        };

        let limit = limit.clamp(1, 100);
        // 有多关键词时放大候选池，避免路径过滤后结果不足
        let pool_cap = if pq.extra_tokens.is_empty() {
            (limit * 6).max(100)
        } else {
            (limit * 25).max(400)
        };
        let excludes_lower: Vec<String> = exclude_patterns
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let st = self.inner.read();
        if st.volumes.is_empty() {
            return Vec::new();
        }

        let q_str: &str = &pq.primary_token;
        let q_mask = pq.primary_mask;
        let folders_only = pq.folders_only;
        let files_only = pq.files_only;
        let ext_ref = pq.ext_filter.as_deref();

        let mut candidates: Vec<(i32, usize, usize)> = st
            .volumes
            .par_iter()
            .enumerate()
            .flat_map(|(vol_idx, vol)| {
                vol.entries
                    .par_chunks(32_768)
                    .enumerate()
                    .flat_map_iter(move |(chunk_idx, chunk)| {
                        let base_offset = chunk_idx * 32_768;
                        let mut local = Vec::with_capacity(32);
                        for (i, node) in chunk.iter().enumerate() {
                            if node.deleted {
                                continue;
                            }
                            if folders_only && !node.is_dir {
                                continue;
                            }
                            if files_only && node.is_dir {
                                continue;
                            }
                            if let Some(ext) = ext_ref {
                                if !node.name_lower.ends_with(ext) {
                                    continue;
                                }
                            }
                            if (node.char_mask & q_mask) != q_mask {
                                continue;
                            }
                            if let Some(sc) = score_match(
                                q_str,
                                &node.name_lower,
                                &node.pinyin_initials,
                                node.is_dir,
                            ) {
                                local.push((sc, vol_idx, base_offset + i));
                            }
                        }
                        if local.len() > pool_cap {
                            local.sort_unstable_by(|a, b| b.0.cmp(&a.0));
                            local.truncate(pool_cap);
                        }
                        local.into_iter()
                    })
            })
            .collect();

        if candidates.len() > pool_cap {
            candidates.select_nth_unstable_by(pool_cap, |a, b| b.0.cmp(&a.0));
            candidates.truncate(pool_cap);
        }
        candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0));

        let mut seen = HashSet::with_capacity(limit * 2);
        let mut hits = Vec::with_capacity(limit * 2);

        for (base_sc, vol_idx, ent_idx) in candidates {
            let vol = &st.volumes[vol_idx];
            let node = &vol.entries[ent_idx];
            let Some(full_path) = vol.resolve_path(node.frn) else {
                continue;
            };
            let path_str = full_path.to_string_lossy().into_owned();
            let path_lower = path_str.to_lowercase();

            if excludes_lower.iter().any(|ex| path_lower.contains(ex)) {
                continue;
            }
            // 多关键词 AND 校验：每个附加词必须命中完整路径或文件名拼音
            if !pq.extra_tokens.is_empty() {
                let all_match = pq.extra_tokens.iter().all(|tok| {
                    path_lower.contains(tok)
                        || (!node.pinyin_initials.is_empty() && node.pinyin_initials.contains(tok))
                });
                if !all_match {
                    continue;
                }
            }

            if !seen.insert(path_lower.clone()) {
                continue;
            }

            let parent = full_path
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();

            let adjusted = base_sc + path_quality_bonus(&path_lower, node.is_dir);
            hits.push(FileHit {
                name: node.name.to_string(),
                path: path_str,
                parent,
                is_dir: node.is_dir,
                score: adjusted,
            });
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
        hits.truncate(limit);
        hits
    }

    fn run_full_scan(inner: &Arc<RwLock<StoreInner>>) {
        {
            let mut st = inner.write();
            if st.scanning {
                return;
            }
            st.scanning = true;
        }

        let start = Instant::now();
        let drives = discover_ntfs_drives();

        let handles: Vec<_> = drives
            .into_iter()
            .map(|d| thread::spawn(move || (d, scan_volume_mft(d))))
            .collect();

        let mut volumes = Vec::new();
        for h in handles {
            if let Ok((drive, res)) = h.join() {
                match res {
                    Ok(vol) => {
                        eprintln!("[Service] {drive}:\\ indexed {} entries", vol.entries.len());
                        volumes.push(vol);
                    }
                    Err(e) => {
                        eprintln!("[Service] {drive}:\\ skipped: {e}");
                    }
                }
            }
        }

        let elapsed_ms = start.elapsed().as_millis() as u64;
        let total: usize = volumes.iter().map(|v| v.entries.len()).sum();

        {
            let mut st = inner.write();
            st.volumes = volumes;
            st.ready = true;
            st.scanning = false;
            st.last_scan_ms = elapsed_ms;
        }

        eprintln!(
            "[Service] Ready: {} entries across volumes in {:.2}s",
            total,
            elapsed_ms as f64 / 1000.0
        );
    }

    fn run_usn_watcher(inner: &Arc<RwLock<StoreInner>>, stop: &Arc<AtomicBool>) {
        let mut handles: HashMap<char, HANDLE> = HashMap::new();
        let mut buf = vec![0u8; 64 * 1024];

        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(1200));
            if stop.load(Ordering::Relaxed) {
                break;
            }

            let targets: Vec<(char, u64, i64)> = {
                let st = inner.read();
                st.volumes
                    .iter()
                    .filter(|v| v.journal_id != 0)
                    .map(|v| (v.drive, v.journal_id, v.next_usn))
                    .collect()
            };

            for (drive, journal_id, start_usn) in targets {
                let handle = match handles.get(&drive) {
                    Some(&h) => h,
                    None => match open_volume_handle(drive) {
                        Ok(h) => {
                            handles.insert(drive, h);
                            h
                        }
                        Err(_) => continue,
                    },
                };

                let read_data = READ_USN_JOURNAL_DATA_V0 {
                    StartUsn: start_usn,
                    ReasonMask: USN_REASON_FILE_CREATE
                        | USN_REASON_FILE_DELETE
                        | USN_REASON_RENAME_NEW_NAME,
                    ReturnOnlyOnClose: 0,
                    Timeout: 0,
                    BytesToWaitFor: 0,
                    UsnJournalID: journal_id,
                };

                let mut bytes_ret = 0u32;
                let ok = unsafe {
                    DeviceIoControl(
                        handle,
                        FSCTL_READ_USN_JOURNAL,
                        Some(&read_data as *const _ as *const _),
                        std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                        Some(buf.as_mut_ptr() as *mut _),
                        buf.len() as u32,
                        Some(&mut bytes_ret),
                        None,
                    )
                };

                if ok.is_err() || (bytes_ret as usize) <= 8 {
                    continue;
                }

                let next_usn = i64::from_le_bytes(buf[0..8].try_into().unwrap());
                let mut updates = Vec::new();
                parse_usn_records(&buf[8..bytes_ret as usize], |rec, name| {
                    let frn = rec.FileReferenceNumber & FRN_MASK;
                    let parent_frn = rec.ParentFileReferenceNumber & FRN_MASK;
                    let is_dir = (rec.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                    updates.push((rec.Reason, frn, parent_frn, name, is_dir));
                });

                if !updates.is_empty() || next_usn != start_usn {
                    let mut st = inner.write();
                    if let Some(vol) = st.volumes.iter_mut().find(|v| v.drive == drive) {
                        vol.next_usn = next_usn;
                        for (reason, frn, parent_frn, name, is_dir) in updates {
                            if (reason & USN_REASON_FILE_DELETE) != 0 {
                                vol.mark_deleted(frn);
                            } else {
                                vol.upsert(frn, parent_frn, name, is_dir);
                            }
                        }
                    }
                }
            }
        }

        for (_, h) in handles {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}

fn path_quality_bonus(path_lower: &str, is_dir: bool) -> i32 {
    let mut bonus = if is_dir { 45 } else { 0 };
    if path_lower.contains("\\windows\\winsxs\\")
        || path_lower.contains("\\windows\\servicing\\")
        || path_lower.contains("\\$recycle.bin\\")
        || path_lower.contains("\\node_modules\\")
        || path_lower.contains("\\.git\\")
        || path_lower.contains("\\target\\debug\\")
        || path_lower.contains("\\target\\release\\build\\")
        || path_lower.contains("\\target\\release\\deps\\")
        || path_lower.contains("\\target\\release\\incremental\\")
        || path_lower.contains("\\appdata\\local\\temp\\")
    {
        bonus -= 450;
    } else if path_lower.contains("\\windows\\") || path_lower.contains("\\programdata\\") {
        bonus -= 160;
    }
    if path_lower.ends_with(".exe") || path_lower.ends_with(".lnk") {
        bonus += 35;
    }
    let depth = path_lower.bytes().filter(|&b| b == b'\\').count() as i32;
    bonus -= depth * 12;
    bonus
}

fn score_match(
    query_lower: &str,
    name_lower: &str,
    pinyin_initials: &str,
    is_dir: bool,
) -> Option<i32> {
    let dir_bonus = if is_dir { 35 } else { 0 };

    if name_lower == query_lower {
        return Some(2000 + dir_bonus);
    }
    if name_lower.starts_with(query_lower) {
        return Some(1400 + dir_bonus - name_lower.len() as i32 * 2);
    }
    if let Some(pos) = name_lower.find(query_lower) {
        return Some(1000 + dir_bonus - pos as i32 * 5 - name_lower.len() as i32);
    }
    if !pinyin_initials.is_empty() {
        if pinyin_initials.starts_with(query_lower) {
            return Some(1200 + dir_bonus - pinyin_initials.len() as i32 * 3);
        }
        if let Some(pos) = pinyin_initials.find(query_lower) {
            return Some(850 + dir_bonus - pos as i32 * 5 - pinyin_initials.len() as i32);
        }
    }
    let mut q_chars = query_lower.chars().peekable();
    let mut score = 400 + dir_bonus;
    let mut streak = 0;
    for ch in name_lower.chars() {
        if q_chars.peek() == Some(&ch) {
            q_chars.next();
            streak += 1;
            score += 12 + streak * 6;
        } else {
            streak = 0;
        }
    }
    if q_chars.peek().is_none() {
        return Some(score - name_lower.len() as i32 * 2);
    }
    None
}

fn compute_char_mask(s: &str) -> u64 {
    let mut mask = 0u64;
    for ch in s.chars() {
        match ch {
            'a'..='z' => mask |= 1u64 << (ch as u32 - 'a' as u32),
            '0'..='9' => mask |= 1u64 << (26 + (ch as u32 - '0' as u32)),
            c if !c.is_ascii() => mask |= 1u64 << 36,
            _ => {}
        }
    }
    mask
}

fn extract_pinyin_initials(name: &str) -> String {
    if name.is_ascii() {
        return String::new();
    }
    let mut out = String::new();
    for ch in name.chars() {
        if let Some(py) = ch.to_pinyin() {
            if let Some(first) = py.plain().chars().next() {
                out.push(first.to_ascii_lowercase());
            }
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

impl VolumeIndex {
    fn upsert(&mut self, frn: u64, parent_frn: u64, name: String, is_dir: bool) {
        if name.is_empty() || name.starts_with('$') {
            return;
        }
        let name_lower = name.to_lowercase();
        let pinyin_initials = extract_pinyin_initials(&name);
        let char_mask = compute_char_mask(&name_lower) | compute_char_mask(&pinyin_initials);

        if let Some(&idx) = self.frn_to_idx.get(&frn) {
            let node = &mut self.entries[idx as usize];
            node.parent_frn = parent_frn;
            node.name = name.into_boxed_str();
            node.name_lower = name_lower.into_boxed_str();
            node.pinyin_initials = pinyin_initials.into_boxed_str();
            node.char_mask = char_mask;
            node.is_dir = is_dir;
            node.deleted = false;
        } else {
            let idx = self.entries.len() as u32;
            self.entries.push(FileNode {
                frn,
                parent_frn,
                name: name.into_boxed_str(),
                name_lower: name_lower.into_boxed_str(),
                pinyin_initials: pinyin_initials.into_boxed_str(),
                char_mask,
                is_dir,
                deleted: false,
            });
            self.frn_to_idx.insert(frn, idx);
        }
    }

    fn mark_deleted(&mut self, frn: u64) {
        if let Some(&idx) = self.frn_to_idx.get(&frn) {
            self.entries[idx as usize].deleted = true;
        }
    }

    fn resolve_path(&self, frn: u64) -> Option<PathBuf> {
        let mut parts: Vec<&str> = Vec::with_capacity(12);
        let mut curr = frn;

        for _ in 0..64 {
            if curr == ROOT_FRN {
                let mut path = PathBuf::from(format!("{}:\\", self.drive));
                for p in parts.into_iter().rev() {
                    path.push(p);
                }
                return Some(path);
            }
            let &idx = self.frn_to_idx.get(&curr)?;
            let node = &self.entries[idx as usize];
            if node.deleted {
                return None;
            }
            parts.push(&node.name);
            if node.parent_frn == curr {
                return None;
            }
            curr = node.parent_frn;
        }
        None
    }
}

fn discover_ntfs_drives() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
            continue;
        }
        let mut fs_name = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut fs_name),
            )
        };
        if ok.is_ok() {
            let end = fs_name.iter().position(|&c| c == 0).unwrap_or(fs_name.len());
            let fs = OsString::from_wide(&fs_name[..end])
                .to_string_lossy()
                .into_owned();
            if fs.eq_ignore_ascii_case("NTFS") {
                drives.push(letter);
            }
        }
    }
    drives
}

fn open_volume_handle(drive: char) -> Result<HANDLE, String> {
    let path: Vec<u16> = format!("\\\\.\\{drive}:\0").encode_utf16().collect();
    let res = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    match res {
        Ok(h) => Ok(h),
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            Err("ACCESS_DENIED (requires Administrator or LocalSystem Service)".into())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn scan_volume_mft(drive: char) -> Result<VolumeIndex, String> {
    let handle = open_volume_handle(drive)?;

    let mut journal = USN_JOURNAL_DATA_V0::default();
    let mut returned = 0u32;
    let q_ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_QUERY_USN_JOURNAL,
            None,
            0,
            Some(&mut journal as *mut _ as *mut _),
            std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
            Some(&mut returned),
            None,
        )
    };
    let (journal_id, high_usn) = if q_ok.is_ok() {
        (journal.UsnJournalID, journal.NextUsn)
    } else {
        (0, i64::MAX)
    };

    let mut vol = VolumeIndex {
        drive,
        journal_id,
        next_usn: high_usn,
        entries: Vec::with_capacity(131_072),
        frn_to_idx: HashMap::with_capacity(131_072),
    };

    let mut med = MFT_ENUM_DATA_V0 {
        StartFileReferenceNumber: 0,
        LowUsn: 0,
        HighUsn: high_usn,
    };
    let mut buf = vec![0u8; 256 * 1024];

    loop {
        let mut bytes_ret = 0u32;
        let res = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_ENUM_USN_DATA,
                Some(&med as *const _ as *const _),
                std::mem::size_of::<MFT_ENUM_DATA_V0>() as u32,
                Some(buf.as_mut_ptr() as *mut _),
                buf.len() as u32,
                Some(&mut bytes_ret),
                None,
            )
        };

        if let Err(e) = res {
            if e.code() == ERROR_HANDLE_EOF.to_hresult() {
                break;
            }
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(e.to_string());
        }

        if (bytes_ret as usize) <= 8 {
            break;
        }

        let next_frn = u64::from_le_bytes(buf[0..8].try_into().unwrap());
        parse_usn_records(&buf[8..bytes_ret as usize], |rec, name| {
            let frn = rec.FileReferenceNumber & FRN_MASK;
            let parent_frn = rec.ParentFileReferenceNumber & FRN_MASK;
            let is_dir = (rec.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
            vol.upsert(frn, parent_frn, name, is_dir);
        });
        med.StartFileReferenceNumber = next_frn;
    }

    unsafe {
        let _ = CloseHandle(handle);
    }
    vol.entries.shrink_to_fit();
    Ok(vol)
}

fn parse_usn_records<F: FnMut(&USN_RECORD_V2, String)>(data: &[u8], mut on_record: F) {
    let mut offset = 0usize;
    let header_min = std::mem::size_of::<USN_RECORD_V2>();

    while offset + header_min <= data.len() {
        let ptr = unsafe { data.as_ptr().add(offset) };
        let rec = unsafe { &*(ptr as *const USN_RECORD_V2) };
        let rec_len = rec.RecordLength as usize;
        if rec_len == 0 || offset + rec_len > data.len() {
            break;
        }
        if rec.MajorVersion == 2 {
            let name_off = rec.FileNameOffset as usize;
            let name_bytes = rec.FileNameLength as usize;
            if name_off + name_bytes <= rec_len && name_bytes >= 2 {
                let name_ptr = unsafe { ptr.add(name_off) as *const u16 };
                let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_bytes / 2) };
                let name = OsString::from_wide(slice).to_string_lossy().into_owned();
                on_record(rec, name);
            }
        }
        offset += rec_len;
    }
}
