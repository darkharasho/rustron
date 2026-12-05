//! `std::io::Error` -> Node's system error code, errno and description (libuv's names and
//! `uv_strerror` texts). `errno` is libuv's number: the negated errno on POSIX, and libuv's own
//! `UV__E*` values on Windows (from `uv/errno.h`).

use std::io;

pub(super) struct SysError {
    pub code: &'static str,
    pub errno: i32,
    pub message: String,
}

struct Entry {
    code: &'static str,
    #[cfg(unix)]
    posix: i32,
    #[cfg(not(unix))]
    uv_windows: i32,
    message: &'static str,
}

macro_rules! table {
    ($($code:ident $uv_windows:literal $message:literal;)*) => {
        const TABLE: &[Entry] = &[$(Entry {
            code: stringify!($code),
            #[cfg(unix)]
            posix: libc::$code,
            #[cfg(not(unix))]
            uv_windows: $uv_windows,
            message: $message,
        }),*];
    };
}

table! {
    E2BIG -4093 "argument list too long";
    EACCES -4092 "permission denied";
    EADDRINUSE -4091 "address already in use";
    EADDRNOTAVAIL -4090 "address not available";
    EAFNOSUPPORT -4089 "address family not supported";
    EAGAIN -4088 "resource temporarily unavailable";
    EALREADY -4084 "connection already in progress";
    EBADF -4083 "bad file descriptor";
    EBUSY -4082 "resource busy or locked";
    ECANCELED -4081 "operation canceled";
    ECONNABORTED -4079 "software caused connection abort";
    ECONNREFUSED -4078 "connection refused";
    ECONNRESET -4077 "connection reset by peer";
    EEXIST -4075 "file already exists";
    EFAULT -4074 "bad address in system call argument";
    EHOSTUNREACH -4073 "host is unreachable";
    EINTR -4072 "interrupted system call";
    EINVAL -4071 "invalid argument";
    EIO -4070 "i/o error";
    EISCONN -4069 "socket is already connected";
    EISDIR -4068 "illegal operation on a directory";
    ELOOP -4067 "too many symbolic links encountered";
    EMFILE -4066 "too many open files";
    EMSGSIZE -4065 "message too long";
    ENAMETOOLONG -4064 "name too long";
    ENETDOWN -4063 "network is down";
    ENETUNREACH -4062 "network is unreachable";
    ENFILE -4061 "file table overflow";
    ENOBUFS -4060 "no buffer space available";
    ENODEV -4059 "no such device";
    ENOENT -4058 "no such file or directory";
    ENOMEM -4057 "not enough memory";
    ENOSPC -4055 "no space left on device";
    ENOSYS -4054 "function not implemented";
    ENOTCONN -4053 "socket is not connected";
    ENOTDIR -4052 "not a directory";
    ENOTEMPTY -4051 "directory not empty";
    ENOTSOCK -4050 "socket operation on non-socket";
    ENOTSUP -4049 "operation not supported on socket";
    EPERM -4048 "operation not permitted";
    EPIPE -4047 "broken pipe";
    EPROTO -4046 "protocol error";
    EROFS -4043 "read-only file system";
    ESPIPE -4041 "invalid seek";
    ESRCH -4040 "no such process";
    ETIMEDOUT -4039 "connection timed out";
    ETXTBSY -4038 "text file is busy";
    EXDEV -4037 "cross-device link not permitted";
    EFBIG -4036 "file too large";
    ERANGE -4034 "result too large";
    ENXIO -4033 "no such device or address";
    EMLINK -4032 "too many links";
}

fn entry(code: &str) -> &'static Entry {
    TABLE
        .iter()
        .find(|e| e.code == code)
        .expect("code is in the table")
}

impl Entry {
    fn sys_error(&self) -> SysError {
        #[cfg(unix)]
        let errno = -self.posix;
        #[cfg(not(unix))]
        let errno = self.uv_windows;
        SysError {
            code: self.code,
            errno,
            message: self.message.to_owned(),
        }
    }
}

