//! POSIX compliance tests for file utilities

mod basename;
mod cat;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod chgrp;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod chmod;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod chown;
mod cp;
mod dd;
mod dirname;
mod find_cmd;
mod ln;
mod ls;
mod mkdir;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod mkfifo;
mod mv;
mod pwd;
mod rm;
mod rmdir;
mod touch;
mod unlink;
