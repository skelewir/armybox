//! POSIX compliance tests for system utilities

mod date;
mod env;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod getconf;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod id;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod logname;
mod tty;
mod uname;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod who;
