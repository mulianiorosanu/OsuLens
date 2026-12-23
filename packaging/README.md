# Releasing

Everything lands in `dist/` (gitignored). Nothing here uploads.

1. Linux: `cargo build --release -p ms-app`, copy `target/release/osulens` to `dist/osulens-linux-x86_64`.
2. Windows: `cargo build --release -p ms-app`, copy `target/release/osulens.exe` to `dist/OsuLens.exe` (or cross-compile with `--target x86_64-pc-windows-gnu`, which needs `gcc-mingw-w64-x86-64`). CI automates both platforms in `.github/workflows/release.yml` on `v*` tags.
   Check it under Wine in a throwaway prefix; `wineserver -k` ends explorer/services, which otherwise outlive the test:
   `P=$(mktemp -d); export WINEPREFIX=$P WINEARCH=win64; wine64 wineboot -u && xvfb-run -a wine64 dist/OsuLens.exe
   --self-test; wineserver -k; wineserver -w; rm -rf "$P"` → `self-test OK <calc>`.
3. Population data: `cargo run --release -p ms-tools --bin release_public -- <public.msp> dist` writes
   `dist/public-<calc>.msp` without the builder's own scores.
4. Public source: `cargo run --release -p ms-tools --bin export_public -- <a clone of the public repo>`.

Attach the two binaries and `public-<calc>.msp` to a release of `mulianiorosanu/OsuLens`. Every calculator change needs a new
`public-<calc>.msp`. The release tag must be `v<Cargo version>`: each app downloads its pack from its own tag. Releases
carry only their own binaries and pack, never older packs.
