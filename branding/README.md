# VivaVox branding

- `icon.svg`: the app icon master. A bone serif V (Cormorant Garamond, converted to outlined paths so no font is needed) with a gold voice line passing through it, on a flat near-black rounded square, in the colours of [solafide.dev](https://solafide.dev) (black `#070707`, bone `#e8e4da`, gold `#c9a24a`).
- `icon-512.png`: the master rendered at 512 px.
- `banner.svg`: the README banner master (the mark, the wordmark in Cormorant Garamond, tagline). The PNG used by the README is `docs/images/banner.png`. The wordmark and tagline in the banner are live text, so render it on a machine with Cormorant Garamond and JetBrains Mono installed.

## Regenerating

Render the SVGs with any SVG renderer, for example headless Chrome:

```
google-chrome --headless=new --disable-gpu --default-background-color=00000000 --window-size=1024,1024 --screenshot=icon-1024.png branding/icon.svg
```

Then generate every desktop icon size (PNG, `.ico`, `.icns`, Windows Store logos) from the 1024 px PNG:

```
cargo tauri icon icon-1024.png -o crates/vivavox-app/icons
```

The web page's favicon, which is also the logo in the page header, is the same SVG (`crates/vivavox-core/web/favicon.svg`), with `favicon.ico` copied from `crates/vivavox-app/icons/icon.ico`.
