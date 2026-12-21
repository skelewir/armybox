//! Minimal POSIX shim over the Windows UCRT and kernel32.
//!
//! armybox calls \`libc::*\` everywhere. On Windows, the crate root aliases
//! this crate as \`libc\` (\`extern crate wlibc as libc\`), so most applets
//! compile unchanged. Items defined here shadow the glob re-export of the
//! real libc crate.
//!
//! Paths are passed to the ANSI ("A") APIs. The embedded manifest
//! (win/armybox.manifest) sets the process code page to UTF-8, so these
//! APIs take UTF-8.

#![cfg(windows)]
#![no_std]
#![allow(
    non_camel_case_types,
    non_upper_case_globals,
    clippy::missing_safety_doc
)]

pub use libc::*;

use core::ptr::{null, null_mut};

// ============================================================================
// Types and constants (Linux values, so applet logic stays the same)
// ============================================================================

pub type mode_t = u32;
pub type uid_t = u32;
pub type gid_t = u32;
pub type pid_t = i32;
pub type off_t = i64;

pub const O_DIRECTORY: c_int = 0x0100_0000; // handled here, never passed to UCRT
pub const O_NONBLOCK: c_int = 0;
pub const O_NOCTTY: c_int = 0;
pub const O_CLOEXEC: c_int = 0;
pub const O_NOFOLLOW: c_int = 0;
pub const O_SYNC: c_int = 0;
pub const O_ACCMODE: c_int = 3;

pub const F_OK: c_int = 0;
pub const X_OK: c_int = 1;
pub const W_OK: c_int = 2;
pub const R_OK: c_int = 4;

pub const S_IFMT: mode_t = 0o170000;
pub const S_IFSOCK: mode_t = 0o140000;
pub const S_IFLNK: mode_t = 0o120000;
pub const S_IFREG: mode_t = 0o100000;
pub const S_IFBLK: mode_t = 0o060000;
pub const S_IFDIR: mode_t = 0o040000;
pub const S_IFCHR: mode_t = 0o020000;
pub const S_IFIFO: mode_t = 0o010000;
pub const S_ISUID: mode_t = 0o4000;
pub const S_ISGID: mode_t = 0o2000;
pub const S_ISVTX: mode_t = 0o1000;
pub const S_IRWXU: mode_t = 0o700;
pub const S_IRUSR: mode_t = 0o400;
pub const S_IWUSR: mode_t = 0o200;
pub const S_IXUSR: mode_t = 0o100;
pub const S_IRWXG: mode_t = 0o070;
pub const S_IRGRP: mode_t = 0o040;
pub const S_IWGRP: mode_t = 0o020;
pub const S_IXGRP: mode_t = 0o010;
pub const S_IRWXO: mode_t = 0o007;
pub const S_IROTH: mode_t = 0o004;
pub const S_IWOTH: mode_t = 0o002;
pub const S_IXOTH: mode_t = 0o001;

pub const DT_UNKNOWN: u8 = 0;
pub const DT_DIR: u8 = 4;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;

pub const SYS_getdents64: c_long = 217;
pub const _SC_NPROCESSORS_CONF: c_int = 83;
pub const _SC_NPROCESSORS_ONLN: c_int = 84;

