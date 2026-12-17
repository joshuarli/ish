//! Unix process and descriptor operations backed by rustix, with libc at fork,
//! exec, child exit, and raw descriptor boundaries that must accept closed descriptors.

use std::ffi::c_void;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};

pub use libc::{execve, fork};

use rustix::fs::{Mode, OFlags};

pub fn set_foreground_group(terminal_fd: RawFd, pgid: i32) -> std::io::Result<()> {
    // SAFETY: tcsetpgrp accepts a raw descriptor, including a standard input explicitly closed by shell redirection.
    if unsafe { libc::tcsetpgrp(terminal_fd, pgid) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Become a session leader with `terminal_fd` as the controlling terminal.
/// For a forked foreground child that must own its terminal instead of
/// sharing the shell's session. The parent must not touch process groups
/// across the session boundary.
pub fn claim_ctty(terminal_fd: RawFd) -> std::io::Result<()> {
    rustix::process::setsid().map(|_| ()).map_err(std::io::Error::from)?;
    // SAFETY: terminal_fd names an open terminal, and the caller is a session
    // leader without a controlling terminal after setsid.
    rustix::process::ioctl_tiocsctty(unsafe { BorrowedFd::borrow_raw(terminal_fd) })
        .map_err(std::io::Error::from)?;
    set_foreground_group(terminal_fd, rustix::process::getpid().as_raw_pid())
}


pub fn pipe_owned() -> std::io::Result<(OwnedFd, OwnedFd)> {
    #[cfg(target_vendor = "apple")]
    let (read, write) = {
        let (read, write) = rustix::pipe::pipe()?;
        rustix::io::fcntl_setfd(&read, rustix::io::FdFlags::CLOEXEC)?;
        rustix::io::fcntl_setfd(&write, rustix::io::FdFlags::CLOEXEC)?;
        (read, write)
    };
    #[cfg(not(target_vendor = "apple"))]
    let (read, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    let read = if read.as_raw_fd() < 3 { duplicate_fd_above(read.as_raw_fd(), 3)? } else { read };
    let write = if write.as_raw_fd() < 3 { duplicate_fd_above(write.as_raw_fd(), 3)? } else { write };
    Ok((read, write))
}

pub fn heredoc_file(temporary_directory: &std::path::Path) -> std::io::Result<std::fs::File> {
    #[cfg(target_os = "linux")]
    {
        let _ = temporary_directory;
        rustix::fs::memfd_create("epsh-heredoc", rustix::fs::MemfdFlags::CLOEXEC)
            .map(std::fs::File::from).map_err(Into::into)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
        let directory = temporary_directory;
        for _ in 0..128 {
            let path = directory.join(format!("epsh-heredoc-{}-{}", std::process::id(), NEXT_FILE.fetch_add(1, Ordering::Relaxed)));
            match std::fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path) {
                Ok(file) => {
                    std::fs::remove_file(path)?;
                    return Ok(file);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "cannot allocate heredoc storage"))
    }
}

/// Close a descriptor, accepting EBADF for shell redirections that close an already-closed fd.
pub fn close(fd: RawFd) -> std::io::Result<()> {
    // SAFETY: libc close accepts any raw descriptor value and closes only the descriptor named by fd.
    // rustix's raw close assumes fd is valid and panics on EBADF, which shell close redirections allow.
    let result = unsafe { libc::close(fd) };
    if result == 0 {
        return Ok(());
    }

    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EBADF) {
        Ok(())
    } else {
        Err(error)
    }
}

/// Read up to `len` bytes from `fd` into `buf`. Returns bytes read (>= 0)
/// or -1 on error. Mirrors libc `read`.
pub fn read(fd: RawFd, buf: *mut c_void, len: usize) -> isize {
    // SAFETY: caller guarantees `buf` is valid for `len` bytes.
    let slice = unsafe { std::slice::from_raw_parts_mut(buf as *mut u8, len) };
    match rustix::io::read(unsafe { BorrowedFd::borrow_raw(fd) }, slice) {
        Ok(n) => n as isize,
        Err(_) => -1,
    }
}

pub fn write(fd: RawFd, buf: &[u8]) {
    // SAFETY: callers pass descriptors that stay open for the duration of the call.
    if rustix::io::write(unsafe { BorrowedFd::borrow_raw(fd) }, buf).is_ok() {
        return;
    }
    if fd != libc::STDERR_FILENO || buf.is_empty() {
        return;
    }
    // Diagnostics must reach the user even when stderr points at a capture
    // terminal whose session leader has died; macOS reports EIO for those
    // writes. Fall back to the controlling terminal, which is always the
    // shell's real terminal.
    let Ok(terminal) = rustix::fs::open(
        c"/dev/tty",
        OFlags::WRONLY | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return;
    };
    let _ = rustix::io::write(&terminal, buf);
}

pub fn dup2_result(oldfd: RawFd, newfd: RawFd) -> std::io::Result<()> {
    // SAFETY: libc dup2 accepts a closed destination and leaves descriptor ownership with the caller.
    let result = unsafe { libc::dup2(oldfd, newfd) };
    if result == newfd {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn duplicate_fd_above(fd: RawFd, min_fd: RawFd) -> std::io::Result<OwnedFd> {
    // SAFETY: fcntl accepts raw shell descriptor numbers and reports EBADF when fd is closed.
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, min_fd) };
    if duplicate < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fcntl returned a newly allocated open descriptor owned by this function.
    Ok(unsafe { OwnedFd::from_raw_fd(duplicate) })
}

pub fn descriptor_is_open(fd: RawFd) -> std::io::Result<()> {
    descriptor_flags(fd).map(|_| ())
}

pub fn descriptor_flags(fd: RawFd) -> std::io::Result<rustix::io::FdFlags> {
    // SAFETY: fcntl accepts raw shell descriptor numbers and reports EBADF when fd is closed.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(rustix::io::FdFlags::from_bits_retain(flags as _))
    }
}

/// True if `status` indicates normal exit (WIFEXITED).
pub fn wifexited(status: i32) -> bool {
    (status & 0x7f) == 0
}

/// Extract the exit code from `status` (valid only if `wifexited`).
pub fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// Extract the terminating signal from `status` (valid only if not exited).
pub fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// Return the real user ID of the calling process.
pub fn getuid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// Set the process file-mode creation mask. Returns the previous mask.
pub fn umask(mask: u32) -> u32 {
    let previous_mask = rustix::process::umask(Mode::from_bits_retain(mask as _)).bits();
    #[cfg(target_vendor = "apple")]
    let previous_mask = u32::from(previous_mask);
    previous_mask
}

/// A resource limit the `ulimit` builtin reads and sets.
#[derive(Clone, Copy)]
pub enum Limit {
    CoreSize,
    DataSize,
    FileSize,
    OpenFiles,
    StackSize,
    CpuTime,
    Processes,
    AddressSpace,
}

impl Limit {
    pub fn from_flag(flag: char) -> Option<Self> {
        Some(match flag {
            'c' => Self::CoreSize,
            'd' => Self::DataSize,
            'f' => Self::FileSize,
            'n' => Self::OpenFiles,
            's' => Self::StackSize,
            't' => Self::CpuTime,
            'u' => Self::Processes,
            'v' => Self::AddressSpace,
            _ => return None,
        })
    }

    /// Bytes or units per displayed unit, as in dash: 512-byte blocks for
    /// core and file sizes, KiB for memory sizes.
    pub fn unit(self) -> u64 {
        match self {
            Self::CoreSize | Self::FileSize => 512,
            Self::DataSize | Self::StackSize | Self::AddressSpace => 1024,
            Self::OpenFiles | Self::CpuTime | Self::Processes => 1,
        }
    }

    fn resource(self) -> rustix::process::Resource {
        use rustix::process::Resource;
        match self {
            Self::CoreSize => Resource::Core,
            Self::DataSize => Resource::Data,
            Self::FileSize => Resource::Fsize,
            Self::OpenFiles => Resource::Nofile,
            Self::StackSize => Resource::Stack,
            Self::CpuTime => Resource::Cpu,
            Self::Processes => Resource::Nproc,
            Self::AddressSpace => Resource::As,
        }
    }
}

/// The (soft, hard) limit; `None` is unlimited.
pub fn get_limit(limit: Limit) -> (Option<u64>, Option<u64>) {
    let r = rustix::process::getrlimit(limit.resource());
    (r.current, r.maximum)
}

/// Set the soft and/or hard limit; an outer `None` keeps that side unchanged.
pub fn set_limit(limit: Limit, soft: Option<Option<u64>>, hard: Option<Option<u64>>) -> std::io::Result<()> {
    let mut r = rustix::process::getrlimit(limit.resource());
    if let Some(h) = hard {
        r.maximum = h;
    }
    if let Some(s) = soft {
        r.current = s;
    }
    rustix::process::setrlimit(limit.resource(), r)?;
    Ok(())
}

/// Exit the process, flushing Rust's stdout first.
/// The caller flushes stdout before calling so buffered output is not lost
/// when fd 1 is a pipe (e.g. in command substitution or pipelines).
pub fn exit_child(status: crate::error::ExitStatus) -> ! {
    {
        let mut out = std::io::stdout().lock();
        let _ = std::io::Write::flush(&mut out);
    }
    // SAFETY: _exit is always safe to call; it terminates the process immediately.
    // `rustix::runtime::exit_group` is linux_raw-only, so use libc here for
    // cross-platform parity with the original `_exit` semantics (no atexit flush).
    unsafe { libc::_exit(status.code()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_fds_are_close_on_exec() {
        let (read, write) = pipe_owned().unwrap();
        let read_flags = rustix::io::fcntl_getfd(&read).expect("read end flags");
        let write_flags = rustix::io::fcntl_getfd(&write).expect("write end flags");

        assert!(read_flags.contains(rustix::io::FdFlags::CLOEXEC));
        assert!(write_flags.contains(rustix::io::FdFlags::CLOEXEC));
    }
}
