# Third-Party Software Notices

Strom-Widget (`Nfinds/strom-widget`) is licensed under the MIT License (see `LICENSE`).
The compiled Windows executable (`Strom-Widget.exe`) statically links open-source Rust crates from crates.io.
No third-party font files are bundled; the interface uses Windows system fonts at runtime (`%WINDIR%\Fonts`).

For all dual- or multi-licensed dependencies, Strom-Widget elects a permissive license branch (preferring `MIT`, then `BSD-3-Clause`, `Apache-2.0`, or `Zlib`).

Generated from `cargo tree --locked --target x86_64-pc-windows-msvc --edges normal,build` (enriched with SPDX and repository metadata from `cargo metadata --format-version 1 --locked`; 154 compiled Windows normal + build dependencies).

---

## 1. Direct Dependencies (11 Crates)

| Crate | Version | SPDX License | Elected License | Repository |
|---|---|---|---|---|
| `chrono` | `0.4.45` | `MIT OR Apache-2.0` | MIT | https://github.com/chronotope/chrono |
| `eframe` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/eframe |
| `egui` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui |
| `image` | `0.25.10` | `MIT OR Apache-2.0` | MIT | https://github.com/image-rs/image |
| `nvml-wrapper` | `0.10.0` | `MIT OR Apache-2.0` | MIT | https://github.com/Cldfire/nvml-wrapper |
| `open` | `5.4.5` | `MIT` | MIT | https://github.com/Byron/open-rs |
| `serde` | `1.0.229` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/serde |
| `serde_json` | `1.0.154` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/json |
| `sysinfo` | `0.32.1` | `MIT` | MIT | https://github.com/GuillaumeGomez/sysinfo |
| `windows` | `0.58.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| `winresource` | `0.1.34` | `MIT` | MIT | https://github.com/BenjaminRi/winresource |

---

## 2. Complete Compiled Windows Dependency Inventory (154 Crates)

| # | Crate | Version | SPDX License | Elected License | Repository |
|---:|---|---|---|---|---|
| 1 | `ab_glyph` | `0.2.32` | `Apache-2.0` | Apache-2.0 | https://github.com/alexheretic/ab-glyph |
| 2 | `ab_glyph_rasterizer` | `0.1.10` | `Apache-2.0` | Apache-2.0 | https://github.com/alexheretic/ab-glyph |
| 3 | `accesskit` | `0.16.3` | `MIT OR Apache-2.0` | MIT | https://github.com/AccessKit/accesskit |
| 4 | `accesskit_consumer` | `0.24.3` | `MIT OR Apache-2.0` | MIT | https://github.com/AccessKit/accesskit |
| 5 | `accesskit_windows` | `0.23.2` | `MIT OR Apache-2.0` | MIT | https://github.com/AccessKit/accesskit |
| 6 | `accesskit_winit` | `0.22.4` | `Apache-2.0` | Apache-2.0 | https://github.com/AccessKit/accesskit |
| 7 | `adler2` | `2.0.1` | `0BSD OR MIT OR Apache-2.0` | MIT | https://github.com/oyvindln/adler2 |
| 8 | `ahash` | `0.8.12` | `MIT OR Apache-2.0` | MIT | https://github.com/tkaitchuck/ahash |
| 9 | `arboard` | `3.7.0` | `MIT OR Apache-2.0` | MIT | https://github.com/1Password/arboard |
| 10 | `arrayvec` | `0.7.8` | `MIT OR Apache-2.0` | MIT | https://github.com/bluss/arrayvec |
| 11 | `autocfg` | `1.5.1` | `Apache-2.0 OR MIT` | MIT | https://github.com/cuviper/autocfg |
| 12 | `bitflags` | `2.13.2` | `MIT OR Apache-2.0` | MIT | https://github.com/bitflags/bitflags |
| 13 | `bytemuck` | `1.25.2` | `Zlib OR Apache-2.0 OR MIT` | MIT | https://github.com/Lokathor/bytemuck |
| 14 | `bytemuck_derive` | `1.12.1` | `Zlib OR Apache-2.0 OR MIT` | MIT | https://github.com/Lokathor/bytemuck |
| 15 | `byteorder-lite` | `0.1.0` | `Unlicense OR MIT` | MIT | https://github.com/image-rs/byteorder-lite |
| 16 | `cfg_aliases` | `0.2.2` | `MIT` | MIT | https://github.com/katharostech/cfg_aliases |
| 17 | `cfg-if` | `1.0.5` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-lang/cfg-if |
| 18 | `chrono` | `0.4.45` | `MIT OR Apache-2.0` | MIT | https://github.com/chronotope/chrono |
| 19 | `clipboard-win` | `5.4.3` | `BSL-1.0` | BSL-1.0 | https://github.com/DoumanAsh/clipboard-win |
| 20 | `crc32fast` | `1.5.5` | `MIT OR Apache-2.0` | MIT | https://github.com/srijs/rust-crc32fast |
| 21 | `cursor-icon` | `1.2.0` | `MIT OR Apache-2.0 OR Zlib` | MIT | https://github.com/rust-windowing/cursor-icon |
| 22 | `darling` | `0.20.11` | `MIT` | MIT | https://github.com/TedDriggs/darling |
| 23 | `darling_core` | `0.20.11` | `MIT` | MIT | https://github.com/TedDriggs/darling |
| 24 | `darling_macro` | `0.20.11` | `MIT` | MIT | https://github.com/TedDriggs/darling |
| 25 | `displaydoc` | `0.2.7` | `MIT OR Apache-2.0` | MIT | https://github.com/yaahc/displaydoc |
| 26 | `document-features` | `0.2.12` | `MIT OR Apache-2.0` | MIT | https://github.com/slint-ui/document-features |
| 27 | `dpi` | `0.1.2` | `Apache-2.0 AND MIT` | Apache-2.0 AND MIT | https://github.com/rust-windowing/winit |
| 28 | `ecolor` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui |
| 29 | `eframe` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/eframe |
| 30 | `egui` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui |
| 31 | `egui_glow` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/egui_glow |
| 32 | `egui-winit` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/egui-winit |
| 33 | `emath` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/emath |
| 34 | `epaint` | `0.29.1` | `MIT OR Apache-2.0` | MIT | https://github.com/emilk/egui/tree/master/crates/epaint |
| 35 | `error-code` | `3.4.0` | `BSL-1.0` | BSL-1.0 | https://github.com/DoumanAsh/error-code |
| 36 | `fdeflate` | `0.3.7` | `MIT OR Apache-2.0` | MIT | https://github.com/image-rs/fdeflate |
| 37 | `flate2` | `1.1.11` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-lang/flate2-rs |
| 38 | `fnv` | `1.0.7` | `Apache-2.0 / MIT` | MIT | https://github.com/servo/rust-fnv |
| 39 | `form_urlencoded` | `1.2.2` | `MIT OR Apache-2.0` | MIT | https://github.com/servo/rust-url |
| 40 | `gl_generator` | `0.14.0` | `Apache-2.0` | Apache-2.0 | https://github.com/brendanzab/gl-rs/ |
| 41 | `glow` | `0.14.2` | `MIT OR Apache-2.0 OR Zlib` | MIT | https://github.com/grovesNL/glow |
| 42 | `glutin` | `0.32.3` | `Apache-2.0` | Apache-2.0 | https://github.com/rust-windowing/glutin |
| 43 | `glutin_egl_sys` | `0.7.1` | `Apache-2.0` | Apache-2.0 | https://github.com/rust-windowing/glutin |
| 44 | `glutin_wgl_sys` | `0.6.1` | `Apache-2.0` | Apache-2.0 | https://github.com/rust-windowing/glutin |
| 45 | `glutin-winit` | `0.5.0` | `MIT` | MIT | https://github.com/rust-windowing/glutin |
| 46 | `icu_collections` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 47 | `icu_locale_core` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 48 | `icu_normalizer` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 49 | `icu_normalizer_data` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 50 | `icu_properties` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 51 | `icu_properties_data` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 52 | `icu_provider` | `2.4.0` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 53 | `ident_case` | `1.0.1` | `MIT/Apache-2.0` | MIT | https://github.com/TedDriggs/ident_case |
| 54 | `idna` | `1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/servo/rust-url/ |
| 55 | `idna_adapter` | `1.2.2` | `Apache-2.0 OR MIT` | MIT | https://github.com/hsivonen/idna_adapter |
| 56 | `image` | `0.25.10` | `MIT OR Apache-2.0` | MIT | https://github.com/image-rs/image |
| 57 | `immutable-chunkmap` | `2.1.5` | `Apache-2.0 OR MIT` | MIT | https://github.com/estokes/immutable-chunkmap |
| 58 | `itoa` | `1.0.19` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/itoa |
| 59 | `khronos_api` | `3.1.0` | `Apache-2.0` | Apache-2.0 | https://github.com/brendanzab/gl-rs/ |
| 60 | `libc` | `0.2.191` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-lang/libc |
| 61 | `libloading` | `0.8.9` | `ISC` | ISC | https://github.com/nagisa/rust_libloading/ |
| 62 | `litemap` | `0.8.3` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 63 | `litrs` | `1.0.1` | `MIT OR Apache-2.0` | MIT | https://github.com/LukasKalbertodt/litrs |
| 64 | `lock_api` | `0.4.14` | `MIT OR Apache-2.0` | MIT | https://github.com/Amanieu/parking_lot |
| 65 | `log` | `0.4.35` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-lang/log |
| 66 | `memchr` | `2.8.3` | `Unlicense OR MIT` | MIT | https://github.com/BurntSushi/memchr |
| 67 | `memoffset` | `0.9.1` | `MIT` | MIT | https://github.com/Gilnaa/memoffset |
| 68 | `miniz_oxide` | `0.8.9` | `MIT OR Zlib OR Apache-2.0` | MIT | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| 69 | `miniz_oxide` | `0.9.1` | `MIT OR Zlib OR Apache-2.0` | MIT | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| 70 | `moxcms` | `0.8.1` | `BSD-3-Clause OR Apache-2.0` | BSD-3-Clause | https://github.com/awxkee/moxcms.git |
| 71 | `nohash-hasher` | `0.2.0` | `Apache-2.0 OR MIT` | MIT | https://github.com/paritytech/nohash-hasher |
| 72 | `ntapi` | `0.4.3` | `Apache-2.0 OR MIT` | MIT | https://github.com/MSxDOS/ntapi |
| 73 | `num-traits` | `0.2.19` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-num/num-traits |
| 74 | `nvml-wrapper` | `0.10.0` | `MIT OR Apache-2.0` | MIT | https://github.com/Cldfire/nvml-wrapper |
| 75 | `nvml-wrapper-sys` | `0.8.0` | `MIT OR Apache-2.0` | MIT | https://github.com/Cldfire/nvml-wrapper |
| 76 | `once_cell` | `1.21.4` | `MIT OR Apache-2.0` | MIT | https://github.com/matklad/once_cell |
| 77 | `open` | `5.4.5` | `MIT` | MIT | https://github.com/Byron/open-rs |
| 78 | `owned_ttf_parser` | `0.25.1` | `Apache-2.0` | Apache-2.0 | https://github.com/alexheretic/owned-ttf-parser |
| 79 | `parking_lot` | `0.12.5` | `MIT OR Apache-2.0` | MIT | https://github.com/Amanieu/parking_lot |
| 80 | `parking_lot_core` | `0.9.12` | `MIT OR Apache-2.0` | MIT | https://github.com/Amanieu/parking_lot |
| 81 | `paste` | `1.0.15` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/paste |
| 82 | `percent-encoding` | `2.3.2` | `MIT OR Apache-2.0` | MIT | https://github.com/servo/rust-url/ |
| 83 | `pin-project-lite` | `0.2.17` | `Apache-2.0 OR MIT` | MIT | https://github.com/taiki-e/pin-project-lite |
| 84 | `png` | `0.18.1` | `MIT OR Apache-2.0` | MIT | https://github.com/image-rs/image-png |
| 85 | `potential_utf` | `0.1.6` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 86 | `proc-macro2` | `1.0.107` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/proc-macro2 |
| 87 | `pxfm` | `0.1.30` | `BSD-3-Clause OR Apache-2.0` | BSD-3-Clause | https://github.com/awxkee/pxfm |
| 88 | `quote` | `1.0.47` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/quote |
| 89 | `raw-window-handle` | `0.6.2` | `MIT OR Apache-2.0 OR Zlib` | MIT | https://github.com/rust-windowing/raw-window-handle |
| 90 | `scopeguard` | `1.2.0` | `MIT OR Apache-2.0` | MIT | https://github.com/bluss/scopeguard |
| 91 | `serde` | `1.0.229` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/serde |
| 92 | `serde_core` | `1.0.229` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/serde |
| 93 | `serde_derive` | `1.0.229` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/serde |
| 94 | `serde_json` | `1.0.154` | `MIT OR Apache-2.0` | MIT | https://github.com/serde-rs/json |
| 95 | `serde_spanned` | `1.1.3` | `MIT OR Apache-2.0` | MIT | https://github.com/toml-rs/toml |
| 96 | `simd-adler32` | `0.3.10` | `MIT` | MIT | https://github.com/mcountryman/simd-adler32 |
| 97 | `smallvec` | `1.16.5` | `MIT OR Apache-2.0` | MIT | https://github.com/servo/rust-smallvec |
| 98 | `smol_str` | `0.2.2` | `MIT OR Apache-2.0` | MIT | https://github.com/rust-analyzer/smol_str |
| 99 | `stable_deref_trait` | `1.2.1` | `MIT OR Apache-2.0` | MIT | https://github.com/storyyeller/stable_deref_trait |
| 100 | `static_assertions` | `1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/nvzqz/static-assertions-rs |
| 101 | `strsim` | `0.11.1` | `MIT` | MIT | https://github.com/rapidfuzz/strsim-rs |
| 102 | `syn` | `2.0.119` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/syn |
| 103 | `syn` | `3.0.10` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/syn |
| 104 | `synstructure` | `0.14.0` | `MIT` | MIT | https://github.com/mystor/synstructure |
| 105 | `sysinfo` | `0.32.1` | `MIT` | MIT | https://github.com/GuillaumeGomez/sysinfo |
| 106 | `thiserror` | `1.0.69` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/thiserror |
| 107 | `thiserror-impl` | `1.0.69` | `MIT OR Apache-2.0` | MIT | https://github.com/dtolnay/thiserror |
| 108 | `tinystr` | `0.8.5` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 109 | `toml` | `1.2.1+spec-1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/toml-rs/toml |
| 110 | `toml_datetime` | `1.1.3+spec-1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/toml-rs/toml |
| 111 | `toml_parser` | `1.1.5+spec-1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/toml-rs/toml |
| 112 | `tracing` | `0.1.44` | `MIT` | MIT | https://github.com/tokio-rs/tracing |
| 113 | `tracing-core` | `0.1.36` | `MIT` | MIT | https://github.com/tokio-rs/tracing |
| 114 | `ttf-parser` | `0.25.1` | `MIT OR Apache-2.0` | MIT | https://github.com/harfbuzz/ttf-parser |
| 115 | `unicode-ident` | `1.0.27` | `(MIT OR Apache-2.0) AND Unicode-3.0` | MIT AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident |
| 116 | `unicode-segmentation` | `1.13.3` | `MIT OR Apache-2.0` | MIT | https://github.com/unicode-rs/unicode-segmentation |
| 117 | `url` | `2.5.8` | `MIT OR Apache-2.0` | MIT | https://github.com/servo/rust-url |
| 118 | `utf_types` | `1.0.0` | `Apache-2.0 OR MIT` | MIT | https://github.com/hsivonen/utf_types |
| 119 | `utf8_iter` | `1.1.0` | `Apache-2.0 OR MIT` | MIT | https://github.com/hsivonen/utf8_iter |
| 120 | `version_check` | `0.9.5` | `MIT/Apache-2.0` | MIT | https://github.com/SergioBenitez/version_check |
| 121 | `webbrowser` | `1.2.6` | `MIT OR Apache-2.0` | MIT | https://github.com/amodm/webbrowser-rs |
| 122 | `web-time` | `1.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/daxpedda/web-time |
| 123 | `winapi` | `0.3.9` | `MIT/Apache-2.0` | MIT | https://github.com/retep998/winapi-rs |
| 124 | `windows` | `0.57.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 125 | `windows` | `0.58.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 126 | `windows_x86_64_msvc` | `0.52.6` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 127 | `windows-core` | `0.57.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 128 | `windows-core` | `0.58.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 129 | `windows-implement` | `0.57.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 130 | `windows-implement` | `0.58.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 131 | `windows-interface` | `0.57.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 132 | `windows-interface` | `0.58.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 133 | `windows-link` | `0.2.1` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 134 | `windows-result` | `0.1.2` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 135 | `windows-result` | `0.2.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 136 | `windows-strings` | `0.1.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 137 | `windows-sys` | `0.52.0` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 138 | `windows-sys` | `0.61.2` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 139 | `windows-targets` | `0.52.6` | `MIT OR Apache-2.0` | MIT | https://github.com/microsoft/windows-rs |
| 140 | `winit` | `0.30.13` | `Apache-2.0` | Apache-2.0 | https://github.com/rust-windowing/winit |
| 141 | `winnow` | `1.0.5` | `MIT` | MIT | https://github.com/winnow-rs/winnow |
| 142 | `winresource` | `0.1.34` | `MIT` | MIT | https://github.com/BenjaminRi/winresource |
| 143 | `wrapcenum-derive` | `0.4.1` | `MIT/Apache-2.0` | MIT | https://github.com/Cldfire/wrapcenum-derive |
| 144 | `writeable` | `0.6.4` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 145 | `xml-rs` | `0.8.29` | `MIT` | MIT | https://github.com/kornelski/xml-rs |
| 146 | `yoke` | `0.8.4` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 147 | `yoke-derive` | `0.8.4` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 148 | `zerocopy` | `0.8.63` | `BSD-2-Clause OR Apache-2.0 OR MIT` | MIT | https://github.com/google/zerocopy |
| 149 | `zerofrom` | `0.1.8` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 150 | `zerofrom-derive` | `0.1.8` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 151 | `zerotrie` | `0.2.5` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 152 | `zerovec` | `0.11.9` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 153 | `zerovec-derive` | `0.11.7` | `Unicode-3.0` | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| 154 | `zmij` | `1.0.23` | `MIT` | MIT | https://github.com/dtolnay/zmij |

---

## 3. Component-Specific Attribution Notices

### `cfg_aliases` (`tectonic_cfg_support` MIT Notice)

```text
# 3rd Party Notices