/// The code for a raw OS error number, as libuv translates it.
#[cfg(unix)]
fn code_for_os_error(raw: i32) -> Option<&'static str> {
    TABLE.iter().find(|e| e.posix == raw).map(|e| e.code)
}

/// The code for a Win32 or Winsock error number (a subset of libuv's `uv_translate_sys_error`).
#[cfg(not(unix))]
fn code_for_os_error(raw: i32) -> Option<&'static str> {
    Some(match raw {
        2 | 3 | 15 | 53 | 67 | 123 | 126 | 161 => "ENOENT",
        5 | 1314 => "EPERM",
        19 => "EROFS",
        32 | 33 => "EBUSY",
        80 | 183 => "EEXIST",
        145 => "ENOTEMPTY",
        267 => "ENOTDIR",
        1 => "EISDIR",
        6 => "EBADF",
        87 | 10022 => "EINVAL",
        4 | 10024 => "EMFILE",
        109 | 232 => "EPIPE",
        39 | 112 => "ENOSPC",
        17 => "EXDEV",
        206 => "ENAMETOOLONG",
        1921 => "ELOOP",
        8 | 14 => "ENOMEM",
        50 => "ENOTSUP",
        995 => "ECANCELED",
        121 | 1460 | 10060 => "ETIMEDOUT",
        1225 | 10061 => "ECONNREFUSED",
        64 | 10054 => "ECONNRESET",
        1236 | 10053 => "ECONNABORTED",
        10048 => "EADDRINUSE",
        10049 => "EADDRNOTAVAIL",
        10057 => "ENOTCONN",
        10065 => "EHOSTUNREACH",
        10051 => "ENETUNREACH",
        10035 => "EAGAIN",
        10013 => "EACCES",
        10004 => "EINTR",
        _ => return None,
    })
}

/// The code for an error without an OS error number (made from an `ErrorKind`).
fn code_for_kind(kind: io::ErrorKind) -> Option<&'static str> {
    use io::ErrorKind::*;
    Some(match kind {
        NotFound => "ENOENT",
        PermissionDenied => "EACCES",
        AlreadyExists => "EEXIST",
        ConnectionRefused => "ECONNREFUSED",
        ConnectionReset => "ECONNRESET",
        ConnectionAborted => "ECONNABORTED",
        NotConnected => "ENOTCONN",
        AddrInUse => "EADDRINUSE",
        AddrNotAvailable => "EADDRNOTAVAIL",
        BrokenPipe => "EPIPE",
        WouldBlock => "EAGAIN",
        InvalidInput => "EINVAL",
        TimedOut => "ETIMEDOUT",
        Interrupted => "EINTR",
        Unsupported => "ENOTSUP",
        OutOfMemory => "ENOMEM",
        NotADirectory => "ENOTDIR",
        IsADirectory => "EISDIR",
        DirectoryNotEmpty => "ENOTEMPTY",
        ReadOnlyFilesystem => "EROFS",
        StorageFull => "ENOSPC",
        FileTooLarge => "EFBIG",
        ResourceBusy => "EBUSY",
        CrossesDevices => "EXDEV",
        TooManyLinks => "EMLINK",
        InvalidFilename => "ENAMETOOLONG",
        HostUnreachable => "EHOSTUNREACH",
        NetworkUnreachable => "ENETUNREACH",
        NetworkDown => "ENETDOWN",
        _ => return None,
    })
}

pub(super) fn describe(err: &io::Error) -> SysError {
    let code = match err.raw_os_error() {
        Some(raw) => code_for_os_error(raw),
        None => code_for_kind(err.kind()),
    };
    match code {
        Some(code) => entry(code).sys_error(),
        None => SysError {
            code: "UNKNOWN",
            // libuv's UV_UNKNOWN on every platform.
            errno: -4094,
            message: err.to_string(),
        },
    }
}
