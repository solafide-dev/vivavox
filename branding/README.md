# VivaVox branding

- `icon.svg`: the app icon master, hand-written SVG. A bone microphone on a near-black rounded square, with gold sound-wave bars on each side, in the colours of [solafide.dev](https://solafide.dev) (black `#070707`, bone `#e8e4da`, gold `#c9a24a`).
- `icon-512.png`: the master rendered at 512 px.
- `banner.svg`: the README banner master (icon, wordmark in Cormorant Garamond, tagline). The PNG used by the README is `docs/images/banner.png`.

## Regenerating

Render the SVGs with any SVG renderer, for example headless Chrome:

```
google-chrome --headless=new --disable-gpu --default-background-color=00000000 --window-size=1024,1024 --screenshot=icon-1024.png branding/icon.svg
```

Then generate every desktop icon size (PNG, `.ico`, `.icns`, Windows Store logos) from the 1024 px PNG:

```
cargo tauri icon icon-1024.png -o crates/vivavox-app/icons
```

The web page's favicon is the same SVG (`crates/vivavox-core/web/favicon.svg`), with `favicon.ico` copied from `crates/vivavox-app/icons/icon.ico`.