const PATH_MAX: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct stat {
    pub st_dev: u64,
    pub st_ino: u64,
    pub st_nlink: u64,
    pub st_mode: mode_t,
    pub st_uid: uid_t,
    pub st_gid: gid_t,
    pub st_rdev: u64,
    pub st_size: i64,
    pub st_blksize: i64,
    pub st_blocks: i64,
    pub st_atime: i64,
    pub st_atime_nsec: i64,
    pub st_mtime: i64,
    pub st_mtime_nsec: i64,
    pub st_ctime: i64,
    pub st_ctime_nsec: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct timeval {
    pub tv_sec: i64,
    pub tv_usec: i64,
}

#[repr(C)]
pub struct dirent64 {
    pub d_ino: u64,
    pub d_off: i64,
    pub d_reclen: u16,
    pub d_type: u8,
    pub d_name: [c_char; 256],
}
pub type dirent = dirent64;

#[repr(C)]
pub struct utsname {
    pub sysname: [c_char; 65],
    pub nodename: [c_char; 65],
    pub release: [c_char; 65],
    pub version: [c_char; 65],
    pub machine: [c_char; 65],
    pub domainname: [c_char; 65],
}

#[repr(C)]
pub struct passwd {
    pub pw_name: *mut c_char,
    pub pw_passwd: *mut c_char,
    pub pw_uid: uid_t,
    pub pw_gid: gid_t,
    pub pw_gecos: *mut c_char,
    pub pw_dir: *mut c_char,
    pub pw_shell: *mut c_char,
}

// ============================================================================
// Imports
// ============================================================================

#[repr(C)]
struct Stat64 {
    st_dev: u32,
    st_ino: u16,
    st_mode: u16,
    st_nlink: i16,
    st_uid: i16,
    st_gid: i16,
    st_rdev: u32,
    st_size: i64,
    st_atime: i64,
    st_mtime: i64,
    st_ctime: i64,
}

#[repr(C)]
struct FindData {
    attrs: u32,
    times: [u32; 6],
    size_high: u32,
    size_low: u32,
    reparse_tag: u32,
    reserved1: u32,
    name: [u8; 260],
    alt_name: [u8; 14],
}

type Handle = isize;
const INVALID_HANDLE: Handle = -1;
const INVALID_ATTRS: u32 = u32::MAX;
const ATTR_READONLY: u32 = 0x1;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;
const TAG_MOUNT_POINT: u32 = 0xA000_0003;
const TAG_SYMLINK: u32 = 0xA000_000C;

unsafe extern "C" {
    fn _open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn _read(fd: c_int, buf: *mut c_void, n: c_uint) -> c_int;
    fn _write(fd: c_int, buf: *const c_void, n: c_uint) -> c_int;
    fn _close(fd: c_int) -> c_int;
    fn _lseeki64(fd: c_int, off: i64, whence: c_int) -> i64;
    fn _chsize_s(fd: c_int, size: i64) -> c_int;
    fn _commit(fd: c_int) -> c_int;
    fn _fstat64(fd: c_int, buf: *mut Stat64) -> c_int;
    fn _getcwd(buf: *mut c_char, n: c_int) -> *mut c_char;
    fn _fullpath(abs: *mut c_char, rel: *const c_char, n: size_t) -> *mut c_char;
    fn _access(path: *const c_char, mode: c_int) -> c_int;
    fn _chmod(path: *const c_char, mode: c_int) -> c_int;
    fn _putenv_s(name: *const c_char, value: *const c_char) -> c_int;
    fn _errno() -> *mut c_int;
    fn _localtime64_s(out: *mut tm, t: *const i64) -> c_int;
    fn _gmtime64_s(out: *mut tm, t: *const i64) -> c_int;
    fn _localtime64(t: *const i64) -> *mut tm;
    fn _gmtime64(t: *const i64) -> *mut tm;
    fn _mktime64(t: *mut tm) -> i64;
    fn _setmode(fd: c_int, mode: c_int) -> c_int;
    fn _set_invalid_parameter_handler(
        h: Option<extern "C" fn(*const u16, *const u16, *const u16, c_uint, usize)>,
    ) -> Option<extern "C" fn(*const u16, *const u16, *const u16, c_uint, usize)>;
    fn _get_osfhandle(fd: c_int) -> isize;
    fn __p__environ() -> *mut *mut *mut c_char;
}

#[link(name = "legacy_stdio_definitions")]
unsafe extern "C" {
    pub fn snprintf(s: *mut c_char, n: size_t, format: *const c_char, ...) -> c_int;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
    fn GetFileAttributesA(path: *const c_char) -> u32;
    fn GetFileAttributesExA(path: *const c_char, level: c_int, data: *mut AttrData) -> i32;
    fn SetFileAttributesA(path: *const c_char, attrs: u32) -> i32;
    fn FindFirstFileA(path: *const c_char, data: *mut FindData) -> Handle;
    fn FindNextFileA(h: Handle, data: *mut FindData) -> i32;
    fn FindClose(h: Handle) -> i32;
    fn CreateDirectoryA(path: *const c_char, sa: *const c_void) -> i32;
    fn RemoveDirectoryA(path: *const c_char) -> i32;
    fn DeleteFileA(path: *const c_char) -> i32;
    fn MoveFileExA(old: *const c_char, new: *const c_char, flags: u32) -> i32;
    fn CreateHardLinkA(new: *const c_char, old: *const c_char, sa: *const c_void) -> i32;
    fn CreateSymbolicLinkA(link: *const c_char, target: *const c_char, flags: u32) -> u8;
    fn CreateFileA(
        path: *const c_char,
        access: u32,
        share: u32,
        sa: *const c_void,
        disp: u32,
        flags: u32,
        tmpl: Handle,
    ) -> Handle;
    fn DeviceIoControl(
        h: Handle,
        code: u32,
        inb: *const c_void,
        insz: u32,
        outb: *mut c_void,
        outsz: u32,
        ret: *mut u32,
        ov: *mut c_void,
    ) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn SetFileTime(h: Handle, c: *const u64, a: *const u64, w: *const u64) -> i32;
    fn GetFinalPathNameByHandleA(h: Handle, buf: *mut u8, n: u32, flags: u32) -> u32;
    fn GetFileInformationByHandle(h: Handle, info: *mut FileInfo) -> i32;
    fn WideCharToMultiByte(
        cp: u32,
        flags: u32,
        w: *const u16,
        wn: i32,
        s: *mut u8,
        sn: i32,
        def: *const u8,
        used: *mut i32,
    ) -> i32;
    fn MultiByteToWideChar(cp: u32, flags: u32, s: *const u8, sn: i32, w: *mut u16, wn: i32)
    -> i32;
    fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
    fn WriteConsoleW(h: Handle, buf: *const u16, n: u32, written: *mut u32, r: *mut c_void) -> i32;
    fn GetSystemTimePreciseAsFileTime(ft: *mut u64);
    fn Sleep(ms: u32);
    fn GetActiveProcessorCount(group: u16) -> u32;
    fn GetComputerNameExA(kind: u32, buf: *mut c_char, n: *mut u32) -> i32;
    fn GetVersionExA(info: *mut OsVersionInfo) -> i32;
    fn CreateProcessA(
        app: *const c_char,
        cmd: *mut u8,
        psa: *const c_void,
        tsa: *const c_void,
        inherit: i32,
        flags: u32,
        env: *const c_void,
        cwd: *const c_char,
        si: *const StartupInfo,
        pi: *mut ProcessInfo,
    ) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(h: Handle, code: *mut u32) -> i32;
    fn GetModuleFileNameA(module: Handle, buf: *mut c_char, n: u32) -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetUserNameA(buf: *mut c_char, n: *mut u32) -> i32;
}

// ============================================================================
// errno
// ============================================================================

pub unsafe fn __error() -> *mut c_int {
    unsafe { _errno() }
}

fn set_errno(e: c_int) {
    unsafe { *_errno() = e };
}

/// Map the last Win32 error to errno and return -1.
fn fail() -> c_int {
    set_errno(match unsafe { GetLastError() } {
        2 | 3 | 123 | 161 => ENOENT,
        5 | 32 => EACCES,
        80 | 183 => EEXIST,
        145 => ENOTEMPTY,
        267 => ENOTDIR,
        1314 => EPERM,
        _ => EINVAL,
    });
    -1
}

// ============================================================================
// Startup
// ============================================================================

static mut CONSOLE: [bool; 3] = [false; 3];

/// Put stdio in binary mode (no CRLF translation) and note which of
/// stdout/stderr are consoles; writes to those go out as UTF-16.
/// UCRT ends the process on a bad argument (such as fd -1) by default.
/// Do nothing instead, so the call fails with errno as POSIX expects.
extern "C" fn ignore_invalid_parameter(
    _: *const u16,
    _: *const u16,
    _: *const u16,
    _: c_uint,
    _: usize,
) {
}

pub fn init() {
    unsafe { _set_invalid_parameter_handler(Some(ignore_invalid_parameter)) };
    for fd in 0..3 {
        unsafe {
            _setmode(fd, O_BINARY);
            let mut m = 0;
            CONSOLE[fd as usize] = GetConsoleMode(_get_osfhandle(fd), &mut m) != 0;
        }
    }
}

// ============================================================================
// File descriptors
// ============================================================================

pub unsafe fn open(path: *const c_char, flags: c_int, mode: mode_t) -> c_int {
    if flags & O_DIRECTORY != 0 {
        return unsafe { opendir_fd(path) };
    }
    // POSIX 0o400/0o200 equal _S_IREAD/_S_IWRITE.
    unsafe { _open(path, flags | O_BINARY, (mode & 0o600) as c_int) }
}

pub unsafe fn read(fd: c_int, buf: *mut c_void, n: size_t) -> ssize_t {
    unsafe { _read(fd, buf, n.min(i32::MAX as usize) as c_uint) as ssize_t }
}

pub unsafe fn write(fd: c_int, buf: *const c_void, n: size_t) -> ssize_t {
    let n = n.min(i32::MAX as usize);
    if (fd == 1 || fd == 2) && unsafe { CONSOLE[fd as usize] } {
        return unsafe { write_console(fd, buf as *const u8, n) };
    }
    let r = unsafe { _write(fd, buf, n as c_uint) as ssize_t };
    // Windows has no SIGPIPE: end the process like the signal would, so
    // "yes | head" stops when head exits.
    if r < 0 && matches!(unsafe { GetLastError() }, 109 | 232) {
        unsafe { _exit(128 + 13) };
    }
    r
}

/// Only a real console is a terminal (UCRT _isatty also says yes for NUL).
pub unsafe fn isatty(fd: c_int) -> c_int {
    let mut mode = 0;
    (unsafe { GetConsoleMode(_get_osfhandle(fd), &mut mode) } != 0) as c_int
}

/// UTF-8 to the console as UTF-16, so output shows right in any code page.
unsafe fn write_console(fd: c_int, buf: *const u8, n: usize) -> ssize_t {
    let mut wbuf = [0u16; 2048];
    let mut done = 0;
    while done < n {
        let chunk = (n - done).min(wbuf.len());
        unsafe {
            let wn = MultiByteToWideChar(
                65001,
                0,
                buf.add(done),
                chunk as i32,
                wbuf.as_mut_ptr(),
                wbuf.len() as i32,
            );
            let mut w = 0;
            if wn <= 0
                || WriteConsoleW(
                    _get_osfhandle(fd),
                    wbuf.as_ptr(),
                    wn as u32,
                    &mut w,
                    null_mut(),
                ) == 0
            {
                return -1;
            }
        }
        done += chunk;
    }
    n as ssize_t
}

pub unsafe fn close(fd: c_int) -> c_int {
    if let Some(d) = dir_slot(fd) {
        unsafe { closedir(d) }
    } else {
        unsafe { _close(fd) }
    }
}

pub unsafe fn lseek(fd: c_int, off: off_t, whence: c_int) -> off_t {
    unsafe { _lseeki64(fd, off, whence) }
}

pub unsafe fn ftruncate(fd: c_int, len: off_t) -> c_int {
    let e = unsafe { _chsize_s(fd, len) };
    if e != 0 {
        set_errno(e);
        return -1;
    }
    0
}

pub unsafe fn truncate(path: *const c_char, len: off_t) -> c_int {
    let fd = unsafe { open(path, O_WRONLY, 0) };
    if fd < 0 {
        return -1;
    }
    let r = unsafe { ftruncate(fd, len) };
    unsafe { _close(fd) };
    r
}

pub unsafe fn fsync(fd: c_int) -> c_int {
    unsafe { _commit(fd) }
}

pub unsafe fn sync() {}

pub unsafe fn ttyname(fd: c_int) -> *mut c_char {
    if unsafe { isatty(fd) } != 0 {
        c"CON".as_ptr() as *mut c_char
    } else {
        null_mut()
    }
}

// ============================================================================
// stat
// ============================================================================

fn from_stat64(s: &Stat64, buf: &mut stat) {
    *buf = unsafe { core::mem::zeroed() };
    buf.st_dev = s.st_dev as u64;
    buf.st_nlink = 1;
    buf.st_mode = s.st_mode as mode_t;
    buf.st_rdev = s.st_rdev as u64;
    buf.st_size = s.st_size;
    buf.st_blksize = 4096;
    buf.st_blocks = (s.st_size + 4095) / 4096 * 8; // 512-byte units of 4 KiB clusters
    buf.st_atime = s.st_atime;
    buf.st_mtime = s.st_mtime;
    buf.st_ctime = s.st_ctime;
}

#[repr(C)]
struct AttrData {
    attrs: u32,
    times: [u32; 6], // creation, last access, last write FILETIMEs
    size_high: u32,
    size_low: u32,
}

/// BY_HANDLE_FILE_INFORMATION
#[repr(C)]
struct FileInfo {
    attrs: u32,
    times: [u32; 6],
    serial: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

/// FILETIME (100 ns ticks since 1601) as Unix seconds and nanoseconds.
fn unix_time(lo: u32, hi: u32) -> (i64, i64) {
    let t = (((hi as u64) << 32) | lo as u64) as i64 - 116_444_736_000_000_000;
    (t.div_euclid(10_000_000), t.rem_euclid(10_000_000) * 100)
}

/// The same rule as UCRT _stat: these extensions get the execute bits.
fn is_exe_name(p: &[u8]) -> bool {
    let n = p.len();
    if n < 4 || p[n - 4] != b'.' {
        return false;
    }
    let e = [p[n - 3] | 0x20, p[n - 2] | 0x20, p[n - 1] | 0x20];
    matches!(&e, b"exe" | b"com" | b"bat" | b"cmd")
}

/// Fill buf like UCRT _stat64 does, from the attributes, the three
/// FILETIMEs (creation, last access, last write) and the size.
fn fill_stat(p: &[u8], attrs: u32, t: &[u32; 6], size: u64, b: &mut stat) {
    let dir = attrs & ATTR_DIRECTORY != 0;
    let mut mode = if dir {
        S_IFDIR | 0o555
    } else {
        S_IFREG | 0o444
    };
    if attrs & ATTR_READONLY == 0 {
        mode |= 0o222;
    }
    if !dir && is_exe_name(p) {
        mode |= 0o111;
    }
    *b = unsafe { core::mem::zeroed() };
    b.st_nlink = 1;
    b.st_mode = mode;
    b.st_size = if dir { 0 } else { size as i64 };
    b.st_blksize = 4096;
    b.st_blocks = (b.st_size + 4095) / 4096 * 8; // 512-byte units of 4 KiB clusters
    (b.st_ctime, b.st_ctime_nsec) = unix_time(t[0], t[1]);
    (b.st_atime, b.st_atime_nsec) = unix_time(t[2], t[3]);
    (b.st_mtime, b.st_mtime_nsec) = unix_time(t[4], t[5]);
}

/// stat through a file handle: follows links and gives the real device
/// (volume serial), inode (file index) and link count.
pub unsafe fn stat(path: *const c_char, buf: *mut stat) -> c_int {
    let h = unsafe { CreateFileA(path, 0x80, 7, null(), 3, 0x0200_0000, 0) };
    if h == INVALID_HANDLE {
        return fail();
    }
    let mut i: FileInfo = unsafe { core::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(h, &mut i) } != 0;
    if !ok {
        fail();
    }
    unsafe { CloseHandle(h) };
    if !ok {
        return -1;
    }
    let p = unsafe { core::ffi::CStr::from_ptr(path) }.to_bytes();
    let size = ((i.size_high as u64) << 32) | i.size_low as u64;
    let b = unsafe { &mut *buf };
    fill_stat(p, i.attrs, &i.times, size, b);
    b.st_dev = i.serial as u64;
    b.st_ino = ((i.index_high as u64) << 32) | i.index_low as u64;
    b.st_nlink = i.links as u64;
    0
}

pub unsafe fn fstat(fd: c_int, buf: *mut stat) -> c_int {
    let mut s: Stat64 = unsafe { core::mem::zeroed() };
    if unsafe { _fstat64(fd, &mut s) } != 0 {
        return -1;
    }
    from_stat64(&s, unsafe { &mut *buf });
    0
}

/// True when the path is a symbolic link or a junction.
unsafe fn is_link(path: *const c_char) -> bool {
    let mut fd: FindData = unsafe { core::mem::zeroed() };
    let h = unsafe { FindFirstFileA(path, &mut fd) };
    if h == INVALID_HANDLE {
        return false;
    }
    unsafe { FindClose(h) };
    fd.reparse_tag == TAG_SYMLINK || fd.reparse_tag == TAG_MOUNT_POINT
}

/// lstat from one GetFileAttributesExA call: no file handle is opened, so a
/// tree walk stays fast. st_dev, st_ino and st_nlink are not known here.
pub unsafe fn lstat(path: *const c_char, buf: *mut stat) -> c_int {
    let p = unsafe { core::ffi::CStr::from_ptr(path) }.to_bytes();
    if let Some(m) = cached(p) {
        let b = unsafe { &mut *buf };
        fill_stat(p, m.attrs, &m.times, m.size, b);
        if m.attrs & ATTR_REPARSE != 0 && (m.tag == TAG_SYMLINK || m.tag == TAG_MOUNT_POINT) {
            b.st_mode = S_IFLNK | 0o777;
            b.st_size = 0;
            b.st_blocks = 0;
        }
        return 0;
    }
    let mut a: AttrData = unsafe { core::mem::zeroed() };
    if unsafe { GetFileAttributesExA(path, 0, &mut a) } == 0 {
        return fail();
    }
    let p = unsafe { core::ffi::CStr::from_ptr(path) }.to_bytes();
    let size = ((a.size_high as u64) << 32) | a.size_low as u64;
    let b = unsafe { &mut *buf };
    fill_stat(p, a.attrs, &a.times, size, b);
    if a.attrs & ATTR_REPARSE != 0 && unsafe { is_link(path) } {
        b.st_mode = S_IFLNK | 0o777;
        b.st_size = 0;
        b.st_blocks = 0;
    }
    0
}

pub unsafe fn access(path: *const c_char, mode: c_int) -> c_int {
    // UCRT rejects X_OK; treat it as "exists".
    unsafe { _access(path, mode & (R_OK | W_OK)) }
}

pub unsafe fn chmod(path: *const c_char, mode: mode_t) -> c_int {
    let m = if mode & S_IWUSR != 0 { 0x180 } else { 0x100 };
    unsafe { _chmod(path, m) }
}

pub unsafe fn chown(_path: *const c_char, _uid: uid_t, _gid: gid_t) -> c_int {
    0
}

/// Set the access and modification times to the microsecond.
pub unsafe fn utimes(path: *const c_char, tv: *const timeval) -> c_int {
    let mut now = timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    let t = if tv.is_null() {
        unsafe { gettimeofday(&mut now, null_mut()) };
        [now; 2]
    } else {
        unsafe { [*tv, *tv.add(1)] }
    };
    // Unix microseconds -> FILETIME (100 ns ticks since 1601).
    let ft =
        |t: &timeval| (t.tv_sec * 10_000_000 + t.tv_usec * 10 + 116_444_736_000_000_000) as u64;
    let (a, m) = (ft(&t[0]), ft(&t[1]));
    let h = unsafe { CreateFileA(path, 0x100, 7, null(), 3, 0x0200_0000, 0) };
    if h == INVALID_HANDLE {
        return fail();
    }
    let ok = unsafe { SetFileTime(h, null(), &a, &m) } != 0;
    if !ok {
        fail();
    }
    unsafe { CloseHandle(h) };
    if ok { 0 } else { -1 }
}

// ============================================================================
// Paths
// ============================================================================

pub unsafe fn mkdir(path: *const c_char, _mode: mode_t) -> c_int {
    if unsafe { CreateDirectoryA(path, null()) } == 0 {
        return fail();
    }
    0
}

pub unsafe fn rmdir(path: *const c_char) -> c_int {
    if unsafe { RemoveDirectoryA(path) } == 0 {
        return fail();
    }
    0
}

pub unsafe fn unlink(path: *const c_char) -> c_int {
    unsafe {
        let attrs = GetFileAttributesA(path);
        if attrs != INVALID_ATTRS && attrs & ATTR_DIRECTORY != 0 {
            // A directory symlink or junction is removed as a directory.
            if attrs & ATTR_REPARSE != 0 && RemoveDirectoryA(path) != 0 {
                return 0;
            }
            set_errno(EISDIR);
            return -1;
        }
        if DeleteFileA(path) != 0 {
            return 0;
        }
        // POSIX lets you remove a read-only file from a writable directory.
        if attrs != INVALID_ATTRS && attrs & ATTR_READONLY != 0 {
            SetFileAttributesA(path, attrs & !ATTR_READONLY);
            if DeleteFileA(path) != 0 {
                return 0;
            }
        }
    }
    fail()
}

pub unsafe fn rename(old: *const c_char, new: *const c_char) -> c_int {
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED
    if unsafe { MoveFileExA(old, new, 3) } == 0 {
        return fail();
    }
    0
}

pub unsafe fn link(old: *const c_char, new: *const c_char) -> c_int {
    if unsafe { CreateHardLinkA(new, old, null()) } == 0 {
        return fail();
    }
    0
}

pub unsafe fn symlink(target: *const c_char, linkpath: *const c_char) -> c_int {
    // Windows link targets need backslashes.
    let mut t = [0u8; PATH_MAX];
    let mut i = 0;
    unsafe {
        while *target.add(i) != 0 && i < PATH_MAX - 1 {
            let c = *target.add(i) as u8;
            t[i] = if c == b'/' { b'\\' } else { c };
            i += 1;
        }
    }
    let attrs = unsafe { GetFileAttributesA(target) };
    let dir = attrs != INVALID_ATTRS && attrs & ATTR_DIRECTORY != 0;
    // SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE (needs Developer Mode or admin)
    let flags = 2 | dir as u32;
    if unsafe { CreateSymbolicLinkA(linkpath, t.as_ptr() as *const c_char, flags) } == 0 {
        return fail();
    }
    0
}

/// Read the print name of a symlink or junction.
pub unsafe fn readlink(path: *const c_char, buf: *mut c_char, n: size_t) -> ssize_t {
    // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING, share all
    let h = unsafe { CreateFileA(path, 0, 7, null(), 3, 0x0220_0000, 0) };
    if h == INVALID_HANDLE {
        return fail() as ssize_t;
    }
    let mut rb = [0u32; 4096]; // 16 KiB, the largest reparse buffer
    let mut got = 0;
    // FSCTL_GET_REPARSE_POINT
    let ok = unsafe {
        DeviceIoControl(
            h,
            0x0009_00A8,
            null(),
            0,
            rb.as_mut_ptr() as *mut c_void,
            16384,
            &mut got,
            null_mut(),
        )
    };
    unsafe { CloseHandle(h) };
    if ok == 0 {
        set_errno(EINVAL);
        return -1;
    }
    let tag = rb[0];
    // Header: tag(4) len(2) res(2) subst_off(2) subst_len(2) print_off(2) print_len(2)
    // then flags(4) for symlinks only, then the UTF-16 path buffer.
    let bytes = rb.as_ptr() as *const u8;
    let field =
        |i: usize| unsafe { (bytes.add(8 + 2 * i) as *const u16).read_unaligned() } as usize;
    let base = match tag {
        TAG_SYMLINK => 20,
        TAG_MOUNT_POINT => 16,
        _ => {
            set_errno(EINVAL);
            return -1;
        }
    };
    let (off, len) = if field(3) != 0 {
        (field(2), field(3))
    } else {
        (field(0), field(1))
    };
    let w = unsafe { bytes.add(base + off) as *const u16 };
    let r = unsafe {
        WideCharToMultiByte(
            65001,
            0,
            w,
            (len / 2) as i32,
            buf as *mut u8,
            n as i32,
            null(),
            null_mut(),
        )
    };
    if r <= 0 {
        return fail() as ssize_t;
    }
    r as ssize_t
}

/// The absolute path with links resolved.
pub unsafe fn realpath(path: *const c_char, resolved: *mut c_char) -> *mut c_char {
    let h = unsafe { CreateFileA(path, 0, 7, null(), 3, 0x0200_0000, 0) };
    if h == INVALID_HANDLE {
        fail();
        return null_mut();
    }
    let mut full = [0u8; PATH_MAX];
    let n = unsafe { GetFinalPathNameByHandleA(h, full.as_mut_ptr(), PATH_MAX as u32, 0) } as usize;
    unsafe { CloseHandle(h) };
    if n == 0 || n >= PATH_MAX {
        set_errno(ENAMETOOLONG);
        return null_mut();
    }
    // "\\\\?\\C:\\x" -> "C:\\x", "\\\\?\\UNC\\s\\x" -> "\\\\s\\x"
    let p = &full[..n];
    let (skip, unc) = if p.starts_with(b"\\\\?\\UNC\\") {
        (7, true)
    } else if p.starts_with(b"\\\\?\\") {
        (4, false)
    } else {
        (0, false)
    };
    let out = if resolved.is_null() {
        unsafe { malloc(PATH_MAX) as *mut c_char }
    } else {
        resolved
    };
    if out.is_null() {
        set_errno(ENOMEM);
        return null_mut();
    }
    let mut o = 0;
    if unc {
        unsafe { *out = b'\\' as c_char };
        o = 1;
    }
    for &c in &p[skip..] {
        unsafe { *out.add(o) = c as c_char };
        o += 1;
    }
    unsafe { *out.add(o) = 0 };
    out
}

pub unsafe fn getcwd(buf: *mut c_char, n: size_t) -> *mut c_char {
    unsafe { _getcwd(buf, n as c_int) }
}

// ============================================================================
// Directories: opendir/readdir and the getdents64 syscall used by applets
// ============================================================================

pub struct DIR {
    h: Handle,
    pending: bool,
    data: FindData,
    ent: dirent64,
    path: [u8; PATH_MAX],
    path_len: usize,
    batch: Batch,
}

/// The entries of the last getdents64 call, kept so that lstat() of
/// "dir/name" right after it needs no file system call.
const BATCH_MAX: usize = 256;
struct Batch {
    n: usize,
    used: usize,
    meta: [Meta; BATCH_MAX],
    names: [u8; 8192],
}

struct Meta {
    attrs: u32,
    times: [u32; 6],
    size: u64,
    tag: u32,
    off: u16,
    len: u16,
}

impl Batch {
    /// Keep one entry; false when there is no room.
    fn push(&mut self, f: &FindData, len: usize) -> bool {
        if self.n == BATCH_MAX || self.used + len > self.names.len() {
            return false;
        }
        self.names[self.used..self.used + len].copy_from_slice(&f.name[..len]);
        self.meta[self.n] = Meta {
            attrs: f.attrs,
            times: f.times,
            size: ((f.size_high as u64) << 32) | f.size_low as u64,
            tag: f.reparse_tag,
            off: self.used as u16,
            len: len as u16,
        };
        self.n += 1;
        self.used += len;
        true
    }
}

fn trim_sep(mut p: &[u8]) -> &[u8] {
    while p.len() > 1 && matches!(p[p.len() - 1], b'/' | b'\\') {
        p = &p[..p.len() - 1];
    }
    p
}

/// Find "dir/name" in the last batch of an open directory.
fn cached(path: &[u8]) -> Option<&'static Meta> {
    let cut = path.iter().rposition(|&c| c == b'/' || c == b'\\')?;
    let (dir, name) = (trim_sep(&path[..=cut]), &path[cut + 1..]);
    let dirs = unsafe { &*core::ptr::addr_of!(DIRS) };
    for &d in dirs.iter().filter(|d| !d.is_null()) {
        let d = unsafe { &*d };
        if trim_sep(&d.path[..d.path_len]) != dir {
            continue;
        }
        let b = &d.batch;
        return b.meta[..b.n]
            .iter()
            .find(|m| &b.names[m.off as usize..(m.off + m.len) as usize] == name);
    }
    None
}

const MAX_DIRS: usize = 64;
const DIRFD_BASE: c_int = 0x4000_0000;
static mut DIRS: [*mut DIR; MAX_DIRS] = [null_mut(); MAX_DIRS];

fn dir_slot(fd: c_int) -> Option<*mut DIR> {
    let i = fd.wrapping_sub(DIRFD_BASE);
    if (0..MAX_DIRS as c_int).contains(&i) {
        let d = unsafe { DIRS[i as usize] };
        if !d.is_null() {
            return Some(d);
        }
    }
    None
}

pub unsafe fn opendir(path: *const c_char) -> *mut DIR {
    let mut pat = [0u8; PATH_MAX];
    let mut i = 0;
    unsafe {
        while *path.add(i) != 0 && i < PATH_MAX - 3 {
            pat[i] = *path.add(i) as u8;
            i += 1;
        }
    }
    if i > 0 && pat[i - 1] != b'/' && pat[i - 1] != b'\\' {
        pat[i] = b'\\';
        i += 1;
    }
    pat[i] = b'*';
    let d = unsafe { malloc(core::mem::size_of::<DIR>()) } as *mut DIR;
    if d.is_null() {
        set_errno(ENOMEM);
        return null_mut();
    }
    let h = unsafe { FindFirstFileA(pat.as_ptr() as *const c_char, &mut (*d).data) };
    if h == INVALID_HANDLE {
        unsafe { free(d as *mut c_void) };
        fail();
        return null_mut();
    }
    let dd = unsafe { &mut *d };
    dd.h = h;
    dd.pending = true;
    dd.path[..i].copy_from_slice(&pat[..i]);
    dd.path_len = i;
    dd.batch.n = 0;
    dd.batch.used = 0;
    d
}

/// Next entry, or None at the end. Fills d.ent.
unsafe fn next_entry(d: *mut DIR) -> Option<usize> {
    let d = unsafe { &mut *d };
    if !d.pending {
        return None;
    }
    let f = &d.data;
    let mut len = 0;
    while len < 255 && f.name[len] != 0 {
        d.ent.d_name[len] = f.name[len] as c_char;
        len += 1;
    }
    d.ent.d_name[len] = 0;
    d.ent.d_ino = 1;
    d.ent.d_type = if f.attrs & ATTR_REPARSE != 0
        && (f.reparse_tag == TAG_SYMLINK || f.reparse_tag == TAG_MOUNT_POINT)
    {
        DT_LNK
    } else if f.attrs & ATTR_DIRECTORY != 0 {
        DT_DIR
    } else {
        DT_REG
    };
    d.pending = unsafe { FindNextFileA(d.h, &mut d.data) } != 0;
    Some(len)
}

pub unsafe fn readdir(d: *mut DIR) -> *mut dirent {
    match unsafe { next_entry(d) } {
        Some(_) => unsafe { &mut (*d).ent },
        None => null_mut(),
    }
}

pub unsafe fn closedir(d: *mut DIR) -> c_int {
    unsafe {
        for slot in (*core::ptr::addr_of_mut!(DIRS)).iter_mut() {
            if *slot == d {
                *slot = null_mut();
            }
        }
        FindClose((*d).h);
        free(d as *mut c_void);
    }
    0
}

/// open(path, O_DIRECTORY): a fake fd that getdents64 and close understand.
unsafe fn opendir_fd(path: *const c_char) -> c_int {
    let dirs = unsafe { &mut *core::ptr::addr_of_mut!(DIRS) };
    let Some(i) = dirs.iter().position(|d| d.is_null()) else {
        set_errno(EMFILE);
        return -1;
    };
    let d = unsafe { opendir(path) };
    if d.is_null() {
        return -1;
    }
    dirs[i] = d;
    DIRFD_BASE + i as c_int
}

/// syscall(SYS_getdents64, fd, buf, len): the only syscall applets need here.
pub unsafe fn syscall(num: c_long, fd: c_int, buf: *mut u8, len: usize) -> c_long {
    let Some(d) = dir_slot(fd) else {
        set_errno(if num == SYS_getdents64 { EBADF } else { ENOSYS });
        return -1;
    };
    const HDR: usize = core::mem::offset_of!(dirent64, d_name);
    let mut off = 0;
    unsafe {
        (*d).batch.n = 0;
        (*d).batch.used = 0;
        // next_entry() clears pending at the end of the directory.
        loop {
            if !(*d).pending {
                break;
            }
            let f = &(*d).data;
            let n = f.name.iter().position(|&c| c == 0).unwrap_or(255).min(255);
            let need = (HDR + n + 1 + 7) & !7;
            if off + need > len || !(*d).batch.push(f, n) {
                break;
            }
            let Some(n) = next_entry(d) else { break };
            let e = buf.add(off) as *mut dirent64;
            core::ptr::copy_nonoverlapping(
                &(*d).ent as *const dirent64 as *const u8,
                e as *mut u8,
                HDR + n + 1,
            );
            (*e).d_reclen = need as u16;
            off += need;
        }
    }
    off as c_long
}

// ============================================================================
// Time
// ============================================================================

pub unsafe fn gettimeofday(tv: *mut timeval, _tz: *mut c_void) -> c_int {
    let mut ft = 0u64;
    unsafe { GetSystemTimePreciseAsFileTime(&mut ft) };
    let us = (ft - 116_444_736_000_000_000) / 10;
    unsafe {
        (*tv).tv_sec = (us / 1_000_000) as i64;
        (*tv).tv_usec = (us % 1_000_000) as i64;
    }
    0
}

pub unsafe fn localtime(t: *const time_t) -> *mut tm {
    unsafe { _localtime64(t) }
}

pub unsafe fn gmtime(t: *const time_t) -> *mut tm {
    unsafe { _gmtime64(t) }
}

pub unsafe fn localtime_r(t: *const time_t, out: *mut tm) -> *mut tm {
    if unsafe { _localtime64_s(out, t) } != 0 {
        null_mut()
    } else {
        out
    }
}

pub unsafe fn gmtime_r(t: *const time_t, out: *mut tm) -> *mut tm {
    if unsafe { _gmtime64_s(out, t) } != 0 {
        null_mut()
    } else {
        out
    }
}

pub unsafe fn mktime(t: *mut tm) -> time_t {
    unsafe { _mktime64(t) }
}

pub unsafe fn sleep(secs: c_uint) -> c_uint {
    unsafe { Sleep(secs.saturating_mul(1000)) };
    0
}

pub unsafe fn usleep(us: c_uint) -> c_int {
    unsafe { Sleep(us / 1000) };
    0
}

pub unsafe fn nanosleep(req: *const timespec, _rem: *mut timespec) -> c_int {
    let ms = unsafe { (*req).tv_sec as u64 * 1000 + (*req).tv_nsec as u64 / 1_000_000 };
    unsafe { Sleep(ms.min(u32::MAX as u64 - 1) as u32) };
    0
}

// ============================================================================
// System information
// ============================================================================

pub unsafe fn sysconf(name: c_int) -> c_long {
    match name {
        // ALL_PROCESSOR_GROUPS
        _SC_NPROCESSORS_CONF | _SC_NPROCESSORS_ONLN => unsafe {
            GetActiveProcessorCount(0xFFFF) as c_long
        },
        _ => {
            set_errno(EINVAL);
            -1
        }
    }
}

pub unsafe fn gethostname(buf: *mut c_char, n: size_t) -> c_int {
    let mut size = n as u32;
    // ComputerNameDnsHostname
    if unsafe { GetComputerNameExA(1, buf, &mut size) } == 0 {
        return fail();
    }
    0
}

pub unsafe fn sethostname(_name: *const c_char, _n: size_t) -> c_int {
    set_errno(EPERM);
    -1
}

#[repr(C)]
struct OsVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u8; 128],
}

