use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use transcribe_engine::CancelToken;

use crate::audio::resample_to_16k;
use crate::history::SAMPLE_RATE_HZ;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wma", "aiff", "aif", "mka",
];

pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "ts", "mts", "m2ts", "mpeg", "mpg",
    "3gp", "ogv",
];

pub const SUPPORTED_MEDIA_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wma", "aiff", "aif", "mka", "mp4",
    "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "ts", "mts", "m2ts", "mpeg", "mpg", "3gp",
    "ogv",
];

pub fn is_supported_media_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| SUPPORTED_MEDIA_EXTENSIONS.contains(&ext.as_str()))
}

pub fn decode_audio_file_to_16k(
    path: &Path,
    cancel: &CancelToken,
) -> Result<(Vec<f32>, u64), String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".to_string());
    }

    match decode_with_symphonia(path, cancel) {
        Ok(res) => return Ok(res),
        Err(err) if err == "Cancelled" => return Err(err),
        Err(symphonia_err) => {
            tracing::debug!(
                "Symphonia could not decode {} ({symphonia_err}); trying OS/ffmpeg fallback",
                path.display()
            );

            #[cfg(target_os = "windows")]
            {
                match decode_with_windows_media_foundation(path, cancel) {
                    Ok(res) => return Ok(res),
                    Err(err) if err == "Cancelled" => return Err(err),
                    Err(mf_err) => {
                        tracing::debug!(
                            "Windows Media Foundation fallback failed for {}: {mf_err}",
                            path.display()
                        );
                    }
                }
            }

            match decode_with_ffmpeg(path, cancel) {
                Ok(res) => Ok(res),
                Err(err) if err == "Cancelled" => Err(err),
                Err(ffmpeg_err) => Err(format!(
                    "Could not decode audio track from file ({symphonia_err}). {ffmpeg_err}"
                )),
            }
        }
    }
}

fn decode_with_symphonia(path: &Path, cancel: &CancelToken) -> Result<(Vec<f32>, u64), String> {
    let file = File::open(path).map_err(|e| format!("Could not open media file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Unsupported or unreadable media container ({e})"))?;

    let mut format = probed.format;
    // Prefer a track that carries audio parameters (sample_rate / channels) so
    // video containers with video tracks before audio tracks select the audio track.
    let track = format
        .tracks()
        .iter()
        .find(|t| {
            t.codec_params.codec != CODEC_TYPE_NULL
                && (t.codec_params.sample_rate.is_some() || t.codec_params.channels.is_some())
        })
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| "No supported audio track found in file".to_string())?;

    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(0);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Audio codec is not natively supported ({e})"))?;

    let mut mono_pcm: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_string());
        }

        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => {
                if !mono_pcm.is_empty() {
                    tracing::warn!("Audio decode stopped early with error: {err}");
                    break;
                }
                return Err(format!("Failed reading media packets: {err}"));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                if sample_rate == 0 {
                    sample_rate = spec.rate;
                }
                let packet_channels = spec.channels.count().max(1);
                if channels == 0 {
                    channels = packet_channels;
                }

                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }

                let buf = sample_buf.get_or_insert_with(|| {
                    SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
                });
                if buf.capacity() < frames * packet_channels {
                    *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                }
                buf.copy_interleaved_ref(decoded);
                let interleaved = buf.samples();

                if packet_channels == 1 {
                    mono_pcm.extend_from_slice(interleaved);
                } else {
                    mono_pcm.reserve(frames);
                    for frame in interleaved.chunks(packet_channels) {
                        let sum: f32 = frame.iter().copied().sum();
                        mono_pcm.push(sum / frame.len().max(1) as f32);
                    }
                }
            }
            Err(SymphoniaError::DecodeError(msg)) => {
                tracing::debug!("Skipping corrupt audio packet: {msg}");
                continue;
            }
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => return Err(format!("Audio decode error: {err}")),
        }
    }

    if mono_pcm.is_empty() || sample_rate == 0 {
        return Err("File contains no decodable audio samples".to_string());
    }

    let pcm_16k = resample_to_16k(&mono_pcm, sample_rate);
    let duration_ms = ((pcm_16k.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;
    Ok((pcm_16k, duration_ms))
}

#[cfg(target_os = "windows")]
fn decode_with_windows_media_foundation(
    path: &Path,
    cancel: &CancelToken,
) -> Result<(Vec<f32>, u64), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaType, IMFSourceReader, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION,
        MFAudioFormat_Float, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio,
        MFSTARTUP_LITE, MFShutdown, MFStartup,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::PCWSTR;

    struct ComMfGuard {
        com_ok: bool,
        mf_ok: bool,
    }
    impl Drop for ComMfGuard {
        fn drop(&mut self) {
            unsafe {
                if self.mf_ok {
                    let _ = MFShutdown();
                }
                if self.com_ok {
                    CoUninitialize();
                }
            }
        }
    }

    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mf_res = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        if let Err(err) = mf_res {
            if com_ok {
                CoUninitialize();
            }
            return Err(format!("Media Foundation init failed: {err}"));
        }
        let _guard = ComMfGuard {
            com_ok,
            mf_ok: true,
        };

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);

        let reader: IMFSourceReader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None)
            .map_err(|e| format!("Media Foundation could not open file: {e}"))?;

        let all_streams = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
        let first_audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader
            .SetStreamSelection(all_streams, false)
            .map_err(|e| format!("MF deselect streams failed: {e}"))?;
        reader
            .SetStreamSelection(first_audio, true)
            .map_err(|e| format!("No audio stream found in media file: {e}"))?;

        let partial: IMFMediaType =
            MFCreateMediaType().map_err(|e| format!("MFCreateMediaType failed: {e}"))?;
        partial
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(|e| e.to_string())?;
        partial
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)
            .map_err(|e| e.to_string())?;
        reader
            .SetCurrentMediaType(first_audio, None, &partial)
            .map_err(|e| format!("MF could not configure float PCM output: {e}"))?;

        let out_type = reader
            .GetCurrentMediaType(first_audio)
            .map_err(|e| format!("MF could not read output media type: {e}"))?;
        let sample_rate = out_type
            .GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)
            .unwrap_or(SAMPLE_RATE_HZ);
        let channels = out_type
            .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
            .unwrap_or(1)
            .max(1) as usize;

        let mut mono_pcm = Vec::new();
        loop {
            if cancel.is_cancelled() {
                return Err("Cancelled".to_string());
            }
            let mut flags: u32 = 0;
            let mut sample = None;
            reader
                .ReadSample(
                    first_audio,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )
                .map_err(|e| format!("MF ReadSample failed: {e}"))?;

            if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
                break;
            }
            let Some(sample) = sample else {
                continue;
            };
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|e| format!("MF buffer conversion failed: {e}"))?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer
                .Lock(&mut ptr, None, Some(&mut len))
                .map_err(|e| format!("MF buffer lock failed: {e}"))?;
            let byte_slice = std::slice::from_raw_parts(ptr, len as usize);
            let float_count = byte_slice.len() / 4;
            let frame_count = float_count / channels;
            mono_pcm.reserve(frame_count);
            for frame_idx in 0..frame_count {
                let mut sum = 0.0f32;
                for c in 0..channels {
                    let b = (frame_idx * channels + c) * 4;
                    let s = f32::from_le_bytes([
                        byte_slice[b],
                        byte_slice[b + 1],
                        byte_slice[b + 2],
                        byte_slice[b + 3],
                    ]);
                    sum += s;
                }
                mono_pcm.push(sum / channels as f32);
            }
            let _ = buffer.Unlock();
        }

        if mono_pcm.is_empty() || sample_rate == 0 {
            return Err("Media Foundation extracted no audio samples".to_string());
        }
        let pcm_16k = resample_to_16k(&mono_pcm, sample_rate);
        let duration_ms = ((pcm_16k.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;
        Ok((pcm_16k, duration_ms))
    }
}

