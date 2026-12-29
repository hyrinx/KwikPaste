//! 提示音的 WAV 校验、音量缩放与自定义音色私有化导入。
//!
//! 播放实现在 `kwikpaste-os`，但导入校验和缩放规则由 core 统一持有，
//! 两端共用同一套 16-bit PCM 约束；用户选中的文件按内容 hash 复制到配置目录，
//! 设置里只存文件名，原文件被移动或删除也不影响播放。

use std::borrow::Cow;
use std::io::Write;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context as _, anyhow};

use crate::{AppError, Result};

/// 自定义提示音的文件大小上限（2 MiB，16-bit PCM 下足够数秒）。
pub const MAX_CUSTOM_WAV_BYTES: usize = 2 * 1024 * 1024;

/// 百分比转换为感知音量增益；手改配置超出上限时按满音量处理。
pub fn perceptual_gain(percent: u8) -> f32 {
    let normalized = f32::from(percent.min(100)) / 100.0;
    normalized * normalized
}

/// 校验 16-bit PCM WAV 并返回完整 RIFF/WAVE 的 PCM 数据范围，允许附加块及奇数长度块的填充字节。
pub fn validate_pcm_wav(bytes: &[u8]) -> std::result::Result<Range<usize>, &'static str> {
    fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            bytes.get(offset..offset + 2)?.try_into().ok()?,
        ))
    }
    fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }

    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a RIFF/WAVE file");
    }
    let end = (u32_at(bytes, 4).ok_or("missing RIFF size")? as usize)
        .checked_add(8)
        .filter(|end| *end >= 12 && *end <= bytes.len())
        .ok_or("truncated RIFF file")?;
    let mut offset: usize = 12;
    let mut block_align = None;
    let mut data = None;
    while offset < end {
        let header_end = offset
            .checked_add(8)
            .filter(|next| *next <= end)
            .ok_or("truncated chunk header")?;
        let id = bytes.get(offset..offset + 4).ok_or("missing chunk id")?;
        let length = u32_at(bytes, offset + 4).ok_or("missing chunk size")? as usize;
        let chunk_end = header_end
            .checked_add(length)
            .filter(|next| *next <= end)
            .ok_or("truncated chunk data")?;
        let chunk = bytes
            .get(header_end..chunk_end)
            .ok_or("missing chunk data")?;
        match id {
            b"fmt " => {
                if block_align.is_some()
                    || length < 16
                    || u16_at(chunk, 0) != Some(1)
                    || u16_at(chunk, 14) != Some(16)
                {
                    return Err("expected one 16-bit PCM format chunk");
                }
                let channels = u16_at(chunk, 2).ok_or("missing channels")?;
                let align = u16_at(chunk, 12).ok_or("missing block alignment")?;
                if channels == 0
                    || channels.checked_mul(2) != Some(align)
                    || u32_at(chunk, 4).unwrap_or(0) == 0
                {
                    return Err("invalid PCM format");
                }
                block_align = Some(usize::from(align));
            }
            b"data" => {
                if data.is_some() {
                    return Err("multiple PCM data chunks");
                }
                data = Some(header_end..chunk_end);
            }
            _ => {}
        }
        offset = chunk_end
            .checked_add(length % 2)
            .filter(|next| *next <= end)
            .ok_or("missing chunk padding")?;
    }
    let align = block_align.ok_or("missing PCM format chunk")?;
    let data = data.ok_or("missing PCM data chunk")?;
    if data.is_empty() || !data.len().is_multiple_of(align) {
        return Err("incomplete PCM samples");
    }
    Ok(data)
}

/// 只缩放 PCM 样本，保留所有头和其它块；满音量直接借用原始字节，不分配副本。
pub fn scale_pcm_wav(
    bytes: &[u8],
    percent: u8,
) -> std::result::Result<Cow<'_, [u8]>, &'static str> {
    let data = validate_pcm_wav(bytes)?;
    if percent >= 100 {
        return Ok(Cow::Borrowed(bytes));
    }
    let gain = perceptual_gain(percent);
    let mut scaled = bytes.to_vec();
    let samples = scaled.get_mut(data).ok_or("missing PCM data")?;
    for sample in samples.chunks_exact_mut(2) {
        let pair: &mut [u8; 2] = sample.try_into().map_err(|_| "incomplete PCM sample")?;
        let value = (f32::from(i16::from_le_bytes(*pair)) * gain)
            .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        *pair = value.to_le_bytes();
    }
    Ok(Cow::Owned(scaled))
}

