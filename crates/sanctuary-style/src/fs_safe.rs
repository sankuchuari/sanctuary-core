//! `.style` 目录边界安全访问（抗符号链接逃逸与 TOCTOU 防护）与大小上限常量。

use crate::css::is_safe_relative_asset_path;
use crate::manifest::StylePackManifest;
use std::path::{Component, Path, PathBuf};

/// `manifest.json` 的最大读取字节数（1 MiB）。
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// 单个主题 CSS/JS 文本文件的最大读取字节数（4 MiB），防止异常超大文本耗尽内存。
pub const MAX_PACK_TEXT_BYTES: u64 = 4 * 1024 * 1024;

/// 清单中 `styles` 与 `scripts` 允许声明的资源条目总数上限。
pub const MAX_MANIFEST_ENTRIES: usize = 64;

/// 单个主题包拼装后的原始 CSS 总字节数上限（8 MiB）。
pub const MAX_PACK_CSS_BYTES: usize = 8 * 1024 * 1024;

/// 单个主题包拼装后的原始 JS 总字节数上限（8 MiB）。
pub const MAX_PACK_JS_BYTES: usize = 8 * 1024 * 1024;

/// 安全读取 `manifest.json` 时的失败原因分类。
pub(crate) enum ManifestReadError {
    Missing,
    TooLarge { limit: u64 },
    UnsafeOrUnreadable,
    InvalidUtf8,
    ParseError(String),
}

/// 通过安全文件句柄读取并解析 `manifest.json`，同时施加 [`MAX_MANIFEST_BYTES`] 字节上限。
pub(crate) fn read_pack_manifest_safe(
    pack_dir: &Path,
) -> Result<StylePackManifest, ManifestReadError> {
    use std::io::Read as _;

    let Some((file, _)) = open_file_within_pack_dir(pack_dir, "manifest.json") else {
        return if is_cleanly_absent_on_disk(pack_dir, "manifest.json") {
            Err(ManifestReadError::Missing)
        } else {
            Err(ManifestReadError::UnsafeOrUnreadable)
        };
    };
    let meta = file
        .metadata()
        .map_err(|_| ManifestReadError::UnsafeOrUnreadable)?;
    if !meta.is_file() {
        return Err(ManifestReadError::UnsafeOrUnreadable);
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestReadError::TooLarge {
            limit: MAX_MANIFEST_BYTES,
        });
    }
    let mut buf = Vec::with_capacity((meta.len().min(MAX_MANIFEST_BYTES)) as usize);
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| ManifestReadError::UnsafeOrUnreadable)?;
    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ManifestReadError::TooLarge {
            limit: MAX_MANIFEST_BYTES,
        });
    }
    let raw = String::from_utf8(buf).map_err(|_| ManifestReadError::InvalidUtf8)?;
    serde_json::from_str::<StylePackManifest>(&raw)
        .map_err(|e| ManifestReadError::ParseError(e.to_string()))
}

/// 则返回 `false`，阻止静默回退或绕过检查。
pub(crate) fn is_cleanly_absent_on_disk(pack_dir: &Path, rel: &str) -> bool {
    let mut cur = pack_dir.to_path_buf();
    let mut normals: Vec<&std::ffi::OsStr> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => normals.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    if normals.is_empty() {
        return false;
    }
    for (idx, seg) in normals.iter().enumerate() {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return false;
                }
                if idx + 1 < normals.len() {
                    if !meta.is_dir() {
                        return false;
                    }
                } else {
                    return false;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
    }
    false
}

pub(crate) fn has_hidden_segment(rel: &str) -> bool {
    Path::new(rel).components().any(
        |comp| matches!(comp, Component::Normal(seg) if seg.to_string_lossy().starts_with('.')),
    )
}

