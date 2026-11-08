# FerroLayout

> **A modern, pure-Rust physical IC layout editor and verification tool for open-source silicon.**

FerroLayout is part of the [**FerroEDA**](https://github.com/ferro-eda) suite, designed alongside [**FerroSchem**](https://github.com/ferro-eda/ferroschem) to deliver a high-performance, memory-safe, and GPU-accelerated layout experience.

---

## Key Goals

- ⚡ **Interactive Real-Time DRC:** Instant design rule feedback as you draw metal, poly, and diffusion layers, powered by spatial indexing and tiling algorithms written in 100% pure, safe Rust.
- 📦 **High-Capacity Streaming:** Fast, memory-efficient loading and inspection of large GDSII and OASIS stream files.
- 🎮 **Modern GPU Acceleration:** Fluid 60+ FPS navigation across dense multi-layer IC designs using `wgpu` on desktop and WebAssembly in the browser.
- 🔄 **Cross-Probing with FerroSchem:** Click any net, pin, or device in [FerroSchem](https://github.com/ferro-eda/ferroschem) to immediately highlight its corresponding physical geometry in FerroLayout.
- 🤖 **AI-Native & Scriptable:** Built on a unified command engine (`Session::execute`) allowing automated placement, routing assistants, and headless CI verification.

---

## Inspiration & Acknowledgments

FerroLayout is inspired by the pioneering giants of open-source physical design:
- **Magic** ([Tim Edwards / John Ousterhout](http://opencircuitdesign.com/magic/)) — for the revolutionary concept of interactive, continuous DRC and intuitive layout editing.
- **KLayout** ([Matthias Köfferlein](https://www.klayout.de/)) — for demonstrating world-class performance and precision in modern GDSII/OASIS stream handling.

---

## Status

**Early Architecture & Design Phase.**  
Development is tracked under the [FerroEDA Organization](https://github.com/ferro-eda).

---

## License

Licensed under [GPL-3.0-or-later](https://www.gnu.org/licenses/gpl-3.0.html).