fn put(dst: &mut [c_char; 65], parts: &[&[u8]]) {
    let mut i = 0;
    for p in parts {
        for &c in *p {
            if i < 64 {
                dst[i] = c as c_char;
                i += 1;
            }
        }
    }
    dst[i] = 0;
}

fn num(mut n: u32, buf: &mut [u8; 10]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &buf[i..];
        }
    }
}

pub unsafe fn uname(u: *mut utsname) -> c_int {
    let u = unsafe { &mut *u };
    *u = unsafe { core::mem::zeroed() };
    let mut v: OsVersionInfo = unsafe { core::mem::zeroed() };
    v.size = core::mem::size_of::<OsVersionInfo>() as u32;
    unsafe { GetVersionExA(&mut v) };
    let (mut a, mut b, mut c) = ([0u8; 10], [0u8; 10], [0u8; 10]);
    put(&mut u.sysname, &[b"Windows_NT"]);
    unsafe { gethostname(u.nodename.as_mut_ptr(), 65) };
    put(
        &mut u.release,
        &[num(v.major, &mut a), b".", num(v.minor, &mut b)],
    );
    put(&mut u.version, &[num(v.build, &mut c)]);
    #[cfg(target_arch = "x86_64")]
    put(&mut u.machine, &[b"x86_64"]);
    #[cfg(target_arch = "aarch64")]
    put(&mut u.machine, &[b"aarch64"]);
    #[cfg(target_arch = "x86")]
    put(&mut u.machine, &[b"i686"]);
    0
}

