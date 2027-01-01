# Interface typography

Geist is the new default for the interface and for unset chat-font choices. Previously persisted chat selections (including Inter), code, terminal and appearance preferences are preserved. Interface font is a new independently saved preference; no previous interface-font setting existed. Choosing System restores platform typography. Font picks preview live and save through the existing local UI settings.

Modern hierarchy: 26px/650 page, 18px/650 section, 15px/650 card, 15px/400 conversation message with 24px leading; metadata typically 12px. Existing chat size/spacing and code/terminal settings remain independent.

The bundled fonts are locally served variable Latin WOFF2 files. Browser CSS loads fonts only when used. System fallback covers other scripts and installed font choices. Existing Inter and IBM Plex Sans are also available, with existing Source Serif and system-serif chat options.

Assets are obtained from Fontsource variable packages, with original SIL OFL licenses in public/fonts. No third-party runtime URL is used.

| Package | Version | Weight range | WOFF2 bytes |
|---|---|---|---:|
| geist | 6.0.1 | 100 900 | 29,836 |
| manrope | 6.0.0 | 200 800 | 23,588 |
| plus-jakarta-sans | 6.0.1 | 200 800 | 27,704 |
| dm-sans | 6.0.0 | 100 1000 | 35,512 |
| figtree | 6.0.0 | 300 900 | 19,472 |
| onest | 6.0.1 | 100 900 | 36,896 |
| sora | 6.0.1 | 100 800 | 32,816 |
| outfit | 6.0.0 | 100 900 | 31,492 |
| space-grotesk | 6.0.1 | 300 700 | 24,924 |
| urbanist | 6.0.1 | 100 900 | 27,516 |
| rubik | 6.0.0 | 300 900 | 34,376 |
| nunito-sans | 6.0.1 | 200 1000 | 33,376 |
| work-sans | 6.0.1 | 100 900 | 55,592 |
| source-sans-3 | 6.0.1 | 200 900 | 29,648 |
| public-sans | 6.0.1 | 100 900 | 26,628 |

The 15 added WOFF2 files total 469,376 bytes (about 458 KiB); including their license notices, the static asset increase is 535,324 bytes (about 523 KiB). Only the font selected for each surface is requested at runtime.
