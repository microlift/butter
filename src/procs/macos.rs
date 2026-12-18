//! Processes as libproc and `sysctl` describe them.
//!
//! macOS has no pidfds, so signals are sent after checking the start time,
//! accepting the small race between the two.

use std::ffi::{CStr, c_int, c_void};
use std::io;
use std::mem::{MaybeUninit, size_of};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{Id, Stat};

/// `e_tdev` when a process has no controlling terminal.
const NO_DEVICE: u32 = u32::MAX;
const MICROS_PER_SECOND: u64 = 1_000_000;
/// Processes started between counting and listing them.
const PID_HEADROOM: usize = 64;

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = size_of::<libc::proc_bsdinfo>() as c_int;
    // SAFETY: the buffer is as large as we say it is.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast::<c_void>(),
            size,
        )
    };
    // SAFETY: a full answer filled the whole struct.
    (written == size).then(|| unsafe { info.assume_init() })
}

fn state(status: u32) -> char {
    match status {
        libc::SRUN | libc::SIDL => 'R',
        libc::SSLEEP => 'S',
        libc::SSTOP => 'T',
        libc::SZOMB => 'Z',
        _ => '?',
    }
}

pub fn stat(pid: i32) -> Option<Stat> {
    let info = bsd_info(pid)?;
    // pbi_name is the longer name; pbi_comm is cut at 16 bytes.
    let name = if info.pbi_name[0] != 0 {
        &info.pbi_name[..]
    } else {
        &info.pbi_comm[..]
    };
    // SAFETY: the kernel terminates the name, and the slice is zeroed past it.
    let comm = unsafe { CStr::from_ptr(name.as_ptr()) };
    Some(Stat {
        pid,
        comm: comm.to_string_lossy().into_owned(),
        state: state(info.pbi_status),
        ppid: info.pbi_ppid as i32,
        start: info.pbi_start_tvsec * MICROS_PER_SECOND + info.pbi_start_tvusec,
    })
}

pub(super) fn pids() -> Vec<i32> {
    // SAFETY: a null buffer asks for the count.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let mut pids = vec![0i32; count + PID_HEADROOM];
    let bytes = (pids.len() * size_of::<i32>()) as c_int;
    // SAFETY: the buffer holds `bytes` bytes.
    let found = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(found).unwrap_or(0));
    pids.retain(|pid| *pid > 0);
    pids
}

/// A process's arguments, empty for the dead and those we may not read.
pub fn cmdline(pid: i32) -> Vec<String> {
    procargs(pid)
        .map(|bytes| parse_procargs(&bytes))
        .unwrap_or_default()
}

fn procargs(pid: i32) -> Option<Vec<u8>> {
    let mut max: c_int = 0;
    let mut len = size_of::<c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: the out-pointers are valid for their stated sizes.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            (&mut max as *mut c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        return None;
    }
    let mut buf = vec![0u8; usize::try_from(max).ok()?];
    let mut len = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: the buffer holds `len` bytes.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

/// `KERN_PROCARGS2` gives argc, the executable's path, padding NULs, then
/// the arguments and the environment.
fn parse_procargs(bytes: &[u8]) -> Vec<String> {
    let Some((argc, rest)) = bytes.split_first_chunk::<{ size_of::<c_int>() }>() else {
        return Vec::new();
    };
    let argc = usize::try_from(c_int::from_ne_bytes(*argc)).unwrap_or(0);
    let Some(path_end) = rest.iter().position(|b| *b == 0) else {
        return Vec::new();
    };
    let args = &rest[path_end..];
    let Some(args_start) = args.iter().position(|b| *b != 0) else {
        return Vec::new();
    };
    args[args_start..]
        .split(|b| *b == 0)
        .take(argc)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// The process's controlling terminal, if any.
pub fn terminal(pid: i32) -> Option<PathBuf> {
    let device = bsd_info(pid)?.e_tdev;
    if device == NO_DEVICE {
        return None;
    }
    // SAFETY: devname returns a static buffer or null.
    let name = unsafe { libc::devname(device as libc::dev_t, libc::S_IFCHR) };
    if name.is_null() {
        return None;
    }
    // SAFETY: checked for null above; the name is terminated.
    let name = unsafe { CStr::from_ptr(name) };
    Some(Path::new("/dev").join(name.to_str().ok()?))
}

/// Whether the terminal at `pts` controls the process. macOS cannot tell
/// cheaply which files another process has open, so this stands in for it.
pub fn uses_terminal(pid: i32, pts: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(pts) else {
        return false;
    };
    meta.file_type().is_char_device()
        && bsd_info(pid).is_some_and(|info| info.e_tdev == meta.rdev() as u32)
}

/// Send `signal` to `id`, unless its pid now belongs to someone else.
pub fn send(id: Id, signal: i32) -> io::Result<()> {
    super::check_and_kill(id, signal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arguments_after_the_executable_path() {
        let mut bytes = 2i32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/bin/sleep\0\0\0\0sleep\x0030\0HOME=/x\0");
        assert_eq!(parse_procargs(&bytes), ["sleep", "30"]);
        assert!(parse_procargs(b"").is_empty());
    }

    #[test]
    fn lists_this_process() {
        assert!(pids().contains(&(std::process::id() as i32)));
    }
}
