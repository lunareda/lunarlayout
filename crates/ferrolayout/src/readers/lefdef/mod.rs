// SPDX-License-Identifier: GPL-3.0-or-later
//! LEF and DEF, the text files of place and route.
//!
//! A LEF file describes a technology's routing layers and vias, and cells as others see them: outline,
//! pins and blocked areas. A DEF file is one placed and routed block. It names cells and vias that are
//! in LEF files, so it is read together with a [`LefLibrary`].
//!
//! The net of each wire and via is kept as a property ([`net_name`]), and a placed cell has its
//! instance name, so a layout can be followed back to its netlist.

pub mod def;
mod layers;
pub mod lef;
mod vias;
mod wires;

pub use def::{needed_macros, parse_def};
pub use lef::{LefLibrary, parse_lef};

use crate::LayoutError;
use crate::gdsii::Extras;

/// Largest LEF or DEF file (1 GiB).
pub const MAX_LEFDEF_BYTES: usize = 1024 * 1024 * 1024;
/// Most shapes made from repeats, which a few characters can ask for.
const MAX_REPEATED: usize = 2_000_000;

/// The property that holds the net of a shape or via, as `KLayout` writes it.
const NET_PROPERTY: u16 = 1;

/// The net that a DEF file gives a wire or a via.
#[must_use]
pub fn net_name(extras: Option<&Extras>) -> Option<String> {
    let properties = extras?.properties().into_iter();
    properties
        .filter(|(number, _)| *number == NET_PROPERTY)
        .map(|(_, name)| name)
        .next()
}

/// The words of a file, with quotes and comments out of the way.
struct Words<'a> {
    text: &'a str,
    at: usize,
    line: usize,
    format: &'static str,
}

impl<'a> Words<'a> {
    fn new(text: &'a str, format: &'static str) -> Result<Self, LayoutError> {
        if text.len() > MAX_LEFDEF_BYTES {
            return Err(LayoutError::LimitExceeded(format!(
                "{format} file is larger than {MAX_LEFDEF_BYTES} bytes"
            )));
        }
        Ok(Self {
            text,
            at: 0,
            line: 1,
            format,
        })
    }

    fn error(&self, message: impl Into<String>) -> LayoutError {
        LayoutError::Malformed {
            format: self.format,
            offset: self.line,
            message: message.into(),
        }
    }

    fn next(&mut self) -> Option<&'a str> {
        let bytes = self.text.as_bytes();
        loop {
            let b = *bytes.get(self.at)?;
            if b == b'\n' {
                self.line += 1;
            } else if b == b'#' {
                while bytes.get(self.at).is_some_and(|b| *b != b'\n') {
                    self.at += 1;
                }
                continue;
            } else if !b.is_ascii_whitespace() {
                break;
            }
            self.at += 1;
        }
        let start = self.at;
        // Also in front of a comment, as in `0.1 ;# um`.
        if bytes.get(start) == Some(&b';') {
            self.at += 1;
            return self.text.get(start..self.at);
        }
        if bytes.get(start) == Some(&b'"') {
            let rest = self.text.get(start + 1..)?;
            let end = rest.find('"').unwrap_or(rest.len());
            let word = rest.get(..end)?;
            self.line += word.matches('\n').count();
            self.at = (start + end + 2).min(self.text.len());
            return Some(word);
        }
        while bytes.get(self.at).is_some_and(|b| !b.is_ascii_whitespace()) {
            self.at += 1;
        }
        // Some programs write `0.1;`, and `0.1;#`.
        let word = self.text.get(start..self.at)?;
        let end = word
            .find(";#")
            .or_else(|| word.strip_suffix(';').map(str::len));
        if let Some(end) = end.filter(|end| *end > 0) {
            self.at = start + end;
        }
        self.text.get(start..self.at)
    }

    fn need(&mut self, what: &str) -> Result<&'a str, LayoutError> {
        self.next()
            .ok_or_else(|| self.error(format!("the file ends where {what} should be")))
    }

    /// The next word in capitals: LEF does not tell `Via` from `VIA`.
    fn keyword(&mut self, what: &str) -> Result<String, LayoutError> {
        Ok(self.need(what)?.to_ascii_uppercase())
    }

    /// The words up to the next `;`.
    fn statement(&mut self, into: &mut Vec<&'a str>) -> Result<(), LayoutError> {
        into.clear();
        loop {
            match self.need("`;`")? {
                ";" => return Ok(()),
                word => into.push(word),
            }
        }
    }

    /// Pass over everything up to `END name`.
    fn skip_block(&mut self, name: &str) -> Result<(), LayoutError> {
        loop {
            if self.keyword("END")? == "END" {
                let before = (self.at, self.line);
                if self.need(name)?.eq_ignore_ascii_case(name) {
                    return Ok(());
                }
                (self.at, self.line) = before;
            }
        }
    }

    fn number(&self, word: Option<&&str>) -> Result<f64, LayoutError> {
        let word = word.copied().unwrap_or("");
        let value = word.parse::<f64>().ok().filter(|v| v.is_finite());
        value.ok_or_else(|| self.error(format!("`{word}` is not a number")))
    }

    /// `N` numbers at the start of `words`.
    fn numbers<const N: usize>(&self, words: &[&str]) -> Result<[f64; N], LayoutError> {
        let mut out = [0.0; N];
        for (i, value) in out.iter_mut().enumerate() {
            *value = self.number(words.get(i))?;
        }
        Ok(out)
    }
}
