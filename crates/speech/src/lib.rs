//! Model downloads: the pinned file list and the verified HTTPS downloader.
//!
//! Speech-to-text is not part of FilmCraft, so this crate no longer carries a recogniser. It
//! survives because the neural-voices (Kokoro) text-to-speech models are fetched through the same
//! verified downloader the engine runs after the user confirms the size, the source URL and the
//! licence. Weights are never bundled with FilmCraft or committed to the repository, and every
//! file is checked against its pinned SHA-256 and size before it is renamed into place.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod models;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpeechError {
    #[error("stopped")]
    Cancelled,
    #[error("download: {0}")]
    Download(String),
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for SpeechError {
    fn from(e: std::io::Error) -> Self {
        SpeechError::Io(e.to_string())
    }
}

/// Mix a multi-channel buffer down to mono.
pub fn downmix(channels: &[Vec<f32>]) -> Vec<f32> {
    let n = channels.iter().map(Vec::len).min().unwrap_or(0);
    if channels.len() == 1 {
        return channels[0][..n].to_vec();
    }
    let k = 1.0 / channels.len().max(1) as f32;
    (0..n).map(|i| channels.iter().map(|c| c[i]).sum::<f32>() * k).collect()
}