/// 校验并私有化一份自定义 WAV，返回 `config_dir` 下的文件名。
///
/// 按字节内容的 blake3 命名，重复导入同一文件不会重复落盘；写入走临时文件，
/// 避免半截文件被播放端读到。
pub fn import_custom_wav(config_dir: &Path, source: &Path) -> Result<String> {
    let bytes = std::fs::read(source)
        .with_context(|| format!("failed to read sound file at {}", source.display()))?;
    if bytes.len() > MAX_CUSTOM_WAV_BYTES {
        return Err(AppError::Other(anyhow!("custom sound exceeds size limit")));
    }
    validate_pcm_wav(&bytes).map_err(|err| AppError::Other(anyhow!("invalid WAV: {err}")))?;

    std::fs::create_dir_all(config_dir)
        .with_context(|| format!("failed to create dir at {}", config_dir.display()))?;
    let digest = blake3::hash(&bytes).to_hex();
    let name = format!("sound-{digest}.wav");
    let target = config_dir.join(&name);
    if target.is_file() {
        return Ok(name);
    }

    let mut temp = tempfile::NamedTempFile::new_in(config_dir)
        .with_context(|| format!("failed to create temp file in {}", config_dir.display()))?;
    temp.write_all(&bytes)
        .context("failed to write custom sound")?;
    temp.as_file()
        .sync_all()
        .context("failed to sync custom sound")?;
    temp.persist(&target)
        .map_err(|err| anyhow!("failed to persist custom sound: {}", err.error))?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 夹具包含一个奇数长度的附加块，避免缩放器依赖固定 WAV 偏移。
    fn wave(samples: &[i16]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVEJUNK\x03\0\0\0abc\0fmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data".to_vec();
        bytes.extend_from_slice(&(samples.len() as u32 * 2).to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes.extend_from_slice(b"JUNK\x02\0\0\0xy");
        let len = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&len.to_le_bytes());
        bytes
    }

    #[test]
    fn perceptual_curve_is_quadratic_and_clamped() {
        assert_eq!(perceptual_gain(0), 0.0);
        assert_eq!(perceptual_gain(100), 1.0);
        assert_eq!(perceptual_gain(50), 0.25);
        assert_eq!(perceptual_gain(255), 1.0);
    }

    #[test]
    fn scales_signed_samples_and_preserves_non_audio_bytes() {
        let bytes = wave(&[0, 10000, -10000, i16::MIN, i16::MAX]);
        let data = validate_pcm_wav(&bytes).unwrap();
        let scaled = scale_pcm_wav(&bytes, 50).unwrap();
        let samples: Vec<i16> = scaled[data.clone()]
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes(pair.try_into().unwrap()))
            .collect();
        assert_eq!(samples, [0, 2500, -2500, -8192, 8191]);
        assert_eq!(&scaled[..data.start], &bytes[..data.start]);
        assert_eq!(&scaled[data.end..], &bytes[data.end..]);
        let silence = scale_pcm_wav(&bytes, 0).unwrap();
        assert!(silence[data].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn stereo_samples_are_scaled_and_missing_or_duplicate_chunks_are_rejected() {
        let mut bytes = wave(&[10000, -10000]);
        bytes[34..36].copy_from_slice(&2_u16.to_le_bytes());
        bytes[44..46].copy_from_slice(&4_u16.to_le_bytes());
        let data = validate_pcm_wav(&bytes).unwrap();
        assert_eq!(
            &scale_pcm_wav(&bytes, 50).unwrap()[data],
            &[0xc4, 0x09, 0x3c, 0xf6]
        );
        let mut no_format = bytes.clone();
        no_format[24..28].copy_from_slice(b"JUNK");
        assert!(scale_pcm_wav(&no_format, 50).is_err());
        let mut no_data = bytes.clone();
        no_data[48..52].copy_from_slice(b"JUNK");
        assert!(scale_pcm_wav(&no_data, 50).is_err());
        let mut wrong_bits = bytes.clone();
        wrong_bits[46..48].copy_from_slice(&8_u16.to_le_bytes());
        assert!(scale_pcm_wav(&wrong_bits, 100).is_err());
        bytes.extend_from_slice(b"data\x04\0\0\0\0\0\0\0");
        let len = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&len.to_le_bytes());
        assert!(scale_pcm_wav(&bytes, 50).is_err());
    }

    #[test]
    fn malformed_and_truncated_waves_are_rejected() {
        let bytes = wave(&[100, -100]);
        for len in 0..bytes.len() {
            assert!(validate_pcm_wav(&bytes[..len]).is_err(), "length {len}");
        }
        let mut bad_format = bytes.clone();
        bad_format[32] = 3;
        assert!(scale_pcm_wav(&bad_format, 100).is_err());
        let mut odd_samples = bytes.clone();
        odd_samples[52..56].copy_from_slice(&3_u32.to_le_bytes());
        assert!(scale_pcm_wav(&odd_samples, 50).is_err());
        let mut overflow = bytes;
        overflow[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(scale_pcm_wav(&overflow, 50).is_err());
        assert!(scale_pcm_wav(b"not a wave", 100).is_err());
    }

    #[test]
    fn imports_valid_wav_by_content_hash_and_rejects_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let valid = dir.path().join("beep.wav");
        let bytes = wave(&[1000, -1000]);
        std::fs::write(&valid, &bytes).unwrap();

        let name = import_custom_wav(&config, &valid).unwrap();
        assert!(name.starts_with("sound-"));
        assert!(name.ends_with(".wav"));
        assert_eq!(std::fs::read(config.join(&name)).unwrap(), bytes);
        assert_eq!(import_custom_wav(&config, &valid).unwrap(), name);

        let invalid = dir.path().join("bad.wav");
        std::fs::write(&invalid, b"not a wave").unwrap();
        assert!(import_custom_wav(&config, &invalid).is_err());

        let missing = dir.path().join("missing.wav");
        assert!(import_custom_wav(&config, &missing).is_err());
    }
}
