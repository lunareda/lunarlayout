// SPDX-License-Identifier: GPL-3.0-or-later
//! Which layer of the layout a layer name of LEF and DEF is.
//!
//! These files name their layers and give no GDSII numbers. The numbers come from the built-in PDK whose
//! names fit, so that a block looks, traces and is saved like its GDSII.

use std::collections::HashMap;

use crate::model::{Layer, LayerId, Layout};
use crate::tech::LayerRole;
use crate::tech::builtin::{PROFILES, Profile, by_name};

/// Fewest layers whose names must agree before a PDK is taken for the right one.
const MIN_NAMED: usize = 3;

/// The PDK that cells called `macros` and layers called `layers` belong to.
pub(super) fn find_profile<'a>(
    mut macros: impl Iterator<Item = &'a str>,
    layers: &[&str],
) -> Option<&'static Profile> {
    if let Some(profile) = macros.find_map(by_name) {
        return Some(profile);
    }
    let known = |p: &Profile| layers.iter().filter(|n| number(p, n).is_some()).count();
    let best = PROFILES.iter().map(|p| (known(p), *p));
    let best = best.filter(|(n, _)| *n >= MIN_NAMED);
    best.max_by_key(|(n, _)| *n).map(|(_, p)| p)
}

fn number(profile: &Profile, name: &str) -> Option<(i32, i32)> {
    let mut drawn = profile.drawn();
    drawn
        .find(|(gds, _)| profile.short_name(*gds).eq_ignore_ascii_case(name))
        .map(|(gds, _)| gds)
}

pub(super) struct Layers {
    pub profile: Option<&'static Profile>,
    drawn: HashMap<String, LayerId>,
    blocked: HashMap<String, LayerId>,
}

impl Layers {
    pub fn new(profile: Option<&'static Profile>) -> Self {
        Self {
            profile,
            drawn: HashMap::new(),
            blocked: HashMap::new(),
        }
    }

    fn add(&self, layout: &mut Layout, name: &str, gds: Option<(i32, i32)>) -> LayerId {
        layout.intern_layer(Layer {
            gds,
            name: gds.map_or_else(|| name.to_owned(), |(n, d)| format!("{n}/{d}")),
        })
    }

    /// The layer called `name`.
    pub fn drawn(&mut self, layout: &mut Layout, name: &str) -> LayerId {
        if let Some(id) = self.drawn.get(name) {
            return *id;
        }
        let gds = self.profile.and_then(|p| number(p, name));
        let id = self.add(layout, name, gds);
        self.drawn.insert(name.to_owned(), id);
        id
    }

    /// Where the areas of `name` go that a cell keeps free of wires. They are no metal: on the layer
    /// itself they would join every net that they touch.
    pub fn blocked(&mut self, layout: &mut Layout, name: &str) -> LayerId {
        if let Some(id) = self.blocked.get(name) {
            return *id;
        }
        let gds = self.profile.and_then(|p| {
            let (n, _) = number(p, name)?;
            // A cut can have the number of the metal below it, but its blocked areas are not that metal's.
            let names = [format!("{name}.blockage"), format!("{name}_BLK")];
            let own = (0..256).find(|d| {
                p.name_of((n, *d))
                    .is_some_and(|own| names.iter().any(|name| own.eq_ignore_ascii_case(name)))
            });
            let taken = |d: i32| {
                let mut ids = self.blocked.values();
                ids.any(|id| layout.layer(*id).is_some_and(|l| l.gds == Some((n, d))))
            };
            let free = || (200..256).find(|d| p.name_of((n, *d)).is_none() && !taken(*d));
            Some((n, own.or_else(free)?))
        });
        let id = self.add(layout, &format!("{name}.blockage"), gds);
        self.blocked.insert(name.to_owned(), id);
        id
    }

    /// The layer for the outline of a block or cell.
    pub fn outline(&self, layout: &mut Layout) -> LayerId {
        let gds = self.profile.and_then(|p| {
            let mut drawn = p.drawn();
            drawn.find(|(_, role)| *role == LayerRole::Boundary)
        });
        self.add(layout, "outline.boundary", gds.map(|(gds, _)| gds))
    }

    /// The narrowest wire on layer `name` in micrometres, as the PDK has it.
    pub fn least_width_um(&self, name: &str) -> Option<f64> {
        let profile = self.profile?;
        let rule = profile.wire(number(profile, name)?)?;
        Some(f64::from(rule.width) * 1e-3)
    }
}
