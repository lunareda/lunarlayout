// SPDX-License-Identifier: GPL-3.0-or-later
//! The names of cells that were drawn for a device: they tell its model and size, so that the device can be
//! drawn again in another one, also after the file was closed and opened.

use super::builtin::Profile;
use super::passives::short;

/// A device of a PDK in one size. Lengths are in nanometres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSize {
    /// Its model, without the `sky130_fd_pr__` of SkyWater's.
    pub model: String,
    pub width: i32,
    pub length: i32,
    /// Gates side by side; `None` for what has no gate.
    pub fingers: Option<u32>,
}

/// A length in the name of a cell: `0p15`.
#[must_use]
pub fn length_name(nm: i32) -> String {
    format!("{}", f64::from(nm) / 1e3).replace('.', "p")
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn length(text: &str) -> Option<i32> {
    let digits = text.bytes().all(|b| b.is_ascii_digit() || b == b'p');
    let um: f64 = text.replacen('p', ".", 1).parse().ok()?;
    (digits && !text.is_empty()).then_some((um * 1e3).round() as i32)
}

impl DeviceSize {
    /// The name of the cell, as in `nfet_01v8_w1_l0p15_nf1`.
    #[must_use]
    pub fn cell_name(&self) -> String {
        let (w, l) = (length_name(self.width), length_name(self.length));
        let fingers = self.fingers.map_or_else(String::new, |n| format!("_nf{n}"));
        format!("{}_w{w}_l{l}{fingers}", self.model)
    }

    /// What the cell `name` was drawn for. A number after it tells cells of the same name apart.
    #[must_use]
    pub fn read(name: &str) -> Option<Self> {
        let (model, sizes) = name.rsplit_once("_w")?;
        let mut sizes = sizes.split('_');
        let width = length(sizes.next()?)?;
        let long = length(sizes.next()?.strip_prefix('l')?)?;
        let next = sizes.next();
        let fingers = next.and_then(|n| n.strip_prefix("nf"));
        let number = if fingers.is_some() {
            sizes.next()
        } else {
            next
        };
        let is_number = |n: &str| n.bytes().all(|b| b.is_ascii_digit());
        if !number.is_none_or(is_number) || sizes.next().is_some() {
            return None;
        }
        Some(Self {
            model: model.to_owned(),
            width,
            length: long,
            fingers: match fingers {
                Some(n) => Some(n.parse().ok()?),
                None => None,
            },
        })
    }
}

impl std::fmt::Display for DeviceSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let um = |nm: i32| f64::from(nm) / 1e3;
        write!(
            f,
            "{}, {} x {} um",
            self.model,
            um(self.width),
            um(self.length)
        )?;
        match self.fingers {
            Some(1) | None => Ok(()),
            Some(n) => write!(f, ", {n} gates"),
        }
    }
}

impl Profile {
    /// Whether `model` can be drawn by its size.
    #[must_use]
    pub fn draws(&self, model: &str) -> bool {
        self.transistor(model).is_some()
            || self.resistor(model).is_some()
            || self.capacitor(model).is_some()
    }

    /// Whether two models are drawn alike, as names of the same device.
    #[must_use]
    pub fn same_model(&self, a: &str, b: &str) -> bool {
        short(a) == short(b)
            || self.transistor(a).is_some() && self.transistor(a) == self.transistor(b)
            || self.capacitor(a).is_some() && self.capacitor(a) == self.capacitor(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_the_size_and_other_names_do_not() {
        let size = DeviceSize {
            model: "res_high_po_0p35".to_owned(),
            width: 350,
            length: 12_500,
            fingers: None,
        };
        assert_eq!(size.cell_name(), "res_high_po_0p35_w0p35_l12p5");
        assert_eq!(DeviceSize::read(&size.cell_name()), Some(size.clone()));
        assert_eq!(
            DeviceSize::read("res_high_po_0p35_w0p35_l12p5_2"),
            Some(size)
        );
        let fet = DeviceSize::read("nfet_01v8_w1_l0p15_nf4_3");
        assert_eq!(fet.and_then(|f| f.fingers), Some(4));
        for other in [
            "sky130_fd_sc_hd__inv_1",
            "a_w_l",
            "a_w1_l2_x",
            "nfet_01v8_tie_2p5",
            "a_w1_l1_nf",
        ] {
            assert_eq!(DeviceSize::read(other), None, "{other}");
        }
    }
}