/// Path of the running executable (the /proc/self/exe of Windows).
pub unsafe fn exe_path(buf: *mut c_char, n: u32) -> isize {
    let r = unsafe { GetModuleFileNameA(0, buf, n) };
    if r == 0 || r >= n {
        fail() as isize
    } else {
        r as isize
    }
}

pub unsafe fn getuid() -> uid_t {
    0
}
pub unsafe fn geteuid() -> uid_t {
    0
}
pub unsafe fn getgid() -> gid_t {
    0
}
pub unsafe fn getegid() -> gid_t {
    0
}
pub unsafe fn getppid() -> pid_t {
    0
}

static mut PW_NAME: [c_char; 257] = [0; 257];
static mut PW: passwd = passwd {
    pw_name: null_mut(),
    pw_passwd: null_mut(),
    pw_uid: 0,
    pw_gid: 0,
    pw_gecos: null_mut(),
    pw_dir: null_mut(),
    pw_shell: null_mut(),
};

/// The current user, whatever the uid.
pub unsafe fn getpwuid(_uid: uid_t) -> *mut passwd {
    unsafe {
        let name = &mut *core::ptr::addr_of_mut!(PW_NAME);
        let mut n = name.len() as u32;
        if GetUserNameA(name.as_mut_ptr(), &mut n) == 0 {
            return null_mut();
        }
        let pw = &mut *core::ptr::addr_of_mut!(PW);
        pw.pw_name = name.as_mut_ptr();
        pw.pw_passwd = c"x".as_ptr() as *mut c_char;
        pw.pw_gecos = c"".as_ptr() as *mut c_char;
        pw.pw_dir = getenv(c"USERPROFILE".as_ptr());
        pw.pw_shell = c"".as_ptr() as *mut c_char;
        pw
    }
}

