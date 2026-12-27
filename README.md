**🌐 Sprache / Language:** [English](README.md) · [Deutsch](README.de.md)

# Hörbuchklöppler

Hörbuchklöppler turns audio files into a chaptered `.m4b` audiobook with
cover art and metadata.

![Main window showing the cover, metadata and ten chapters of The Last Light](docs/screenshots/main-en.png)

The macOS app and the `kloeppler` command-line tool read MP3, M4A, M4B,
MP4, WAV and FLAC files. Both preserve embedded chapters from M4A, M4B
and MP4 files. The MP4 index sits at the start of the output file so
players can read the chapter list while the audio is still loading.

The app and CLI use German if your first preferred language in macOS is
German. Otherwise they use English. Restart the app after changing the
language. The CLI option `--language` sets the audio language of the book.

A [Windows 11 x64 build](windows/README.md) is available from source.
The desktop app and CLI share a Rust engine and read version 1 projects.
Save audiobooks to a local NTFS drive. Windows uses FFmpeg's AAC encoder
at the selected target bitrate. Private updates require a configured feed.

The [experimental Linux x86_64 build](docs/linux-portability.md) uses the same
Rust engine and desktop interface. It needs local copies of FFmpeg, FFprobe,
and MediaInfo.

![The Windows app with the same ten chapters and project controls in the title bar](docs/screenshots/windows-de.png)

