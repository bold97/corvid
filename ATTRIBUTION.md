# Attribution

Corvid is independent software. It contains no code, artwork, icons, sounds, text, or private data
formats from Foxmail or any other mail client.

## Icons and artwork

- UI icons: TODO — original drawings or an openly licensed set. Record the set, version, license,
  and source in `assets/icons/SOURCES.txt`.
- App icon: TODO — original, with the source file and license.

## Fonts

- TODO — list every bundled font, its license, and where it came from. Prefer fonts already on
  the system, or SIL OFL fonts with the license text.

## Test data

- EML/MBOX/ICS/vCard fixtures: TODO — synthetic, public-domain, or openly licensed. Record the
  source and license in `tools/lab/fixtures/SOURCES.txt`. Never commit a real person's mail.

## Rust crates

- See the workspace `Cargo.lock` and `apps/corvid-gpui/Cargo.lock`. A `cargo deny` check and an
  SBOM are part of the release checklist.
- The GPUI native shell uses `gpui-kit` 0.13 / `gpui-component` and the GPUI 0.3.16 snapshot
  (Apache-2.0) from the Zed and GPUI Kit projects. Its icons are Unicode text, not bundled
  artwork; text uses the operating system's fonts.

## Reference client

- Foxmail is a trademark of its owner. Corvid is not affiliated with, endorsed by, or connected to
  Tencent or Foxmail. The name is used only to describe the workflow being reimplemented.
