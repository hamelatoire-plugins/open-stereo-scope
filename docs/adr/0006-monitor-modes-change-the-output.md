---
status: accepted (built)
---

# The monitor modes change what the plugin plays, not what it shows

Listening to the side alone is the quickest way to hear what makes a mix wide, so the plugin can play Left, Right, Mid or Side on both channels instead of the stereo input, plus an output gain. The scope and meters always show the input, before the monitor mode and the gain, so switching modes to listen doesn't change the picture you're judging. Every mode but Stereo is highlighted in the editor, so a soloed mode isn't left on by accident.

The plugin only takes a stereo input. A mono signal's scope is a vertical line, and every reading is fixed.

## Considered Options

- **Measuring after the monitor mode, like the loudness meter measures after its gain:** soloing Side would collapse the scope to a line and the meters to nonsense.
- **Leaving the output untouched, like the spectrum analyzer:** simpler, but then hearing the side needs a second plugin.

## Consequences

- The monitor mode and the gain are saved with the project and are automatable. A session saved with Side soloed opens with Side soloed.
- Left, Right, Mid and Side play mono, so they also check how the mix folds down.
