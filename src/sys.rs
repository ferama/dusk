//! Tutto ciò che dipende dal sistema operativo, con le chiamate di sistema
//! dichiarate a mano (niente crate `libc`/`windows-sys`).
//!
//! API comune: `home`, `default_roots`, `summary_target`, `color_enabled`,
//! `term_width`, `disk_usage`, `root_dev`, `absolute`.

use std::path::{Path, PathBuf};

pub struct DiskUsage {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

/// Colori ANSI solo su un terminale vero e senza NO_COLOR.
pub fn color_enabled() -> bool {
    use std::io::IsTerminal;
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() && enable_vt()
}

/// Larghezza del terminale: $COLUMNS, poi la console, poi 140.
pub fn term_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .or_else(console_width)
        .unwrap_or(140)
}

/// Cartella home dell'utente.
pub fn home() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" }))
}

/// Percorso assoluto senza risolvere i link su Windows (canonicalize lì
/// produce percorsi `\\?\C:\...`, scomodi da mostrare).
pub fn absolute(p: &Path) -> PathBuf {
    if cfg!(windows) {
        std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
    } else {
        p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
    }
}

// ================================================================== macOS

#[cfg(target_os = "macos")]
pub fn default_roots() -> Vec<PathBuf> {
    let mut v = vec![home()];
    v.extend(
        [
            "/private/tmp",
            "/Applications",
            "/opt",
            "/Library",
            "/private/var",
        ]
        .map(PathBuf::from),
    );
    v
}

#[cfg(target_os = "macos")]
pub fn summary_target() -> PathBuf {
    // Il volume dati; "/" è il volume di sistema, sigillato e quasi vuoto.
    let data = Path::new("/System/Volumes/Data");
    if data.is_dir() {
        data.to_path_buf()
    } else {
        PathBuf::from("/")
    }
}

// ================================================================== Linux e altri Unix