/// 安全解析样式包内允许对外分发的静态资源文件绝对路径（支持 `backgrounds/` 与 `assets/`）。
///
/// - `backgrounds/`：仅允许常见图片格式（`jpg/jpeg/png/webp/avif/gif/svg`）；
/// - `assets/`：允许图片、图标与 Web 字体（在图片基础上额外允许 `ico/woff2/woff/ttf/otf`）；
/// - 严格拒绝路径遍历（`..`）、绝对路径、隐藏路径段（`.` 开头）及脚本/清单文件（`.js`/`.json` 等）。
pub fn resolve_style_asset(pack_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !is_safe_relative_asset_path(rel) || has_hidden_segment(rel) {
        return None;
    }
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    let allowed = if rel.starts_with("backgrounds/") {
        matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "avif" | "gif" | "svg"
        )
    } else if rel.starts_with("assets/") {
        matches!(
            ext.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "avif"
                | "gif"
                | "svg"
                | "ico"
                | "woff2"
                | "woff"
                | "ttf"
                | "otf"
        )
    } else {
        false
    };
    if !allowed {
        return None;
    }
    let canon_pack = pack_dir.canonicalize().ok()?;
    let candidate = pack_dir.join(rel);
    let canon_candidate = candidate.canonicalize().ok()?;
    if canon_candidate.starts_with(&canon_pack) && canon_candidate.is_file() {
        Some(canon_candidate)
    } else {
        None
    }
}

