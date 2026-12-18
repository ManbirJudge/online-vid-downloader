# Online Video Downloader
An HLS video downloader.\
Requires `ffmpeg`.

## Features
- Parallel segment downloading.
- Retries and timeouts.
- Custom headers.
- Master playlists and AES128 decryption.

Use `--help` command for arguments.

## TODOs
- Resume-bility
- Better temporary files

## Implementation Details
- `tokio` for concurrency.
- `reqwest` for HTTP.
- `clap` for command-line argument parsing.
- `indicatif` for progress bar.
- `m3u8-rs` for `.m3u8` file parsing.