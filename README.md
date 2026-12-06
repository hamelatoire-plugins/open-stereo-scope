# Open Stereo Scope

A stereo scope and correlation meter plugin, in VST3 and CLAP formats (plus Audio Unit on
macOS), written in Rust with [nice-plug](https://codeberg.org/RustAudio/nice-plug) and egui.

<img src="docs/screenshots/plugin-scope.png" alt="The scope showing a mostly mono mix, with correlation, balance, level and width meters" width="720">

- A **scope** (goniometer) with mid up and side across, so mono is a vertical line, a wide mix
  is a round cloud and out-of-phase content lies flat. Or a **polar** view that folds it into a
  half circle.
- **Persistence** from 10 ms to 3 s, for a sharp trace or a slow glow, and **auto-zoom** that
  magnifies quiet signals by up to 36 dB (or a fixed zoom).
- **Correlation** from -1 to +1 and **balance** between left and right, over 300 ms.
- Peak meters for **left, right, mid and side**, with the highest level so far, and a **width**
  meter: side energy over mid energy, from mono through 100% and beyond.
- **Listen** to the stereo input, or to left, right, mid or side alone on both channels, with
  an **output** gain of ±24 dB. The scope and meters always show the input.
- Pause the display, and reset the scope and the highest levels.
- Drag the corner to resize the window. Drag a knob up or down to turn it, hold Shift for fine
  steps, and double-click to reset it.

<img src="docs/screenshots/plugin-polar.png" alt="The polar view of the same mix" width="720">

A signal on one channel alone reads 0 correlation and 100% width: it is as much side as mid,
and there's nothing on the other channel to correlate with. See
[ADR 0005](docs/adr/0005-stereo-readings.md) for how each reading is defined.

## How it works

`src/stereo.rs` runs on the audio thread. `StereoMeter` keeps running means of L², R², L·R, M²
and S² for the correlation, width and balance, and the peaks of each signal. `SampleRing` is a
fixed ring of atomics that hands the input's sample pairs to the editor without locks. `Monitor`
picks what the plugin plays. `src/scope.rs` maps a pair onto the scope or the polar view and
keeps `Trail`, a grid of brightness that each sample draws a line into and that fades over the
persistence time. `src/editor.rs` draws the scope, bars, knobs and meters. Measuring only happens
while the plugin window is open, and every buffer is allocated before playback starts, so the
audio thread never allocates.

Decisions behind the design, and the alternatives that were turned down, are recorded in
[`docs/adr/`](docs/adr). Check there before changing how something works. An ADR marked
`proposed` isn't built on `main` yet.

## Building

```sh
cargo xtask bundle stereo_scope --release
```

This writes `target/bundled/StereoScope.vst3` and `StereoScope.clap`. On Windows, copy them to
`C:\Program Files\Common Files\VST3` and `C:\Program Files\Common Files\CLAP`, or use the
installer below.

Every push to `main` and every pull request is built for Windows, Linux and macOS (universal:
Apple Silicon and Intel) by `.github/workflows/build.yml`. The bundles are attached to each run
as artifacts. A pull request that only changes the website or documentation (`site/`, `docs/`,
`.claude/`, `.github/workflows/pages.yml` or any `.md` file) skips the build steps, so its
required checks pass at once.

The macOS build also has `StereoScope.component`, an Audio Unit for Logic, GarageBand and other
hosts that only load Audio Units. It's the CLAP wrapped with
[clap-wrapper](https://github.com/free-audio/clap-wrapper), with the CLAP inside it, so it works
on its own. To build it on a Mac, run `./au/build.sh` after
`cargo xtask bundle-universal stereo_scope --release`. CI checks it with Apple's `auval`.

The macOS builds aren't signed, so macOS blocks them at first. After copying them to
`~/Library/Audio/Plug-Ins/VST3`, `~/Library/Audio/Plug-Ins/CLAP` and
`~/Library/Audio/Plug-Ins/Components`, clear the quarantine flag with
`xattr -dr com.apple.quarantine` on each bundle.

There's also a standalone app:

```sh
cargo run --release --bin stereo-scope-standalone -- --input-device ""
```

An empty `--input-device` lists the available inputs. Pass one of the names to watch it. If
WASAPI complains about the buffer size, pass `--sample-rate` and `--period-size` to match the
interface, such as `--sample-rate 44100 --period-size 1024`.

### Installing on Windows with the wizard

Download `open-stereo-scope-<version>-windows-setup.exe` from the
[latest release](https://github.com/hamelatoire-plugins/open-stereo-scope/releases/latest) and run it.
It asks for administrator rights, then has a checkbox for each format: VST3 goes to
`C:\Program Files\Common Files\VST3` and CLAP to `C:\Program Files\Common Files\CLAP`. Run it
again to update. The installer isn't signed, so SmartScreen may warn about it. Choose
"More info", then "Run anyway".

To build the installer yourself, install [Inno Setup](https://jrsoftware.org/isinfo.php) 6,
bundle the plugin, then run `installer/windows/build.ps1`:

```powershell
cargo xtask bundle stereo_scope --release
./installer/windows/build.ps1
```

It writes the installer to `target/installer/`.

### Installing on macOS with the installer

Download `open-stereo-scope-<version>-macos.pkg` from the
[latest release](https://github.com/hamelatoire-plugins/open-stereo-scope/releases/latest) and open it.
Choose **Customize** to untick formats. The plugin (universal: Apple Silicon and Intel) goes to
`/Library/Audio/Plug-Ins/VST3`, `.../CLAP` and `.../Components` (the Audio Unit),
so the installer asks for an administrator password. Open a newer one to update.

The package isn't signed or notarized yet, so macOS refuses to open it at first:

- **macOS 15 Sequoia and later:** click **Done**, open **System Settings → Privacy & Security**,
  scroll down to the message about the package and click **Open Anyway**, then confirm with your
  password.
- **macOS 14 and earlier:** Control-click (or right-click) the package in Finder, choose
  **Open**, then **Open** again in the dialog.

Plugins installed by the package aren't quarantined, so they load without the `xattr` step the
zip needs. If you copied the plugin to `~/Library/Audio/Plug-Ins` before, delete that copy so
your host doesn't list it twice. macOS has no uninstaller for packages: to remove the plugin,
delete its bundles from the folders above, then forget its receipts:

```sh
pkgutil --pkgs | grep com.hamelatoire.open-stereo-scope
sudo pkgutil --forget com.hamelatoire.open-stereo-scope.vst3   # and .clap, .au
```

To build the package yourself on a Mac, bundle the plugin and the Audio Unit as above, then run
`./installer/macos/build.sh`. It writes the package to `target/installer/`. See
[ADR 0012](docs/adr/0012-macos-installer-with-pkgbuild.md).

### Installing on Linux with a package

Each release has a package for each distribution family, from the
[latest release](https://github.com/hamelatoire-plugins/open-stereo-scope/releases/latest):

- Debian and Ubuntu: `open-stereo-scope-<version>-linux-amd64.deb`, with `sudo apt install ./<file>`
- Fedora: `open-stereo-scope-<version>-linux-x86_64.rpm`, with `sudo dnf install ./<file>`
- Arch: `open-stereo-scope-<version>-linux-x86_64.pkg.tar.zst`, with `sudo pacman -U ./<file>`

The plugins go to `/usr/lib/vst3/StereoScope.vst3` and `/usr/lib/clap/StereoScope.clap`, where hosts
look by default. Installing needs root. Remove the plugin with the same package manager:
`sudo apt remove open-stereo-scope`, `sudo dnf remove open-stereo-scope` or
`sudo pacman -R open-stereo-scope`.

Without root, copy the bundles into `~/.vst3` and `~/.clap` from the zip instead. Then your host
may list the plugin twice if the package is installed too.

To build the packages yourself, bundle the plugin, then run `./installer/linux/build.sh`. It
builds whichever of `dpkg-deb`, `rpmbuild` and `makepkg` is installed, and writes to
`target/installer/`. Run `makepkg` as a normal user. See
[ADR 0013](docs/adr/0013-linux-packages.md).

## Tests

```sh
cargo test --lib
```

The tests feed synthetic signals to the meter and check the readings: mono reads +1 correlation
and no width, an inverted channel -1, unrelated noise about 0 and 100%, a 6 dB lean 6 dB of
balance, and the peaks of left, right, mid and side. They also check each monitor mode, that the
sample ring hands over every pair once and in order, where pairs land on the scope and the polar
view, and that the trail fades and draws as it should.

## Releases

To publish a [release](https://github.com/hamelatoire-plugins/open-stereo-scope/releases), add a label
to the pull request before merging it:

| Label           | Example         |
| --------------- | --------------- |
| `release:patch` | 0.1.4 → 0.1.5   |
| `release:minor` | 0.1.4 → 0.2.0   |
| `release:major` | 0.1.4 → 1.0.0   |

A merge without one of these labels publishes nothing. The release has the VST3 and CLAP
bundles for Windows, Linux and macOS attached, the Audio Unit in the macOS zip, the Windows and macOS
installers, and the Linux packages (.deb, .rpm and Arch). To publish a specific version, push a tag such as `v0.2.0`. See
[ADR 0008](docs/adr/0008-release-label-on-the-pull-request.md).

After a release, run `/update-website` in Claude Code. The skill in
`.claude/skills/update-website/` compares the site in `site/` with what the release contains,
then opens a pull request for whatever is out of date.

## Licence

GPL-3.0-or-later; see `COPYING`.
