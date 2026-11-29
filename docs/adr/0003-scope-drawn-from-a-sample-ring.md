---
status: accepted (built)
---

# The scope is drawn in the editor from a lock-free ring of samples

The audio thread copies each input sample pair into `SampleRing`, a fixed ring of 32,768 `AtomicU64`s with both channels' bits packed into one, so a pair is never torn. The editor reads the pairs that arrived since its last frame and draws them into `Trail`, a 360 × 360 grid of brightness that fades by the Persistence time every frame. The grid is tone-mapped to colour and uploaded as one texture.

Each sample is drawn as a line from the previous one, about one splat per cell it crosses, so a fast-moving signal stays a continuous trace and a long line isn't dimmer than a short one. Brightness per sample is scaled by how many samples arrived that frame, so the picture looks the same at 44.1 or 192 kHz and at any frame rate.

The scope plots mid upward and side across (`x = -S`, `y = M`, with `M = (L+R)/2` and `S = (L-R)/2`), so left alone runs up the left diagonal and right alone up the right one, and anything within full scale stays inside a diamond. The polar view folds the same points into the upper half, since a sample and its negative point the same way. Auto-zoom magnifies by up to 36 dB so the largest point of the last 1.5 seconds fills 90% of the scope. It zooms out at once and back in gently, so nothing leaves the scope.

## Considered Options

- **Drawing in `process`:** the picture would need a lock shared with the editor, and drawing costs far more than copying a pair.
- **A `Mutex<Vec>` of samples, as the spectrum analyzer hands over its spectrum:** a skipped frame there loses one spectrum, but here it would drop samples from the trace. The ring never blocks and never drops what the editor has time to read.
- **Drawing each sample as an egui line shape:** 800 shapes a frame at 48 kHz, with no persistence.

## Consequences

- The editor reads at most the newest half of the ring, about 340 ms at 48 kHz, so the writer can't overwrite a pair while it's read. A frame slower than that skips the oldest samples.
- Two threads may never write the ring. Only `process` writes it.
