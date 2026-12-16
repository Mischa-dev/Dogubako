//! Video, audio and speech tools for Dogubako, built on FFmpeg, whisper.cpp,
//! Piper and the WebRTC voice activity detector.

#![allow(clippy::too_many_arguments)]

use dogubako_core::prelude::*;

pub mod audio;
#[cfg(target_os = "wasi")]
mod browser_ffmpeg;
pub mod ffmpeg;
#[cfg(not(target_os = "wasi"))]
pub mod speech;
pub mod subtitles;
#[cfg(not(target_os = "wasi"))]
pub mod url_transcript;
pub mod vad;
pub mod video;

/// All tools provided by this crate.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    let mut v = vec![];
    v.extend(video::tools());
    v.extend(audio::tools());
    v.extend(subtitles::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(speech::tools());
    v.extend(vad::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(url_transcript::tools());
    v
}
