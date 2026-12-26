// SPDX-License-Identifier: GPL-3.0-or-later
//! Devices of SKY130 whose models and sizes its KLayout deck gives in another way than its symbols.

use lunarlayout::circuit::spice;

/// Names of the PDK's models, and those the deck has for the same devices. It reads the last one as the
/// other by itself, but then nothing shows that the model was known.
const MODELS: [(&str, &str); 3] = [
    ("sky130_fd_pr__cap_mim_m3_1", "sky130_fd_pr__model__cap_mim"),
    (
        "sky130_fd_pr__cap_mim_m3_2",
        "sky130_fd_pr__model__cap_mim_m4",
    ),
    ("sky130_fd_pr__special_nfet_01v8", "sky130_fd_pr__nfet_01v8"),
];

/// A card as the deck has to see it. Any other is left as it is.
///
/// Of a plate capacitor the deck compares the area and the edge, not the width and length. It takes one
/// written as a cell for one of no value, and leaves those out. Of a bipolar transistor it counts the
/// emitters, and does not know that `m` says how many there are.
pub(super) fn for_deck(card: String) -> String {
    let mut words: Vec<String> = card.split_whitespace().map(str::to_owned).collect();
    let is_ours = |w: &&mut String| {
        w.get(..14)
            .is_some_and(|p| p.eq_ignore_ascii_case("sky130_fd_pr__"))
    };
    let Some(model) = words.iter_mut().find(is_ours) else {
        return card;
    };
    let mut name = model.to_ascii_lowercase();
    if let Some((_, deck)) = MODELS.iter().find(|(ours, _)| name == *ours) {
        (*deck).clone_into(model);
        (*deck).clone_into(&mut name);
    }
    let is_plate = name.starts_with("sky130_fd_pr__model__cap_mim");
    let is_bipolar = name.starts_with("sky130_fd_pr__pnp") || name.starts_with("sky130_fd_pr__npn");
    let given = |name: &str| {
        words.iter().find_map(|word| {
            let (key, value) = word.split_once('=')?;
            key.eq_ignore_ascii_case(name).then_some(value)
        })
    };
    let um = |name: &str| given(name).and_then(spice::micrometres);
    let count = given("m").and_then(spice::number).unwrap_or(1.0);
    if is_plate && let (Some(w), Some(l)) = (um("w"), um("l")) {
        if let Some(name) = words.first_mut() {
            *name = match name.strip_prefix(['X', 'x']) {
                Some(plain) if plain.starts_with(['C', 'c']) => plain.to_owned(),
                None if name.starts_with(['C', 'c']) => name.clone(),
                _ => format!("C{name}"),
            };
        }
        let tidy = |v: f64| (v * 1e9).round() / 1e9;
        words.push(format!("A={}", tidy(w * l)));
        words.push(format!("P={}", tidy(2.0 * (w + l))));
    } else if is_bipolar {
        words.push(format!("NE={}", count));
    }
    words.join(" ")
}
