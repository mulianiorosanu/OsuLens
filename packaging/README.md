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

Attach the binaries and `public-<calc>.msp` to a release of `mulianiorosanu/OsuLens`. `.github/workflows/release.yml`
automatically carries `public-<calc>.msp` forward across `v*` releases of `mulianiorosanu/OsuLens` while `CALC_ID` is
unchanged (and can backfill an existing tag via `workflow_dispatch`'s `attach_population_to_tag` input). Every calculator
change (`CALC_ID`) needs a new `public-<calc>.msp`. The release tag must be `v<Cargo version>`: each app downloads its pack
from its own tag (falling back to `releases/latest` of `mulianiorosanu/OsuLens`). Releases carry only their own binaries and
pack, never older packs.
