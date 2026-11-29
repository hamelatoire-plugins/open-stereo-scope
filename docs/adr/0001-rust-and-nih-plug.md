---
status: accepted (built); the framework is superseded by ADR 0011
---

# Rust and nih-plug for the plugin

The stereo scope ships as VST3 and CLAP plugins for Windows, macOS and Linux. We chose Rust with [nih-plug](https://github.com/robbert-vdh/nih-plug) and an egui editor, the same stack as Open Guitar Tuner, Open Loudness Meter and Open Spectrum Analyzer, so the projects share their build, release and installer setup. nih-plug builds both formats and a standalone app from one crate. egui redraws every frame, which suits a scope that changes 60 times a second.

## Considered Options

- **JUCE (C++):** the industry standard, with AU and AAX and the fewest host surprises, but C++ and a heavy framework for one meter.
- **A GPU-drawn editor (wgpu or raw OpenGL) that draws every sample as a line:** sharper at high zoom, but egui's one texture upload per frame is well within budget at this size ([ADR 0003](0003-scope-drawn-from-a-sample-ring.md)).

## Consequences

- No native AU or AAX. The Audio Unit is the CLAP wrapped by clap-wrapper ([ADR 0010](0010-audio-unit-through-clap-wrapper.md)).
- nih-plug isn't on crates.io, so it's pinned to a git commit in `Cargo.toml`, the same commit as the other plugins.
- The licence follows from nih-plug's VST3 bindings ([ADR 0002](0002-gpl-licence.md)).
