use super::{check_cancel, io_error, Input, Media, FRAME};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread;

const BLOCK_SAMPLES: u64 = 256 * FRAME;
const PREROLL: u64 = 4 * FRAME;
const POSTROLL: u64 = 2 * FRAME;

/// Der Aufrufer begrenzt die Länge jedes Batches und damit Prozesszahl und RAM.
pub(super) fn each<T: Send, R: Send>(
    items: impl Iterator<Item = T>,
    worker: impl Fn(T) -> Result<R, String> + Sync,
) -> Result<Vec<R>, String> {
    thread::scope(|scope| {
        let handles = items
            .map(|item| scope.spawn(|| worker(item)))
            .collect::<Vec<_>>();
        let mut results = Vec::with_capacity(handles.len());
        let mut first_error = None;
        for handle in handles {
            match handle
                .join()
                .unwrap_or_else(|_| Err("Medienworker beendet.".into()))
            {
                Ok(value) => results.push(value),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(results), Err)
    })
}

pub(super) fn encode(
    media: &Media<'_>,
    concat: &Path,
    gain: f64,
    workers: usize,
) -> Result<PathBuf, String> {
    let source = media.work.join("group.pcm");
    let mut command = media.ffmpeg();
    Input::Concat(concat).apply(&mut command, media.sample_rate());
    command
        .args(["-map", "0:a:0", "-af"])
        .arg(format!("asetpts=N/SR/TB,volume={gain}dB"));
    media.format_pcm(&mut command);
    command.args(["-f", "s16le"]).arg(&source);
    media.execute(&mut command)?;

    let stride = u64::from(2 * media.channels());
    let bytes = source.metadata().map_err(io_error)?.len();
    if bytes == 0 || bytes % stride != 0 {
        return Err("Ungültige PCM-Länge für die parallele Kodierung.".into());
    }
    let samples = bytes / stride;
    let output = media.work.join("group.aac");
    let mut joined = BufWriter::new(File::create(&output).map_err(io_error)?);
    let mut blocks = (0..samples).step_by(BLOCK_SAMPLES as usize);
    loop {
        check_cancel(media.cancel)?;
        let batch = blocks.by_ref().take(workers).collect::<Vec<_>>();
        if batch.is_empty() {
            break;
        }
        let buffers = each(batch.into_iter(), |start| {
            block(media, &source, start, samples, stride)
        })?;
        for bytes in buffers {
            joined.write_all(&bytes).map_err(io_error)?;
        }
    }
    joined.flush().map_err(io_error)?;
    fs::remove_file(source).map_err(io_error)?;
    Ok(output)
}

fn block(
    media: &Media<'_>,
    source: &Path,
    start: u64,
    total: u64,
    stride: u64,
) -> Result<Vec<u8>, String> {
    check_cancel(media.cancel)?;
    let left = start.saturating_sub(PREROLL);
    let end = (start + BLOCK_SAMPLES).min(total);
    let right = (end + POSTROLL).min(total);
    let mut pcm = vec![0; ((right - left) * stride) as usize];
    let mut file = File::open(source).map_err(io_error)?;
    file.seek(SeekFrom::Start(left * stride))
        .map_err(io_error)?;
    file.read_exact(&mut pcm).map_err(io_error)?;
    let raw = media.work.join(format!("block-{start}.pcm"));
    fs::write(&raw, pcm).map_err(io_error)?;
    let mut command = media.ffmpeg();
    command
        .args(["-f", "s16le", "-ar"])
        .arg(media.sample_rate().to_string());
    command
        .arg("-ac")
        .arg(media.channels().to_string())
        .arg("-i")
        .arg(&raw);
    media.format_aac(&mut command);
    command.args(["-f", "adts", "pipe:1"]);
    let result = media.execute(&mut command)?;
    fs::remove_file(raw).map_err(io_error)?;
    let frames = frames(&result.stdout)?;
    if frames.len() as u64 != 1 + (right - left).div_ceil(FRAME) {
        return Err("Unerwartete Paketzahl im nativen AAC-Encoder.".into());
    }
    // Ein AAC-Vorlaufrahmen plus PCM-Kontext links und rechts. Nur der
    // allererste Vorlauf bleibt als Decoderkontext für die MP4-Edit-Liste.
    let skip = if start == 0 {
        0
    } else {
        1 + (start - left) / FRAME
    };
    let keep = (end - start).div_ceil(FRAME) + u64::from(start == 0);
    let retained = &frames[skip as usize..(skip + keep) as usize];
    let first = retained.first().ok_or("AAC-Block ohne Ausgabepakete.")?;
    let last = retained.last().ok_or("AAC-Block ohne Ausgabepakete.")?;
    Ok(result.stdout[first.start..last.end].to_vec())
}

fn frames(content: &[u8]) -> Result<Vec<std::ops::Range<usize>>, String> {
    let mut frames = Vec::new();
    let mut start = 0;
    while start < content.len() {
        let header = content
            .get(start..start + 7)
            .ok_or("Unvollständiges ADTS-Paket.")?;
        if header[0] != 255 || header[1] & 0xF7 != 0xF1 || header[6] & 3 != 0 {
            return Err("ADTS-Paket mit unerwartetem Format.".into());
        }
        let length = usize::from(header[3] & 3) << 11
            | usize::from(header[4]) << 3
            | usize::from(header[5] >> 5);
        if length <= 7 || length > content.len() - start {
            return Err("Ungültige ADTS-Paketlänge.".into());
        }
        frames.push(start..start + length);
        start += length;
    }
    Ok(frames)
}
