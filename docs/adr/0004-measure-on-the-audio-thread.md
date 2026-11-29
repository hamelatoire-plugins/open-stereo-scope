---
status: accepted (built)
---

# The meters run on the audio thread, only while the window is open

The correlation, width, balance and peaks are measured on the audio thread by `StereoMeter`, as the other plugins measure, because each sample costs five multiply-adds and four comparisons. Its results reach the editor through atomics at the end of each `process` call. Peaks are kept as the highest since the editor last took them, so a short peak between two frames is never missed.

Nothing here has to see the whole programme, unlike integrated loudness, so the plugin only measures and fills the sample ring while its window is open. With the window closed, `process` only applies the monitor mode and the gain.

It stays real-time safe because the ring is allocated when the plugin is created and the meter when the sample rate is set, and nice-plug's `assert_process_allocs` fails debug builds that allocate during `process`.

## Consequences

- Nothing added to the per-sample path may allocate, lock or block. Test with a debug build after touching `process` or `stereo.rs`.
- The meters start from silence each time the window opens.
