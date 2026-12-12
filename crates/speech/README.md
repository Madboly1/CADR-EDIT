# filmcraft-speech

The verified model downloader the neural-voices (Kokoro) text-to-speech path uses. Speech-to-text
is not part of FilmCraft: transcripts come from outside the app, so this crate carries no
recogniser.

- `models::ModelFile`: one pinned model file (name, URL, SHA-256, size).
- `models::download_files` (feature `download`): streams each missing file into `<name>.part`,
  checks its SHA-256 and size, then renames it into place. Pure-Rust TLS (ureq + rustls +
  RustCrypto) with the operating system's certificate verifier.
- `downmix`: mixes a multi-channel buffer down to mono.

Weights are never bundled with FilmCraft or committed to the repository. The feature is off by
default and is never enabled for wasm (`cargo xtask wasm` checks the crate without it).
