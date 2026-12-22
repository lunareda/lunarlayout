// SPDX-License-Identifier: GPL-3.0-or-later
mod gds;
#[cfg(test)]
mod tests;

pub use gds::{WriteOptions, gzip, write_gds};
