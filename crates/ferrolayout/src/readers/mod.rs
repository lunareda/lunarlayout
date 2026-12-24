// SPDX-License-Identifier: GPL-3.0-or-later
//! File readers: GDSII, LEF and DEF, Magic `.mag`, KLayout marker databases and layer properties.

pub mod gds;
pub mod lefdef;
pub mod lyp;
pub mod lyrdb;
pub mod mag;
pub(crate) mod xml;