#[cfg(all(unix, not(target_os = "macos")))]
pub fn default_roots() -> Vec<PathBuf> {
    let mut v = vec![home()];
    v.extend(["/usr", "/var", "/opt", "/tmp", "/srv", "/snap"].map(PathBuf::from));
    v
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn summary_target() -> PathBuf {
    home()
}

// ================================================================== Unix (comune)

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CString, c_char, c_int, c_ulong};
    use std::os::unix::ffi::OsStrExt;

    #[repr(C)]
    struct WinSize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }

    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    const TIOCGWINSZ: c_ulong = 0x4008_7468;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )))]
    const TIOCGWINSZ: c_ulong = 0x5413;

    unsafe extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }

    pub fn console_width() -> Option<usize> {
        for fd in [1, 2] {
            let mut ws = WinSize {
                ws_row: 0,
                ws_col: 0,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            if unsafe { ioctl(fd, TIOCGWINSZ, &mut ws as *mut WinSize) } == 0 && ws.ws_col > 0 {
                return Some(ws.ws_col as usize);
            }
        }
        None
    }

    // --- statfs (macOS): struct con blocchi a 64 bit
    #[cfg(target_os = "macos")]
    #[repr(C)]
    struct StatFs {
        f_bsize: u32,
        f_iosize: i32,
        f_blocks: u64,
        f_bfree: u64,
        f_bavail: u64,
        f_files: u64,
        f_ffree: u64,
        f_fsid: [i32; 2],
        f_owner: u32,
        f_type: u32,
        f_flags: u32,
        f_fssubtype: u32,
        f_fstypename: [u8; 16],
        f_mntonname: [u8; 1024],
        f_mntfromname: [u8; 1024],
        f_flags_ext: u32,
        f_reserved: [u32; 7],
    }

    #[cfg(target_os = "macos")]
    unsafe extern "C" {
        #[cfg_attr(target_arch = "x86_64", link_name = "statfs$INODE64")]
        fn statfs(path: *const c_char, buf: *mut StatFs) -> c_int;
    }

    #[cfg(target_os = "macos")]
    fn raw_usage(c: &CString) -> Option<(u64, u64, u64, u64)> {
        let mut st: StatFs = unsafe { std::mem::zeroed() };
        (unsafe { statfs(c.as_ptr(), &mut st) } == 0).then_some((
            st.f_bsize as u64,
            st.f_blocks,
            st.f_bfree,
            st.f_bavail,
        ))
    }

    // --- statvfs (Linux, 64 bit): tutti i campi sono unsigned long
    #[cfg(target_os = "linux")]
    #[repr(C)]
    struct StatVfs {
        f_bsize: c_ulong,
        f_frsize: c_ulong,
        f_blocks: u64,
        f_bfree: u64,
        f_bavail: u64,
        f_files: u64,
        f_ffree: u64,
        f_favail: u64,
        f_fsid: c_ulong,
        #[cfg(target_pointer_width = "32")]
        __f_unused: c_int,
        f_flag: c_ulong,
        f_namemax: c_ulong,
        __f_spare: [c_int; 6],
    }

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        #[cfg_attr(target_pointer_width = "32", link_name = "statvfs64")]
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> c_int;
    }

    #[cfg(target_os = "linux")]
    fn raw_usage(c: &CString) -> Option<(u64, u64, u64, u64)> {
        let mut st: StatVfs = unsafe { std::mem::zeroed() };
        (unsafe { statvfs(c.as_ptr(), &mut st) } == 0).then_some((
            st.f_frsize as u64,
            st.f_blocks,
            st.f_bfree,
            st.f_bavail,
        ))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn raw_usage(_c: &CString) -> Option<(u64, u64, u64, u64)> {
        None
    }

    /// Come `df`: used = blocchi - liberi, free = disponibili per l'utente.
    pub fn disk_usage(path: &Path) -> Option<DiskUsage> {
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        let (bs, blocks, bfree, bavail) = raw_usage(&c)?;
        Some(DiskUsage {
            total: blocks * bs,
            used: (blocks - bfree) * bs,
            free: bavail * bs,
        })
    }

    pub fn root_dev(md: &std::fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        // Su macOS dev_t è un i32: lo normalizziamo come fa getattrlistbulk.
        if cfg!(target_os = "macos") {
            md.dev() as u32 as u64
        } else {
            md.dev()
        }
    }

    pub fn enable_vt() -> bool {
        true
    }
}

#[cfg(unix)]
use unix::{console_width, enable_vt};
#[cfg(unix)]
pub use unix::{disk_usage, root_dev};

// ================================================================== Windows

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    type Handle = *mut c_void;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    #[repr(C)]
    #[derive(Default)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ConsoleScreenBufferInfo {
        size: Coord,
        cursor: Coord,
        attributes: u16,
        window: SmallRect,
        max_window: Coord,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(n: u32) -> Handle;
        fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(h: Handle, info: *mut ConsoleScreenBufferInfo) -> i32;
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            avail: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }

    /// Abilita le sequenze ANSI nella console (Windows 10+). Su Windows
    /// Terminal sono già attive; sulla vecchia conhost vanno accese.
    pub fn enable_vt() -> bool {
        unsafe {
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(h, &mut mode) == 0 {
                return false;
            }
            mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
                || SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
        }
    }

    pub fn console_width() -> Option<usize> {
        let mut info = ConsoleScreenBufferInfo::default();
        let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
        let w = info.window.right as i32 - info.window.left as i32 + 1;
        (ok != 0 && w > 0).then_some(w as usize)
    }

    pub fn disk_usage(path: &Path) -> Option<DiskUsage> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) } == 0 {
            return None;
        }
        Some(DiskUsage {
            total,
            used: total - free,
            free: avail,
        })
    }

    /// Windows: nessun device id senza aprire il file; il confine tra volumi
    /// lo segnano già i junction/mount point, che non vengono seguiti.
    pub fn root_dev(_md: &std::fs::Metadata) -> u64 {
        0
    }

    pub fn default_roots() -> Vec<PathBuf> {
        let mut v = vec![home()];
        for var in [
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
            "SystemRoot",
            "LOCALAPPDATA",
        ] {
            if let Some(p) = std::env::var_os(var) {
                let p = PathBuf::from(p);
                // LOCALAPPDATA sta dentro la home: già contata.
                if !p.starts_with(home()) && !v.contains(&p) {
                    v.push(p);
                }
            }
        }
        v
    }

    /// Il disco che contiene la home (es. `C:\`).
    pub fn summary_target() -> PathBuf {
        home()
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("C:\\"))
    }
}

