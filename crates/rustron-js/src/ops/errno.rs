//! `std::io::Error` -> Node's system error code, errno and description (libuv's names and
//! `uv_strerror` texts). `errno` is libuv's number: the negated errno on POSIX, and libuv's own
//! `UV__E*` values on Windows (from `uv/errno.h`).
//!
//! On POSIX every `UV_E*` code libuv knows is recognised (`UV_ERRNO_MAP` in `uv.h`, less the
//! `EAI_*` resolver codes and `EOF`, which are not errnos). Any other errno is reported the way
//! libuv reports it: code and description `Unknown system error -N`, errno `-N`. On Windows a
//! Win32 or Winsock error libuv does not translate is `UNKNOWN` (-4094), `unknown error`.

use std::io;

pub(super) struct SysError {
    pub code: String,
    pub errno: i32,
    pub message: String,
}

/// `$code $uv_windows $message`, optionally behind a `cfg` naming the Unix targets whose libc has
/// the errno. A code without its errno on a Unix target is never produced there, as with libuv.
macro_rules! table {
    ($($(#[cfg($($cfg:tt)*)])? $code:ident $uv_windows:literal $message:literal;)*) => {
        /// libuv's description of `code`.
        fn message_for(code: &str) -> Option<&'static str> {
            match code {
                $(stringify!($code) => Some($message),)*
                _ => None,
            }
        }

        /// The code for a raw errno, as libuv names it.
        #[cfg(unix)]
        fn code_for_os_error(raw: i32) -> Option<&'static str> {
            match raw {
                $($(#[cfg($($cfg)*)])? libc::$code => Some(stringify!($code)),)*
                _ => None,
            }
        }

        /// libuv's errno for `code`: the negated errno.
        #[cfg(unix)]
        fn errno_for(code: &str) -> Option<i32> {
            match code {
                $($(#[cfg($($cfg)*)])? stringify!($code) => Some(-libc::$code),)*
                _ => None,
            }
        }

        /// libuv's errno for `code`: its own `UV__E*` value.
        #[cfg(not(unix))]
        fn errno_for(code: &str) -> Option<i32> {
            match code {
                $(stringify!($code) => Some($uv_windows),)*
                _ => None,
            }
        }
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
    #[cfg(any())]
    ECHARSET -4080 "invalid Unicode character";
    ECONNABORTED -4079 "software caused connection abort";
    ECONNREFUSED -4078 "connection refused";
    ECONNRESET -4077 "connection reset by peer";
    EDESTADDRREQ -4076 "destination address required";
    EEXIST -4075 "file already exists";
    EFAULT -4074 "bad address in system call argument";
    EFBIG -4036 "file too large";
    EHOSTDOWN -4031 "host is down";
    EHOSTUNREACH -4073 "host is unreachable";
    EILSEQ -4027 "illegal byte sequence";
    EINTR -4072 "interrupted system call";
    EINVAL -4071 "invalid argument";
    EIO -4070 "i/o error";
    EISCONN -4069 "socket is already connected";
    EISDIR -4068 "illegal operation on a directory";
    ELOOP -4067 "too many symbolic links encountered";
    EMFILE -4066 "too many open files";
    EMLINK -4032 "too many links";
    EMSGSIZE -4065 "message too long";
    ENAMETOOLONG -4064 "name too long";
    ENETDOWN -4063 "network is down";
    ENETUNREACH -4062 "network is unreachable";
    ENFILE -4061 "file table overflow";
    ENOBUFS -4060 "no buffer space available";
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    ENODATA -4024 "no data available";
    ENODEV -4059 "no such device";
    ENOENT -4058 "no such file or directory";
    ENOEXEC -4022 "exec format error";
    ENOMEM -4057 "not enough memory";
    #[cfg(any(target_os = "linux", target_os = "android"))]
    ENONET -4056 "machine is not on the network";
    ENOPROTOOPT -4035 "protocol not available";
    ENOSPC -4055 "no space left on device";
    ENOSYS -4054 "function not implemented";
    ENOTCONN -4053 "socket is not connected";
    ENOTDIR -4052 "not a directory";
    ENOTEMPTY -4051 "directory not empty";
    ENOTSOCK -4050 "socket operation on non-socket";
    ENOTSUP -4049 "operation not supported on socket";
    ENOTTY -4029 "inappropriate ioctl for device";
    ENXIO -4033 "no such device or address";
    EOVERFLOW -4026 "value too large for defined data type";
    EPERM -4048 "operation not permitted";
    EPIPE -4047 "broken pipe";
    EPROTO -4046 "protocol error";
    EPROTONOSUPPORT -4045 "protocol not supported";
    EPROTOTYPE -4044 "protocol wrong type for socket";
    ERANGE -4034 "result too large";
    #[cfg(any(target_os = "linux", target_os = "android"))]
    EREMOTEIO -4030 "remote I/O error";
    EROFS -4043 "read-only file system";
    ESHUTDOWN -4042 "cannot send after transport endpoint shutdown";
    ESOCKTNOSUPPORT -4025 "socket type not supported";
    ESPIPE -4041 "invalid seek";
    ESRCH -4040 "no such process";
    ETIMEDOUT -4039 "connection timed out";
    ETXTBSY -4038 "text file is busy";
    #[cfg(target_vendor = "apple")]
    EFTYPE -4028 "inappropriate file type or format";
    #[cfg(any(target_os = "linux", target_os = "android"))]
    EUNATCH -4023 "protocol driver not attached";
    EXDEV -4037 "cross-device link not permitted";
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

fn known(code: &'static str) -> SysError {
    SysError {
        code: code.to_owned(),
        errno: errno_for(code).expect("code is in the table"),
        message: message_for(code).expect("code is in the table").to_owned(),
    }
}

/// libuv's UV_UNKNOWN: `unknown error`, -4094 on every platform.
fn unknown(message: String) -> SysError {
    SysError {
        code: "UNKNOWN".to_owned(),
        errno: -4094,
        message,
    }
}

pub(super) fn describe(err: &io::Error) -> SysError {
    match err.raw_os_error() {
        Some(raw) => match code_for_os_error(raw) {
            Some(code) => known(code),
            // libuv passes errnos it has no name for through, as `Unknown system error -N`.
            #[cfg(unix)]
            None => {
                let text = format!("Unknown system error {}", -raw);
                SysError {
                    code: text.clone(),
                    errno: -raw,
                    message: text,
                }
            }
            #[cfg(not(unix))]
            None => unknown("unknown error".to_owned()),
        },
        None => match code_for_kind(err.kind()) {
            Some(code) => known(code),
            // Not an OS error (a Rust-made one): its own text is all there is to say.
            None => unknown(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn libuv_codes_beyond_the_common_ones() {
        for (raw, code, message) in [
            (libc::ENOTTY, "ENOTTY", "inappropriate ioctl for device"),
            (
                libc::EOVERFLOW,
                "EOVERFLOW",
                "value too large for defined data type",
            ),
            (libc::ENOEXEC, "ENOEXEC", "exec format error"),
            (
                libc::ESHUTDOWN,
                "ESHUTDOWN",
                "cannot send after transport endpoint shutdown",
            ),
            (libc::EILSEQ, "EILSEQ", "illegal byte sequence"),
        ] {
            let sys = describe(&io::Error::from_raw_os_error(raw));
            assert_eq!(
                (sys.code.as_str(), sys.errno, sys.message.as_str()),
                (code, -raw, message)
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_only_codes() {
        let sys = describe(&io::Error::from_raw_os_error(libc::EREMOTEIO));
        assert_eq!(
            (sys.code.as_str(), sys.errno),
            ("EREMOTEIO", -libc::EREMOTEIO)
        );
        let sys = describe(&io::Error::from_raw_os_error(libc::ENODATA));
        assert_eq!(sys.message, "no data available");
    }

    #[cfg(unix)]
    #[test]
    fn unknown_errno_is_passed_through_as_libuv_does() {
        let sys = describe(&io::Error::from_raw_os_error(libc::ENOTRECOVERABLE));
        let expected = format!("Unknown system error -{}", libc::ENOTRECOVERABLE);
        assert_eq!(sys.code, expected);
        assert_eq!(sys.errno, -libc::ENOTRECOVERABLE);
        assert_eq!(sys.message, expected);
        assert!(!sys.message.contains("os error"));
    }

    #[test]
    fn errors_without_an_os_number() {
        let sys = describe(&io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(
            (sys.code.as_str(), sys.message.as_str()),
            ("ENOENT", "no such file or directory")
        );
        let sys = describe(&io::Error::other("custom failure"));
        assert_eq!(
            (sys.code.as_str(), sys.errno, sys.message.as_str()),
            ("UNKNOWN", -4094, "custom failure")
        );
    }

    #[test]
    fn every_code_has_an_errno_and_message() {
        for code in [
            "E2BIG", "EACCES", "ENOENT", "EXDEV", "EMLINK", "ENOTSUP", "ENOTTY", "ENOEXEC",
        ] {
            assert!(errno_for(code).is_some_and(|n| n < 0), "{code}");
            assert!(message_for(code).is_some(), "{code}");
        }
    }
}