The `cfg_aliases!` macro uses a lot of the code from [`tectonic_cfg_support::target_cfg!`] macro which is under the following license:

[`tectonic_cfg_support::target_cfg!`]: https://github.com/tectonic-typesetting/tectonic/blob/f2439b936470ad27bdf92882064bc4702ee01899/cfg_support/src/lib.rs#L166

    tectonic_cfg_support is licensed under the MIT License.

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the “Software”), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.
---
```

### `dpi` (`LICENSE-LIBM-MIT`)

```text
rust-lang/libm as a whole is available for use under the MIT license:

------------------------------------------------------------------------------
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
------------------------------------------------------------------------------

This Rust library contains the following copyrights:

    Copyright (c) 2018 Jorge Aparicio

Portions of this software are derived from third-party works licensed under
terms compatible with the above MIT license:

* musl libc https://www.musl-libc.org/. This library contains the following
  copyright:

      Copyright © 2005-2020 Rich Felker, et al.

* The CORE-MATH project https://core-math.gitlabpages.inria.fr/. CORE-MATH
  routines are available under the MIT license on a per-file basis.

The musl libc COPYRIGHT file also includes the following notice relevant to
math portions of the library:

------------------------------------------------------------------------------
Much of the math library code (src/math/* and src/complex/*) is
Copyright © 1993,2004 Sun Microsystems or
Copyright © 2003-2011 David Schultz or
Copyright © 2003-2009 Steven G. Kargl or
Copyright © 2003-2009 Bruce D. Evans or
Copyright © 2008 Stephen L. Moshier or
Copyright © 2017-2018 Arm Limited
and labelled as such in comments in the individual source files. All
have been licensed under extremely permissive terms.
------------------------------------------------------------------------------
```

---

## 4. Verbatim Third-Party License Texts

### 4.1 MIT License

Applies to MIT-licensed crates and dual/multi-licensed crates where Strom-Widget elects MIT.

```text
MIT License

Copyright (c) <respective crate authors>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### 4.2 Apache License, Version 2.0 (`Apache-2.0`)

Applies to `ab_glyph`, `ab_glyph_rasterizer`, `accesskit_winit`, `dpi` (`Apache-2.0 AND MIT`), `gl_generator`, `glutin`, `glutin_egl_sys`, `glutin_wgl_sys`, `khronos_api`, `owned_ttf_parser`, and `winit`. None of these crates contain upstream `NOTICE` files.

```text
Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or
          Derivative Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and
          do not modify the License. You may add Your own attribution
          notices within Derivative Works that You distribute, alongside
          or as an addendum to the NOTICE text from the Work, provided
          that such additional attribution notices cannot be construed
          as modifying the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS

   APPENDIX: How to apply the Apache License to your work.

      To apply the Apache License to your work, attach the following
      boilerplate notice, with the fields enclosed by brackets "{}"
      replaced with your own identifying information. (Don't include
      the brackets!)  The text should be enclosed in the appropriate
      comment syntax for the file format. We also recommend that a
      file or class name and description of purpose be included on the
      same "printed page" as the copyright notice for easier
      identification within third-party archives.

   Copyright {yyyy} {name of copyright owner}

   Licensed under the Apache License, Version 2.0 (the "License");
   you may not use this file except in compliance with the License.
   You may obtain a copy of the License at

       http://www.apache.org/licenses/LICENSE-2.0

   Unless required by applicable law or agreed to in writing, software
   distributed under the License is distributed on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
   See the License for the specific language governing permissions and
   limitations under the License.
```

### 4.3 Unicode License v3 (`Unicode-3.0`)

Applies to the `icu4x` crates (`icu_collections`, `icu_locale_core`, `icu_normalizer`, `icu_normalizer_data`, `icu_properties`, `icu_properties_data`, `icu_provider`, `litemap`, `potential_utf`, `tinystr`, `writeable`, `yoke`, `yoke-derive`, `zerofrom`, `zerofrom-derive`, `zerotrie`, `zerovec`, `zerovec-derive`) and `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0`).

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 2020-2024 Unicode, Inc. (ICU4X)
Copyright © 1991-2023 Unicode, Inc. (unicode-ident)

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.

SPDX-License-Identifier: Unicode-3.0

—

Portions of ICU4X may have been adapted from ICU4C and/or ICU4J.
ICU 1.8.1 to ICU 57.1 © 1995-2016 International Business Machines Corporation and others.
```

### 4.4 BSD 3-Clause License (`BSD-3-Clause`)

Applies to `moxcms` and `pxfm` (elected from `BSD-3-Clause OR Apache-2.0`).

```text
Copyright (c) Radzivon Bartoshyk. All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

1.  Redistributions of source code must retain the above copyright notice, this
    list of conditions and the following disclaimer.

2.  Redistributions in binary form must reproduce the above copyright notice,
    this list of conditions and the following disclaimer in the documentation
    and/or other materials provided with the distribution.

3.  Neither the name of the copyright holder nor the names of its
    contributors may be used to endorse or promote products derived from
    this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### 4.5 ISC License (`ISC`)

Applies to `libloading`.

```text
Copyright © 2015, Simonas Kazlauskas

Permission to use, copy, modify, and/or distribute this software for any purpose with or without
fee is hereby granted, provided that the above copyright notice and this permission notice appear
in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS
SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT,
NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE.
```

### 4.6 Boost Software License 1.0 (`BSL-1.0`)

Applies to `clipboard-win` and `error-code`.

```text
Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```