Audio, artwork and projects are processed locally. On Windows, the app
contacts the configured update feed when you check for updates. The
[Windows guide](windows/README.md#private-updates) describes the optional
background check and installation.

## Audio quality and file size

The default for narration is mono AAC at 48 kbit/s and 32 kHz. The
49-second comparison recording is 299 KB at these settings and 772 KB at
128 kbit/s, a reduction of about 61%. The recording is *Wunder über
Wunder* from LibriVox's [Sammlung deutscher Gedichte 018](https://archive.org/details/sammlung_deutscher_gedichte_018_1506_librivox).

For music or dramatized recordings, you can increase the bitrate and
sample rate and use stereo.

<p align="center">
  <img src="docs/screenshots/settings-en.png" width="900" alt="Audio encoding settings with mono selected at 48 kbit/s and 32 kHz">
</p>

## Edit chapters and save a project

Import a folder or drop audio files into the app. Each file without
chapter markers becomes one chapter. Edit titles, drag chapters to reorder them, or
select a group and number it with a common prefix.

To split a chapter, play it from the chapter list and click **Split**
at the desired position. **Merge** joins the
selected chapter to the next one when their ranges are adjacent in the
same source file. Save your work with Cmd+S as a `.hkproject`. The project
references the source audio and stores the chapter edits, metadata, cover,
and conversion settings. You can reopen it or pass it to the CLI.
[Projects and chapter editing](docs/projects.md)

The app reads artwork and tags from the source files. You can choose your
own cover and edit the book metadata. Review the planned files in the
output preview before encoding. The audio settings offer optional
loudness analysis and a single gain adjustment for the whole book, aiming
for −18 LUFS within the peak limit. A maximum duration can split long
books into files numbered `-01`, `-02`, and so on.
[Encoding and loudness](docs/encoding.md)

## Install or build

The macOS app and CLI target macOS 13 or later on Apple Silicon and Intel.
To build the app, use Xcode with Swift 6. For the CLI alone, the Xcode
command-line tools with Swift 6 suffice. On the first build, `build.sh`
downloads pinned builds of `ffmpeg` and `mediainfo`. The app bundle
contains GPL-licensed `ffmpeg`.
[Dependencies and licenses](docs/dependencies.md)

```bash
git clone https://github.com/DanielMuellerIR/hoerbuchkloeppler.git
cd hoerbuchkloeppler
./build.sh              # ad-hoc-signed app in the project root, plus the CLI
./build.sh --cli-only   # build only the command-line tool
./build.sh --help
```

### Install a notarized build

`install.sh` requires a Developer ID Application certificate and a
`notarytool` keychain profile. Set the profile name with `NOTARY_PROFILE`
or the clone's local Git setting `hoerbuchkloeppler.notaryProfile`.
Use `build.sh` for ad-hoc signing.

```bash
./install.sh                 # build, notarize, staple, verify and install in /Applications
./install.sh --no-notarize   # Developer-ID-signed test build in the project
./install.sh --no-install    # notarized app in the project
./install.sh --help
```

### Create a disk image for another Mac you own

`release.sh` uses the same certificate and profile. It packages the
notarized app in a separately notarized DMG for use on your own Macs.

```bash
./release.sh                     # dist/Hörbuchklöppler-<version>-<arch>.dmg
./release.sh --no-finder-layout  # skip Finder window layout
```

## Command-line usage on macOS

From the project root, make the locally built CLI available in your shell.

```bash
export PATH="$PWD/HoerbuchkloepplerCore/.build/release:$PATH"
kloeppler --help
```

Choose a folder, a saved project, or an ordered list of audio files for
each run.

```bash
kloeppler "/path/to/chapters" --title "My book" --output "My book.m4b"
kloeppler --file "My book.m4a" --inspect --max-duration 24
kloeppler --project "My book.hkproject" --inspect --format json
kloeppler --file 02.wav --file 01.wav --normalize-loudness --output "My book.m4b"
```

- Use `--project` for a saved project and repeat `--file` for each audio
  file in the desired order. `--inspect` analyzes the sources and previews
  the output paths without creating files. Use `--format json` for a JSON
  inspection report or line-delimited JSON conversion events.
- Set audio with `--mode`, `--bitrate`, `--samplerate`, `--mono`, or
  `--stereo`. Use `--workers` to limit encoding processes and
  `--import-workers` to limit concurrent source analysis.
- Use `--analyze-loudness` to measure the book's loudness or
  `--normalize-loudness` to measure it and apply a common gain.
- Override tags with `--title`, `--author`, `--genre`, `--narrator`,
  `--series`, `--volume-number`, and `--language`. Choose artwork with
  `--cover` or omit it with `--no-cover`.
- Use `--max-duration` to split by length and `--output` to set a
  destination folder or full `.m4b` path. The default output directory
  is the source's parent directory. `--verbose` adds diagnostic detail.
  `--force` allows overwriting an existing output in scripts.

Exit status is `0` on success, `64` for invalid arguments, `130` for an
accepted Ctrl-C interruption, and `143` for an accepted SIGTERM.
[CLI reference and verification](docs/build-and-test.md#cli-kloeppler)

## Encoding modes on macOS

When you convert a complete file with one audio track to a single M4B in
the original order, the app and CLI encode the audio in one pass. You can
still rename, split or merge chapters. This avoids temporary audio files
and extra gaps between chapters. The selected mode applies when you remove
audio, reorder chapters, combine sources or split the output across files.

- **Performance (default)** encodes chapters in parallel and joins the AAC
  segments without re-encoding. It uses less temporary space. Priming and
  padding on each segment can shift audio transitions near chapter marks.
- **Standard** prepares WAV files, then encodes the book in one AAC pass.
  Use it for continuous music across chapter boundaries. The WAV files can
  take several GB for long books.

Both modes use Apple's AudioToolbox AAC encoder with constrained variable
bitrate. Loudness analysis only needs temporary WAV files for segmented audio.

![Conversion log showing progress for each chapter and the whole audiobook during parallel encoding](docs/screenshots/conversion-en.png)

Import stops if the AAC packet count indicates a 32-bit duration overflow
that could cut off audio. The app and CLI warn when older players may
misread an output file's duration. The threshold is about 37.28 hours at
32 kHz or 27.05 hours at 44.1 kHz. Use `--max-duration 24` to split the
book at chapter boundaries into files of up to 24 hours each. If a single
chapter exceeds that limit, split it in the app first.
[Encoding details](docs/encoding.md)

## Development and licenses

[Architecture](docs/architecture.md) · [Building and testing](docs/build-and-test.md) · [Dependencies](docs/dependencies.md)

The project is available under the [MIT License](LICENSE). SwiftPM fetches
Swift Argument Parser for the macOS CLI. The macOS build uses the GPL-3.0
FFmpeg binaries described above. The Windows package uses a separate
LGPL-3.0 FFmpeg build. MediaInfo CLI is distributed under BSD-2-Clause.
[Third-party notices](THIRD-PARTY-NOTICES.md)

[Change history](CHANGELOG.md)