/// 使用平台原生无竞争窗口文件描述符/句柄机制，在 `pack_dir` 内安全打开相对路径 `rel` 对应的常规文件：
/// - **Linux**：优先使用 `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` 原子解析并打开，
///   若旧内核或 seccomp 返回 `ENOSYS`/`EPERM` 则回退到逐级 `openat(O_DIRECTORY | O_NOFOLLOW)`；
/// - **其他 Unix（macOS / BSD 等）**：基于目录文件描述符逐级 `openat(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`，
///   叶子节点使用 `O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK` 打开并通过 `fstat` 确认常规文件；
/// - **Windows**：打开 `pack_dir` 句柄并校验中间目录非重解析点，叶子节点以 `FILE_FLAG_OPEN_REPARSE_POINT` 打开句柄，
///   直接对已打开句柄检查 `FILE_ATTRIBUTE_REPARSE_POINT` 并调用 `GetFinalPathNameByHandleW` 与目录句柄规范路径逐段比对。
pub(crate) fn open_file_within_pack_dir(
    pack_dir: &Path,
    rel: &str,
) -> Option<(std::fs::File, PathBuf)> {
    let mut segments: Vec<&str> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => segments.push(seg.to_str()?),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    // 拒绝 pack_dir 自身为符号链接或非目录，加固根目录句柄建立过程。
    let pack_meta = pack_dir.symlink_metadata().ok()?;
    if !pack_meta.is_dir() || pack_meta.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (pack_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return None;
        }
    }
    let canon_pack = pack_dir.canonicalize().ok()?;

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;

        let pack_cstr = CString::new(canon_pack.as_os_str().as_bytes()).ok()?;
        let root_raw = unsafe {
            libc::open(
                pack_cstr.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if root_raw < 0 {
            return None;
        }
        let root_fd = unsafe { OwnedFd::from_raw_fd(root_raw) };
        let mut root_stat: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(root_fd.as_raw_fd(), &mut root_stat) } != 0
            || (root_stat.st_mode & libc::S_IFMT) != libc::S_IFDIR
        {
            return None;
        }

        #[cfg(target_os = "linux")]
        {
            #[repr(C)]
            struct OpenHow {
                flags: u64,
                mode: u64,
                resolve: u64,
            }
            const RESOLVE_NO_SYMLINKS: u64 = 0x04;
            const RESOLVE_BENEATH: u64 = 0x08;

            let joined = segments.join("/");
            let rel_cstr = CString::new(joined.as_bytes()).ok()?;
            let how = OpenHow {
                flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    as u32 as u64,
                mode: 0,
                resolve: RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS,
            };
            let res = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    root_fd.as_raw_fd(),
                    rel_cstr.as_ptr(),
                    &how as *const OpenHow,
                    std::mem::size_of::<OpenHow>(),
                )
            };
            if res >= 0 {
                let file = unsafe { std::fs::File::from_raw_fd(res as libc::c_int) };
                let meta = file.metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                let mut out_path = canon_pack;
                for seg in &segments {
                    out_path.push(seg);
                }
                return Some((file, out_path));
            }
            let errno = std::io::Error::last_os_error().raw_os_error();
            if !matches!(errno, Some(libc::ENOSYS) | Some(libc::EPERM)) {
                return None;
            }
        }

        let mut cur_dir = root_fd;
        for seg in &segments[..segments.len() - 1] {
            let seg_cstr = CString::new(seg.as_bytes()).ok()?;
            let next_raw = unsafe {
                libc::openat(
                    cur_dir.as_raw_fd(),
                    seg_cstr.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if next_raw < 0 {
                return None;
            }
            cur_dir = unsafe { OwnedFd::from_raw_fd(next_raw) };
        }

        let leaf = segments[segments.len() - 1];
        let leaf_cstr = CString::new(leaf.as_bytes()).ok()?;
        let file_raw = unsafe {
            libc::openat(
                cur_dir.as_raw_fd(),
                leaf_cstr.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if file_raw < 0 {
            return None;
        }
        let file = unsafe { std::fs::File::from_raw_fd(file_raw) };
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut out_path = canon_pack;
        for seg in &segments {
            out_path.push(seg);
        }
        Some((file, out_path))
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use std::os::windows::io::AsRawHandle;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFinalPathNameByHandleW(
                hFile: *mut core::ffi::c_void,
                lpszFilePath: *mut u16,
                cchFilePath: u32,
                dwFlags: u32,
            ) -> u32;
        }

        fn final_path_by_handle(file: &std::fs::File) -> Option<PathBuf> {
            const FILE_NAME_NORMALIZED: u32 = 0x0;
            const VOLUME_NAME_DOS: u32 = 0x0;
            let handle = file.as_raw_handle();
            let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
            let required =
                unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, flags) };
            if required == 0 {
                return None;
            }
            let mut buf = vec![0u16; required as usize];
            let written = unsafe {
                GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, flags)
            };
            if written == 0 || written as usize >= buf.len() {
                return None;
            }
            buf.truncate(written as usize);
            Some(PathBuf::from(OsString::from_wide(&buf)))
        }

        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;

        // 先以不跟随重解析点方式打开 pack_dir 自身句柄，并验证句柄确为非重解析点目录。
        let root_handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&canon_pack)
            .ok()?;
        let root_meta = root_handle.metadata().ok()?;
        if !root_meta.is_dir() || (root_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return None;
        }
        let root_final = final_path_by_handle(&root_handle)?;

        let mut cur = canon_pack.clone();
        for seg in &segments[..segments.len() - 1] {
            cur.push(seg);
            let dir_meta = std::fs::symlink_metadata(&cur).ok()?;
            if !dir_meta.is_dir()
                || (dir_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
            {
                return None;
            }
        }
        cur.push(segments[segments.len() - 1]);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_ALL)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&cur)
            .ok()?;
        let handle_meta = file.metadata().ok()?;
        if !handle_meta.is_file()
            || (handle_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        {
            return None;
        }
        // 直接对已打开的文件句柄调用 GetFinalPathNameByHandleW，消除父目录竞态替换窗口。
        let file_final = final_path_by_handle(&file)?;
        let rel_from_root = file_final.strip_prefix(&root_final).ok()?;
        let actual_segs: Vec<String> = rel_from_root
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => s.to_str().map(|v| v.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        if actual_segs.len() != segments.len()
            || !actual_segs
                .iter()
                .zip(segments.iter())
                .all(|(a, b)| a == &b.to_ascii_lowercase())
        {
            return None;
        }
        Some((file, file_final))
    }

    #[cfg(not(any(unix, windows)))]
    {
        let mut cur = canon_pack.clone();
        for seg in &segments {
            cur.push(seg);
        }
        let canon_target = cur.canonicalize().ok()?;
        if !canon_target.starts_with(&canon_pack) {
            return None;
        }
        let file = std::fs::File::open(&canon_target).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        Some((file, canon_target))
    }
}

/// 校验并直接打开样式包内允许对外分发的静态资源文件句柄，消除路径校验与读取间的 TOCTOU 竞争窗口。
pub fn open_style_asset(pack_dir: &Path, rel_path: &str) -> Option<(std::fs::File, PathBuf)> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !is_safe_relative_asset_path(rel) || has_hidden_segment(rel) {
        return None;
    }
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    let allowed = if rel.starts_with("backgrounds/") {
        matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "avif" | "gif" | "svg"
        )
    } else if rel.starts_with("assets/") {
        matches!(
            ext.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "avif"
                | "gif"
                | "svg"
                | "ico"
                | "woff2"
                | "woff"
                | "ttf"
                | "otf"
        )
    } else {
        false
    };
    if !allowed {
        return None;
    }
    open_file_within_pack_dir(pack_dir, rel)
}

/// 安全解析样式包 `backgrounds/` 下的图片文件绝对路径（向后兼容入口）。
pub fn resolve_background_file(pack_dir: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = rel_path.trim().trim_start_matches('/');
    if !rel.starts_with("backgrounds/") {
        return None;
    }
    resolve_style_asset(pack_dir, rel)
}