// ============================================================================
// Environment
// ============================================================================

pub unsafe fn setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int {
    unsafe {
        if overwrite == 0 && !getenv(name).is_null() {
            return 0;
        }
        if _putenv_s(name, value) != 0 { -1 } else { 0 }
    }
}

pub unsafe fn unsetenv(name: *const c_char) -> c_int {
    unsafe {
        if _putenv_s(name, c"".as_ptr()) != 0 {
            -1
        } else {
            0
        }
    }
}

/// The live environment block (UCRT keeps it behind __p__environ).
pub unsafe fn environ() -> *const *const c_char {
    unsafe { *__p__environ() as *const *const c_char }
}

pub unsafe fn clearenv() -> c_int {
    let mut name = [0u8; 1024];
    loop {
        let env = unsafe { *__p__environ() };
        if env.is_null() {
            return 0;
        }
        // Skip the hidden "=C:=..." entries; they cannot be unset this way.
        let mut i = 0;
        let mut e = unsafe { *env };
        while !e.is_null() && unsafe { *e } == b'=' as c_char {
            i += 1;
            e = unsafe { *env.add(i) };
        }
        if e.is_null() {
            return 0;
        }
        let mut n = 0;
        while n < name.len() - 1
            && unsafe { *e.add(n) } != 0
            && unsafe { *e.add(n) } != b'=' as c_char
        {
            name[n] = unsafe { *e.add(n) } as u8;
            n += 1;
        }
        name[n] = 0;
        if unsafe { unsetenv(name.as_ptr() as *const c_char) } != 0 {
            return -1;
        }
    }
}

