//! POSIX compliance tests for misc utilities

mod cmp;
mod expr;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod od;
mod sleep;
mod test_cmd;
mod true_false;
#[cfg(unix)] // not in the Windows build, or Unix mode bits
mod xargs;
