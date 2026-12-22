//! POSIX compliance tests for misc utilities

mod cmp;
mod expr;
mod od;
mod sleep;
#[cfg(feature = "sqlite3")]
mod sqlite3;
mod test_cmd;
mod true_false;
mod xargs;
