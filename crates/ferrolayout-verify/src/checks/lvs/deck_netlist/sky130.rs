// SPDX-License-Identifier: GPL-3.0-or-later
//! Devices of SKY130 whose models and sizes its KLayout deck gives in another way than its symbols.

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
    if !card.contains("sky130_fd_pr__") {
        return card;
    }
    let mut words: Vec<String> = card.split_whitespace().map(str::to_owned).collect();
    let Some(model) = words.iter_mut().find(|w| w.starts_with("sky130_fd_pr__")) else {
        return card;
    };
    if let Some((_, deck)) = MODELS.iter().find(|(ours, _)| model == ours) {
        (*deck).clone_into(model);
    }
    let is_plate = model.starts_with("sky130_fd_pr__model__cap_mim");
    let is_bipolar =
        model.starts_with("sky130_fd_pr__pnp") || model.starts_with("sky130_fd_pr__npn");
    if is_plate && let (Some(w), Some(l)) = (size(&words, "w"), size(&words, "l")) {
        if let Some(name) = words.first_mut() {
            *name = match name.strip_prefix(['X', 'x']) {
                Some(plain) if plain.starts_with(['C', 'c']) => plain.to_owned(),
                _ => format!("C{name}"),
            };
        }
        words.push(format!("A={}", w * l));
        words.push(format!("P={}", 2.0 * (w + l)));
    } else if is_bipolar {
        words.push(format!("NE={}", size(&words, "m").unwrap_or(1.0)));
    }
    words.join(" ")
}

/// A size of a card, in micrometres as the symbols write it, or with `u` behind it.
fn size(words: &[String], name: &str) -> Option<f64> {
    words.iter().find_map(|word| {
        let (key, value) = word.split_once('=')?;
        let value = value.trim_end_matches(['u', 'U']);
        key.eq_ignore_ascii_case(name)
            .then(|| value.parse().ok())
            .flatten()
    })
}
