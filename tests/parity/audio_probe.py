"""Portable AAC- und M4B-Machbarkeitsprobe mit künstlichen Tonsignalen."""

import argparse
import array
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unicodedata
import uuid
import wave

FRAME = 1024
TONES = (440, 660, 880)
BOOK_TITLE = "Hörprobe – Über & unter"
COVER = bytes.fromhex(
    "89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de"
    "0000000c4944415408d763f8cfc000000301010018dd8db00000000049454e44ae426082"
)


def run(args, cwd, timeout=120):
    result = subprocess.run(
        [str(arg) for arg in args], cwd=cwd, capture_output=True, timeout=timeout
    )
    if result.returncode:
        raise RuntimeError(
            f"{args[0]} ({result.returncode}): {result.stderr.decode(errors='replace')}"
        )
    return result.stdout


class AudioProbe:
    def __init__(self, root, ffmpeg, ffprobe, rate, channels, bitrate):
        self.root = root
        self.ffmpeg = ffmpeg
        self.ffprobe = ffprobe
        self.rate = rate
        self.channels = channels
        self.bitrate = bitrate

    def ff(self, *args, timeout=120):
        return run([self.ffmpeg, "-nostdin", "-v", "error", "-xerror", *args], self.root, timeout)

    def probe(self, path, *options):
        return json.loads(
            run([self.ffprobe, "-v", "error", *options, "-of", "json", path], self.root)
        )

    def encode_args(self, encoder):
        options = ["-aac_at_mode", "cvbr"] if encoder == "aac_at" else []
        return [
            "-c:a", encoder, *options, "-b:a", self.bitrate,
            "-ar", self.rate, "-ac", self.channels,
        ]

    def source(self, name, segments):
        samples = array.array("h")
        for tone, length in segments:
            omega = math.tau * tone / self.rate
            for index in range(length):
                value = round(10000 * math.sin(omega * index))
                samples.append(value)
                if self.channels == 2:
                    samples.append(-value // 2)
        if sys.byteorder == "big":
            samples.byteswap()
        with wave.open(str(self.root / name), "wb") as target:
            target.setparams((self.channels, 2, self.rate, 0, "NONE", "not compressed"))
            target.writeframes(samples.tobytes())

    def mux(self, audio, metadata, output, codec, timeout=120):
        self.ff(
            *audio, "-i", metadata, "-i", "cover.png",
            "-map", "0:a:0", "-map", "2:v:0", "-map_metadata", "1",
            "-map_chapters", "1", *codec, "-c:v", "copy",
            "-disposition:v:0", "attached_pic", "-movflags", "+faststart",
            "-movie_timescale", "1000", "-f", "mp4", output, timeout=timeout,
        )

    def decode(self, path):
        data = self.ff("-i", path, "-map", "0:a:0", "-f", "s16le", "-")
        samples = array.array("h", data)
        if sys.byteorder == "big":
            samples.byteswap()
        return samples

    def frame_aligned_parallel(self, input_list, total, output):
        # Alle Encoder bekommen PCM derselben fortlaufenden Zeitachse. An
        # Kapitelmarken selbst wird hier absichtlich nicht geschnitten.
        pcm = self.ff(*input_list, "-map", "0:a:0", "-f", "s16le", "-")
        bytes_per_sample = 2 * self.channels
        assert len(pcm) == total * bytes_per_sample, len(pcm)
        block = 32 * FRAME
        preroll = 4 * FRAME
        postroll = 2 * FRAME

        def encode_block(start):
            left = max(0, start - preroll)
            end = min(start + block, total)
            right = min(end + postroll, total)
            raw = f"block-{start}.pcm"
            aac = f"block-{start}.aac"
            (self.root / raw).write_bytes(pcm[left * bytes_per_sample:right * bytes_per_sample])
            self.ff(
                "-f", "s16le", "-ar", self.rate, "-ac", self.channels, "-i", raw,
                *self.encode_args("aac"), "-f", "adts", aac,
            )
            frames = adts_frames((self.root / aac).read_bytes())
            assert len(frames) == 1 + math.ceil((right - left) / FRAME)
            # Der native Encoder liefert einen Vorlaufrahmen. Zusätzlicher
            # Kontext stützt MDCT/Fensterwahl an den Blockgrenzen.
            discard = 1 + (start - left) // FRAME if start else 0
            keep = math.ceil((end - start) / FRAME) + (start == 0)
            return b"".join(frames[discard:discard + keep])

        with ThreadPoolExecutor(max_workers=4) as pool, (self.root / output).open("wb") as target:
            for data in pool.map(encode_block, range(0, total, block)):
                target.write(data)

    def check(self, path, chapters, duration, max_drift, silence=0):
        info = self.probe(path, "-show_chapters", "-show_format", "-show_streams")
        streams = info["streams"]
        audio, = [stream for stream in streams if stream["codec_type"] == "audio"]
        assert audio["codec_name"] == "aac" and audio["profile"] == "LC", audio
        assert int(audio["sample_rate"]) == self.rate and audio["channels"] == self.channels, audio
        cover, = [stream for stream in streams if stream["codec_type"] == "video"]
        assert cover["disposition"]["attached_pic"] == 1 and cover["codec_name"] == "png", cover
        assert self.ff("-i", path, "-map", "0:v:0", "-c", "copy", "-f", "image2pipe", "-") == COVER
        assert unicodedata.normalize("NFC", info["format"]["tags"]["title"]) == BOOK_TITLE, info["format"]["tags"]
        assert unicodedata.normalize("NFC", info["format"]["tags"]["artist"]) == "Prüfautor", info["format"]["tags"]
        verify_index(self.root / path)
        actual_chapters = info["chapters"]
        assert len(actual_chapters) == len(chapters), len(actual_chapters)
        for actual, (start, end, title, _) in zip(actual_chapters, chapters):
            assert unicodedata.normalize("NFC", actual["tags"]["title"]) == title, actual
            assert abs(float(actual["start_time"]) - start / self.rate) <= .0011, actual
            assert abs(float(actual["end_time"]) - end / self.rate) <= .0011, actual

        pcm = self.decode(path)
        assert len(pcm) % self.channels == 0
        samples = len(pcm) // self.channels
        assert abs(samples - duration) <= max_drift, (path, samples, duration)
        first_channel = pcm[::self.channels]
        offsets = []
        for start, _, _, tone in chapters:
            delay = silence if tone == TONES[1] else 0
            actual = self.tone_start(first_channel, tone, start + delay, max_drift)
            offsets.append(actual - start - delay)
            if delay:
                # An beiden Rändern kann die verlustbehaftete Kodierung in
                # die Stille ragen. Ihr mittlerer Abschnitt muss leise bleiben.
                quiet = first_channel[start + delay // 3:start + 2 * delay // 3]
                mean_square = sum(sample * sample for sample in quiet) / len(quiet)
                assert mean_square < 800**2, (path, start, mean_square)
        assert max(map(abs, offsets)) <= max_drift, (path, offsets)
        packets = self.probe(path, "-select_streams", "a:0", "-show_packets")["packets"]
        first = packets[0]
        last = packets[-1]
        return {
            "file": path,
            "chapters": len(chapters),
            "decodedSamples": samples,
            "durationDifferenceSamples": samples - duration,
            "firstPacketPTS": int(first["pts"]),
            "leadingSkipSamples": next(
                (side["skip_samples"] for side in first.get("side_data_list", [])
                 if "skip_samples" in side),
                0,
            ),
            "lastPacketDuration": int(last["duration"]),
            "lastPacketEndPTS": int(last["pts"]) + int(last["duration"]),
            "streamDurationSamples": int(audio["duration_ts"]),
            "toneOffsetsSamples": [offsets[0], offsets[len(offsets) // 2], offsets[-1]],
            "maxToneOffsetSamples": max(map(abs, offsets)),
        }

    def tone_start(self, pcm, tone, expected, tolerance):
        # 10-ms-Projektion auf die drei Töne. Die Suche beginnt nach dem
        # vorherigen Vorkommen desselben Tons, auch beim 302-Kapitel-Fall.
        window = self.rate // 100
        step = window // 2
        bases = [
            [complex(math.cos(phase), -math.sin(phase))
             for phase in (math.tau * frequency * n / self.rate for n in range(window))]
            for frequency in TONES
        ]
        target = TONES.index(tone)
        for offset in range(max(0, expected - tolerance - step), expected + tolerance + step, step):
            chunk = pcm[offset:offset + window]
            scores = [
                abs(sum(value * component for value, component in zip(chunk, basis))) ** 2 / window**2
                for basis in bases
            ]
            if scores[target] > 4e6 and scores[target] > 3 * max(
                value for index, value in enumerate(scores) if index != target
            ):
                return offset
        raise AssertionError(f"Ton {tone} Hz bei Sample {expected} fehlt")


def adts_frames(content):
    result = []
    offset = 0
    while offset < len(content):
        header = content[offset:offset + 7]
        assert len(header) == 7 and header[0] == 255 and header[1] & 0xF7 == 0xF1, header
        assert header[6] & 3 == 0, header
        length = ((header[3] & 3) << 11) | (header[4] << 3) | (header[5] >> 5)
        assert 7 < length <= len(content) - offset, length
        result.append(content[offset:offset + length])
        offset += length
    return result


def verify_index(path):
    atoms = []
    with path.open("rb") as stream:
        limit = path.stat().st_size
        while stream.tell() < limit:
            offset = stream.tell()
            size, name = struct.unpack(">I4s", stream.read(8))
            minimum = 8
            if size == 1:
                size, = struct.unpack(">Q", stream.read(8))
                minimum = 16
            elif size == 0:
                size = limit - offset
            assert minimum <= size <= limit - offset, (name, offset, size, limit)
            atoms.append(name)
            stream.seek(offset + size)
    assert atoms.index(b"moov") < atoms.index(b"mdat"), atoms


def chapter_metadata(root, case, rate):
    start = 0
    chapters = []
    lines = [";FFMETADATA1", f"title={BOOK_TITLE}", "artist=Prüfautor"]
    for index, (length, tone) in enumerate(case):
        end = start + length
        title = f"Kapitel {index + 1} – Über & unter"
        lines.extend(("[CHAPTER]", f"TIMEBASE=1/{rate}", f"START={start}", f"END={end}", f"title={title}"))
        chapters.append((start, end, title, tone))
        start = end
    (root / "chapters.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    return chapters, start


def reference_cli(probe, cli, source_names, guard, chapters, duration, platform):
    sources = []
    sections = []
    for name in source_names:
        location = {"path": name, "isRelative": True}
        sources.append({
            "id": str(uuid.uuid4()),
            "location": location,
            "readLocation": location,
            "sha256": hashlib.sha256((probe.root / name).read_bytes()).hexdigest(),
        })
    for index, (start, end, title, _) in enumerate(chapters):
        sections.append({
            "id": str(uuid.uuid4()),
            "sourceID": sources[2 - index % 3]["id"],
            "start": guard / probe.rate,
            "duration": (end - start) / probe.rate,
            "title": title,
        })
    project = {
        "formatVersion": 1,
        "sources": sources,
        "sections": sections,
        "metadata": {"title": BOOK_TITLE, "author": "Prüfautor"},
        "settings": {},
    }
    (probe.root / "referenz.hkproject").write_text(json.dumps(project), encoding="utf-8")
    report = []
    for mode in ("standard", "parallel"):
        output = f"{platform}-{mode}.m4b"
        cli_args = [
            cli, "--project", "referenz.hkproject", "--mode", mode, "--format", "json",
            "--output", output, "--cover", "cover.png",
            "--samplerate", probe.rate, "--bitrate", probe.bitrate,
            "--mono" if probe.channels == 1 else "--stereo",
        ]
        result = run(cli_args, probe.root)
        assert json.loads(result.splitlines()[-1])["success"], result
        # Der bestehende Mac-Parallelweg behält AAC_AT-Priming und
        # Endpadding je Teildatei. Für ihn gilt der bestehende Vergleichswert.
        allowance = 2048
        if platform == "mac" and mode == "parallel":
            allowance += (len(chapters) - 1) * (2112 + 2048)
        report.append(probe.check(output, chapters, duration, allowance))
    return report


def verify(probe, encoder, count, cli, platform, silence=False):
    root, rate = probe.root, probe.rate
    (root / "cover.png").write_bytes(COVER)
    lengths = [rate * ms // 1000 for ms in ((607, 719, 833) if count == 3 else (181, 197, 211))]
    # Kurze Probe mit umsortierten physischen Quellen und Stille vor dem Schnitt.
    source_names = ("01-Ö.wav", "02-Ö.wav", "03-🎧's.wav")
    guard = rate // 10
    quiet = rate // 10 if silence else 0
    for name, tone in zip(source_names, reversed(TONES)):
        delay = quiet if tone == TONES[1] else 0
        probe.source(name, [(0, guard + delay), (tone, max(lengths) - delay), (0, guard)])

    case = [(lengths[index % 3], TONES[index % 3]) for index in range(count)]
    chapters, duration = chapter_metadata(root, case, rate)

    def cut(item):
        index, (length, _) = item
        name = f"cut-{index:03d}.wav"
        probe.ff(
            "-i", source_names[2 - index % 3], "-af",
            f"atrim=start_sample={guard}:end_sample={guard + length},asetpts=N/SR/TB",
            "-c:a", "pcm_s16le", name,
        )
        return name

    with ThreadPoolExecutor(max_workers=4) as pool:
        cuts = list(pool.map(cut, enumerate(case)))
    (root / "list.ffconcat").write_text(
        "ffconcat version 1.0\n" + "".join(f"file '{name}'\n" for name in cuts),
        encoding="utf-8",
    )
    source = ["-f", "concat", "-i", "list.ffconcat"]
    metadata = "chapters.txt"
    report = []
    probe.mux(source, metadata, "standard.m4b", ["-af", "asetpts=N/SR/TB", *probe.encode_args(encoder)])
    report.append(probe.check("standard.m4b", chapters, duration, 2048, silence=quiet))

    if encoder == "aac":
        probe.frame_aligned_parallel(source, duration, "parallel.aac")
        probe.mux(
            ["-copyts", "-itsoffset", f"{-FRAME / rate:.9f}", "-i", "parallel.aac"],
            metadata, "parallel.m4b", ["-c:a", "copy", "-avoid_negative_ts", "disabled"],
        )
        report.append(probe.check("parallel.m4b", chapters, duration, 2048, silence=quiet))

    if count == 3:
        # Dieselben Samples als vollständig abgedeckte Quelle für den Direktweg.
        probe.ff(*source, "-af", "asetpts=N/SR/TB", "-c:a", "pcm_s16le", "vollständig.wav")
        probe.mux(["-i", "vollständig.wav"], metadata, "direkt.m4b", probe.encode_args(encoder))
        report.append(probe.check("direkt.m4b", chapters, duration, 2048, silence=quiet))
    if cli:
        report.extend(reference_cli(probe, cli, source_names, guard, chapters, duration, platform))
    return report



def verify_sample_boundary(probe):
    """Prüft die echte 32-Bit-Zeitgrenze mit dekodierbaren AAC-Paketen."""
    root, rate = probe.root, probe.rate
    probe.ff(
        "-f", "lavfi", "-i", f"anullsrc=r={rate}:cl=mono", "-frames:a", "8",
        *probe.encode_args("aac"), "-f", "adts", "silence.aac",
    )
    packet = adts_frames((root / "silence.aac").read_bytes())[3]
    (root / "cover.png").write_bytes(COVER)
    report = []
    for total in (2**32 - FRAME, 2**32 + FRAME):
        frames = total // FRAME
        # Der stille Rahmen lässt sich ohne komprimierte Quelldatei oder
        # mehrstündigen Encode vervielfältigen. Dekodiert wird der ganze Export.
        with (root / "long.aac").open("wb") as target:
            for _ in range(frames // 4096):
                target.write(packet * 4096)
            target.write(packet * (frames % 4096))
        lengths = [rate, total // 2, total - rate - total // 2]
        chapters, _ = chapter_metadata(root, [(length, 0) for length in lengths], rate)
        output = f"{total}.m4b"
        probe.mux(["-i", "long.aac"], "chapters.txt", output, ["-c:a", "copy"], timeout=900)
        verify_index(root / output)
        info = probe.probe(output, "-select_streams", "a:0", "-show_streams", "-show_chapters")
        assert int(info["streams"][0]["duration_ts"]) == total, info["streams"][0]
        assert len(info["chapters"]) == len(chapters), info["chapters"]
        for (start, end, title, _), actual in zip(chapters, info["chapters"]):
            assert actual["tags"]["title"] == title, actual
            assert abs(float(actual["start_time"]) - start / rate) <= .0011, actual
            assert abs(float(actual["end_time"]) - end / rate) <= .0011, actual
        recent = probe.probe(
            output, "-select_streams", "a:0",
            "-read_intervals", f"{total / rate - .125:.9f}%", "-show_packets",
        )["packets"]
        packet_end = int(recent[-1]["pts"]) + int(recent[-1]["duration"])
        assert packet_end == total, recent[-1]
        progress = run(
            [probe.ffmpeg, "-nostdin", "-v", "error", "-xerror", "-i", output,
             "-map", "0:a:0", "-af", f"asettb=1/{rate},asetpts=N",
             "-progress", "pipe:1", "-f", "null", "-"],
            root, timeout=900,
        ).decode()
        end_us = int([line.split("=")[1] for line in progress.splitlines()
                      if line.startswith("out_time_us=") and not line.endswith("N/A")][-1])
        decoded_samples = round(end_us * rate / 1_000_000)
        assert decoded_samples == total, (decoded_samples, total)
        report.append({"sampleBoundary": total, "lastPacketEndPTS": packet_end,
                       "decodedSamples": decoded_samples, "chapters": len(chapters)})
        (root / output).unlink()
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--encoder", choices=("aac", "aac_at"), default="aac")
    parser.add_argument("--profile", choices=("compact", "detail", "stereo"), default="compact")
    parser.add_argument("--chapters", type=int, choices=(3, 302), default=3)
    cli_args = parser.add_mutually_exclusive_group()
    cli_args.add_argument("--mac-cli", type=Path, help="Fertige Mac-CLI für drei zusätzliche Referenzkapitel.")
    cli_args.add_argument("--rust-cli", type=Path, help="Fertige Windows-CLI für dieselben Projekteingaben.")
    parser.add_argument("--silence", action="store_true", help="Fügt im mittleren Kapitel 100 ms Stille ein.")
    parser.add_argument("--sample-boundary", action="store_true", help="Dekodiert zwei Bücher um 2³² Samples.")
    args = parser.parse_args()
    if args.sample_boundary and (args.profile != "compact" or args.encoder != "aac" or args.mac_cli or args.rust_cli):
        parser.error("--sample-boundary benötigt das native AAC-Kompaktprofil")
    if args.silence and (args.mac_cli or args.rust_cli or args.sample_boundary):
        parser.error("--silence gehört zur kurzen bzw. 302-Kapitel-FFmpeg-Probe")
    if args.mac_cli and args.chapters != 3:
        parser.error("--mac-cli benötigt --chapters 3")
    profiles = {"compact": (32000, 1, "48k"), "detail": (44100, 1, "96k"), "stereo": (48000, 2, "192k")}
    with tempfile.TemporaryDirectory(prefix="kloeppler-audio-") as directory:
        probe = AudioProbe(Path(directory), args.ffmpeg, args.ffprobe, *profiles[args.profile])
        if args.sample_boundary:
            report = verify_sample_boundary(probe)
        else:
            cli = args.mac_cli or args.rust_cli
            report = verify(probe, args.encoder, args.chapters, cli and cli.resolve(),
                            "mac" if args.mac_cli else "rust", args.silence)
    print(json.dumps({"encoder": args.encoder, "profile": args.profile, "results": report}, indent=2))


if __name__ == "__main__":
    main()
