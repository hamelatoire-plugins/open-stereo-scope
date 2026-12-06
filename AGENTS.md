# Open Stereo Scope

A stereo scope and correlation meter plugin (VST3 and CLAP, plus an Audio Unit on macOS) in Rust, built with nice-plug and egui. `README.md` covers the features, how to build it and the release process. `docs/adr/` records why things are the way they are: read the ADR before changing what it covers. An ADR marked `proposed` isn't built on `main`.

## Commands

```sh
cargo test --lib                              # meter, monitor, ring and scope tests on synthetic signals
cargo xtask bundle stereo_scope --release     # target/bundled/<name>.vst3 and .clap
cargo run --release --bin stereo-scope-standalone -- --input-device ""
```

Check changes to the editor in a host or the standalone, since the tests only cover the measurement and the scope maths.

## Rules the code depends on

- **Real-time safe `process`:** the meters and the sample ring run on the audio thread (ADR 0004). Allocate every buffer when the plugin is created or the sample rate is set, and never lock there. Only `process` writes `SampleRing` (ADR 0003). `assert_process_allocs` fails debug builds that allocate in `process`, so test with a debug build after touching that path.
- **The scope and meters show the input:** the monitor mode and the output gain only change what leaves the plugin (ADR 0006).
- **Saved identities are permanent:** hosts save the parameter `#[id]`s, the `Monitor` and `View` variant `#[id]`s, `CLAP_ID`, `VST3_CLASS_ID`, the AU's manufacturer and subtype codes in `au/CMakeLists.txt` (ADR 0010), the installer's `AppId` (ADR 0009) and the macOS package identifiers (ADR 0012) and the Linux package names (ADR 0013). Renaming one breaks every saved session or install, so add new ones beside the old ones.
- **GPL-3.0-or-later:** the project's licence (ADR 0002). A new dependency needs a GPL-compatible licence.

## Pull requests

- `main` only accepts pull requests, and a ruleset requires the checks `Build windows`, `Build linux` and `Build macos-universal` by name. Renaming the build job in `.github/workflows/build.yml` means updating the ruleset.
- A merged pull request publishes a release only when it has a `release:patch`, `release:minor` or `release:major` label (ADR 0008). Leave the label to the user unless they name one.
- Commit with the GitHub noreply address. The repository is public, so personal email addresses, local paths and credentials stay out of commits.
- Stage files by exact path.
- Show visible changes with screenshots in the pull request description. For changes with nothing visible, say so instead.
- After a release, `/update-website` brings `site/` up to date with it.