// ============================================================================
// Processes
// ============================================================================

pub unsafe fn fork() -> pid_t {
    set_errno(ENOSYS);
    -1
}

pub unsafe fn kill(_pid: pid_t, _sig: c_int) -> c_int {
    set_errno(ENOSYS);
    -1
}

pub unsafe fn wait(_status: *mut c_int) -> pid_t {
    set_errno(ECHILD);
    -1
}

pub unsafe fn waitpid(_pid: pid_t, _status: *mut c_int, _options: c_int) -> pid_t {
    set_errno(ECHILD);
    -1
}

#[repr(C)]
struct StartupInfo {
    cb: u32,
    reserved: *const c_char,
    desktop: *const c_char,
    title: *const c_char,
    pos: [u32; 7],
    flags: u32,
    show: u16,
    reserved2: u16,
    reserved3: *const u8,
    stdin: Handle,
    stdout: Handle,
    stderr: Handle,
}

#[repr(C)]
struct ProcessInfo {
    process: Handle,
    thread: Handle,
    pid: u32,
    tid: u32,
}

/// Run argv (NULL-terminated) with our stdio and wait.
/// Returns the exit code (clamped to 0..=255), or -1 with errno set if it
/// cannot start. Replaces fork+exec+wait.
pub unsafe fn spawn_wait(argv: *const *const c_char) -> c_int {
    // Build a command line that CommandLineToArgvW / the CRT splits back to argv.
    let mut cmd = [0u8; 32768];
    let mut n = 0;
    let mut push = |c: u8| {
        if n < cmd.len() - 1 {
            cmd[n] = c;
            n += 1;
        }
    };
    let mut i = 0;
    unsafe {
        while !(*argv.add(i)).is_null() {
            let a = *argv.add(i);
            let len = strlen(a);
            let s = core::slice::from_raw_parts(a as *const u8, len);
            if i > 0 {
                push(b' ');
            }
            let quote = s.is_empty() || s.iter().any(|&c| c == b' ' || c == b'\t' || c == b'"');
            if quote {
                push(b'"');
            }
            let mut slashes = 0;
            for &c in s {
                if c == b'\\' {
                    slashes += 1;
                } else {
                    if c == b'"' {
                        for _ in 0..=slashes {
                            push(b'\\');
                        }
                    }
                    slashes = 0;
                }
                push(c);
            }
            if quote {
                for _ in 0..slashes {
                    push(b'\\');
                }
                push(b'"');
            }
            i += 1;
        }
    }
    let mut si: StartupInfo = unsafe { core::mem::zeroed() };
    si.cb = core::mem::size_of::<StartupInfo>() as u32;
    si.flags = 0x100; // STARTF_USESTDHANDLES
    unsafe {
        si.stdin = _get_osfhandle(0);
        si.stdout = _get_osfhandle(1);
        si.stderr = _get_osfhandle(2);
    }
    let mut pi: ProcessInfo = unsafe { core::mem::zeroed() };
    if unsafe {
        CreateProcessA(
            null(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            0,
            null(),
            null(),
            &si,
            &mut pi,
        )
    } == 0
    {
        return fail();
    }
    let mut code = 0u32;
    unsafe {
        WaitForSingleObject(pi.process, u32::MAX);
        GetExitCodeProcess(pi.process, &mut code);
        CloseHandle(pi.process);
        CloseHandle(pi.thread);
    }
    code.min(255) as c_int
}