fn decode_with_ffmpeg(path: &Path, cancel: &CancelToken) -> Result<(Vec<f32>, u64), String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            &SAMPLE_RATE_HZ.to_string(),
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|_| {
        "Install FFmpeg on PATH to decode less common video/audio codecs (such as Opus, AC-3, or FLV).".to_string()
    })?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "FFmpeg stdout unavailable".to_string())?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".to_string());
        }
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Failed reading FFmpeg output: {err}"));
            }
        }
    }

    let status = child
        .wait()
        .map_err(|e| format!("Failed waiting for FFmpeg: {e}"))?;
    if !status.success() || raw.len() < 4 {
        let mut stderr_msg = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut stderr_msg);
        }
        let detail = stderr_msg.trim();
        return Err(if detail.is_empty() {
            "FFmpeg could not extract an audio track from this file.".to_string()
        } else {
            format!("FFmpeg failed: {}", detail.chars().take(180).collect::<String>())
        });
    }

    let pcm_16k: Vec<f32> = raw
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let duration_ms = ((pcm_16k.len() as u128 * 1000) / SAMPLE_RATE_HZ as u128) as u64;
    Ok((pcm_16k, duration_ms))
}

pub fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err("Invalid base64 character in uploaded file.".to_string()),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};

    #[test]
    fn supported_extension_check_matches_audio_and_video_formats() {
        assert!(is_supported_media_path(Path::new("clip.wav")));
        assert!(is_supported_media_path(Path::new("CLIP.MP3")));
        assert!(is_supported_media_path(Path::new("meeting.m4a")));
        assert!(is_supported_media_path(Path::new("video.mp4")));
        assert!(is_supported_media_path(Path::new("screen.mov")));
        assert!(is_supported_media_path(Path::new("recording.mkv")));
        assert!(is_supported_media_path(Path::new("clip.webm")));
        assert!(is_supported_media_path(Path::new("capture.avi")));
        assert!(is_supported_media_path(Path::new("demo.wmv")));
        assert!(!is_supported_media_path(Path::new("notes.txt")));
        assert!(!is_supported_media_path(Path::new("model.gguf")));
    }

    #[test]
    fn decodes_stereo_44k_wav_to_16k_mono() {
        let tmp = std::env::temp_dir().join(format!(
            "hush-audio-decode-test-{}.wav",
            std::process::id()
        ));
        let spec = WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        {
            let mut writer = WavWriter::create(&tmp, spec).expect("create test wav");
            for i in 0..44_100 {
                let t = i as f32 / 44_100.0;
                let s = (t * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                let q = (s * i16::MAX as f32) as i16;
                writer.write_sample(q).unwrap();
                writer.write_sample(q).unwrap();
            }
            writer.finalize().unwrap();
        }

        let (pcm, duration_ms) =
            decode_audio_file_to_16k(&tmp, &CancelToken::new()).expect("decode test wav");
        let _ = std::fs::remove_file(&tmp);

        assert!((pcm.len() as isize - 16_000).abs() <= 4);
        assert!((duration_ms as i64 - 1000).abs() <= 5);
    }

    #[test]
    fn base64_decoder_roundtrips_standard_input() {
        assert_eq!(decode_base64_bytes("SGVsbG8sIEh1c2gh").unwrap(), b"Hello, Hush!");
        assert_eq!(decode_base64_bytes("UklGRg==").unwrap(), b"RIFF");
    }
}
