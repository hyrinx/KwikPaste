//! 复制成功提示音：内嵌双声道 16-bit PCM WAV，或播放用户导入的自定义 WAV，按平方曲线调整音量。
//!
//! 左右声道使用相同样本，避免面向耳机 L/R 的 APO 配置遇到单声道 C 布局。
//! 每段内置 WAV 开头都有 200 ms 静音：输出设备省电休眠后要几百毫秒才醒，0.1 秒的提示音会被整段吞掉。
//! Windows 用异步 `PlaySoundW`；macOS 在短命线程里持有 `NSSound` 到播放结束。
//! 调用方（包括偏好页试听）不等待音频设备。

use kwikpaste_core::settings::CopySoundTone;
#[cfg(target_os = "macos")]
use kwikpaste_core::sound::perceptual_gain;
use kwikpaste_core::sound::scale_pcm_wav;

const COPY_SOUND: &[u8] = include_bytes!("../assets/sounds/copy.wav");

fn tone_wav(tone: CopySoundTone) -> &'static [u8] {
    match tone {
        CopySoundTone::Classic => COPY_SOUND,
        CopySoundTone::Chirp => include_bytes!("../assets/sounds/chirp.wav"),
        CopySoundTone::Bubble => include_bytes!("../assets/sounds/bubble.wav"),
        CopySoundTone::Chime => include_bytes!("../assets/sounds/chime.wav"),
        CopySoundTone::Tick => include_bytes!("../assets/sounds/tick.wav"),
        CopySoundTone::Custom => COPY_SOUND,
    }
}

/// 静音提示音缓存：音色、音量、导入的自定义 WAV 与缩放后的副本。
#[cfg(target_os = "windows")]
type CopySoundCache = (CopySoundTone, u8, Option<Vec<u8>>, Vec<u8>);

/// 异步播放一次复制提示音；静音直接返回，失败只记日志。
///
/// `SND_ASYNC` 播放期间系统一直读这段内存，所以缩放后的副本存在静态里，
/// 换音色、自定义文件或音量时先停掉正在播的声音再释放旧副本。不加 `SND_NOSTOP`：新的播放替换上一段声音。
#[cfg(target_os = "windows")]
pub fn play_copy(tone: CopySoundTone, volume_percent: u8, custom_wav: Option<Vec<u8>>) {
    use std::sync::Mutex;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    use windows::core::PCWSTR;

    static SCALED: Mutex<Option<CopySoundCache>> = Mutex::new(None);

    let volume_percent = volume_percent.min(100);
    if volume_percent == 0 {
        return;
    }
    let mut scaled = SCALED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let hit = scaled
        .as_ref()
        .is_some_and(|(cached_tone, percent, cached_wav, _)| {
            *cached_tone == tone
                && *percent == volume_percent
                && cached_wav.as_deref() == custom_wav.as_deref()
        });
    if !hit {
        let source = custom_wav.as_deref().unwrap_or_else(|| tone_wav(tone));
        let next = match scale_pcm_wav(source, volume_percent) {
            Ok(bytes) => bytes.into_owned(),
            Err(err) => {
                log::warn!("the copy sound data is invalid: {err}");
                return;
            }
        };
        // 传空指针会同步停掉当前声音，之后旧副本才能释放。
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_NODEFAULT);
        }
        *scaled = Some((tone, volume_percent, custom_wav, next));
    }
    let Some((_, _, _, bytes)) = scaled.as_ref() else {
        return;
    };
    let played = unsafe {
        PlaySoundW(
            PCWSTR(bytes.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if !played.as_bool() {
        log::warn!("the copy sound could not be played");
    }
}

/// 异步播放一次复制提示音；静音不创建线程，失败只记日志。
#[cfg(target_os = "macos")]
pub fn play_copy(tone: CopySoundTone, volume_percent: u8, custom_wav: Option<Vec<u8>>) {
    if volume_percent == 0 {
        return;
    }
    let bytes = custom_wav.unwrap_or_else(|| tone_wav(tone).to_vec());
    let spawned = std::thread::Builder::new()
        .name("copy-sound".to_owned())
        .spawn(move || {
            if let Err(err) = mac::play_until_done(&bytes, perceptual_gain(volume_percent)) {
                log::warn!("the copy sound could not be played: {err}");
            }
        });
    if let Err(err) = spawned {
        log::warn!("the copy sound thread could not start: {err}");
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::time::{Duration, Instant};

    use objc2::AllocAnyThread as _;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSData;

    /// 播放超过这个时长就不再等（提示音本身不到半秒）。
    const MAX_WAIT: Duration = Duration::from_secs(5);

    pub(super) fn decode(bytes: &[u8]) -> Option<Retained<NSSound>> {
        let data = NSData::with_bytes(bytes);
        NSSound::initWithData(NSSound::alloc(), &data)
    }

    /// 解码、设置增益后播放，阻塞到放完。
    pub(super) fn play_until_done(bytes: &[u8], gain: f32) -> Result<(), &'static str> {
        autoreleasepool(|_| {
            let sound = decode(bytes).ok_or("the sound data could not be decoded")?;
            sound.setVolume(gain);
            if !sound.play() {
                return Err("NSSound refused to play");
            }
            let deadline = Instant::now() + MAX_WAIT;
            while sound.isPlaying() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            if sound.isPlaying() {
                sound.stop();
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    const TONES: [CopySoundTone; 5] = [
        CopySoundTone::Classic,
        CopySoundTone::Chirp,
        CopySoundTone::Bubble,
        CopySoundTone::Chime,
        CopySoundTone::Tick,
    ];

    #[test]
    fn embedded_tones_are_stereo_pcm() {
        for tone in TONES {
            // fmt 块：PCM（1）、双声道（2）。
            assert_eq!(&tone_wav(tone)[20..24], &[1, 0, 2, 0], "{tone:?}");
        }
    }

    #[test]
    fn full_volume_borrows_original_including_embedded_waves() {
        for (tone, percent) in TONES
            .into_iter()
            .flat_map(|tone| [(tone, 100), (tone, 255)])
        {
            let wav = tone_wav(tone);
            let scaled = scale_pcm_wav(wav, percent).unwrap();
            assert!(matches!(scaled, Cow::Borrowed(_)));
            assert_eq!(scaled.as_ptr(), wav.as_ptr());
        }
    }

    /// 只解码不播放：CI 的 macOS 机器上验证 NSSound 认得 WAV 和音量 setter 的签名。
    #[cfg(target_os = "macos")]
    #[test]
    fn nssound_decodes_and_sets_volume_without_playing() {
        for tone in TONES {
            let sound = mac::decode(tone_wav(tone)).expect("NSSound decodes every tone");
            sound.setVolume(perceptual_gain(50));
            assert_eq!(sound.volume(), 0.25);
            assert!(sound.duration() > 0.0);
        }
    }
}