#[cfg(windows)]
use windows::{console_width, enable_vt};
#[cfg(windows)]
pub use windows::{default_roots, disk_usage, root_dev, summary_target};

// ================================================================== getattrlistbulk (macOS)

#[cfg(target_os = "macos")]
pub mod bulk {
    use std::ffi::{c_int, c_void};
    use std::os::unix::ffi::OsStrExt;

    #[repr(C)]
    pub struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    unsafe extern "C" {
        fn getattrlistbulk(
            dirfd: c_int,
            alist: *mut AttrList,
            attr_buf: *mut c_void,
            attr_buf_size: usize,
            options: u64,
        ) -> c_int;
    }

    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_NAME: u32 = 0x0000_0001;
    const ATTR_CMN_DEVID: u32 = 0x0000_0002;
    const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
    const ATTR_CMN_FILEID: u32 = 0x0200_0000;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
    const ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const VDIR: u32 = 2;

    /// Legge un valore non allineato dal buffer, con controllo dei limiti.
    fn rd<T: Copy>(buf: &[u8], off: usize) -> T {
        assert!(
            off + size_of::<T>() <= buf.len(),
            "getattrlistbulk: record fuori dal buffer"
        );
        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const T) }
    }

    /// Chiama `f` per ogni voce della cartella aperta in `fd`, a blocchi di
    /// centinaia di voci per chiamata di sistema.
    pub fn for_each(
        fd: c_int,
        buf: &mut [u8],
        f: &mut dyn FnMut(crate::scan::Entry),
    ) -> std::io::Result<()> {
        let mut al = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_FILEID,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE,
            forkattr: 0,
        };
        loop {
            let n = unsafe {
                getattrlistbulk(fd, &mut al, buf.as_mut_ptr() as *mut c_void, buf.len(), 0)
            };
            if n < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if n == 0 {
                return Ok(());
            }
            let mut p = 0usize;
            for _ in 0..n {
                // I campi seguono l'ordine dei bit; i file attr ci sono solo se restituiti.
                let len = rd::<u32>(buf, p) as usize;
                let mut q = p + 4;
                let ret_common = rd::<u32>(buf, q);
                let ret_file = rd::<u32>(buf, q + 12);
                q += 20; // attribute_set_t: 5 x u32

                let name_off = rd::<i32>(buf, q);
                let name_len = rd::<u32>(buf, q + 4) as usize;
                let start = (q as isize + name_off as isize) as usize;
                let name = &buf[start..start + name_len.saturating_sub(1)]; // senza NUL
                q += 8;

                let mut dev = 0u64;
                if ret_common & ATTR_CMN_DEVID != 0 {
                    dev = rd::<i32>(buf, q) as u32 as u64;
                    q += 4;
                }
                let mut objtype = 0u32;
                if ret_common & ATTR_CMN_OBJTYPE != 0 {
                    objtype = rd::<u32>(buf, q);
                    q += 4;
                }
                let mut ino = 0u64;
                if ret_common & ATTR_CMN_FILEID != 0 {
                    ino = rd::<u64>(buf, q);
                    q += 8;
                }
                let mut nlink = 1u64;
                if ret_file & ATTR_FILE_LINKCOUNT != 0 {
                    nlink = rd::<u32>(buf, q) as u64;
                    q += 4;
                }
                let mut alloc = 0u64;
                if ret_file & ATTR_FILE_ALLOCSIZE != 0 {
                    alloc = rd::<i64>(buf, q).max(0) as u64;
                }

                f(crate::scan::Entry {
                    name: std::ffi::OsStr::from_bytes(name),
                    is_dir: objtype == VDIR,
                    dev,
                    ino,
                    nlink,
                    alloc,
                });
                p += len;
            }
        }
    }
}
