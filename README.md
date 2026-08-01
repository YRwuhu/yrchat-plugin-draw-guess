# YRChat Draw & Guess Plugin

An external example plugin for YRChat. Its layout mirrors a Tauri application: the web UI lives at the repository root, while the sandboxed Rust core lives in `src-plugin/`.

## Requirements

- Node.js 18 or newer
- pnpm 11
- Rust stable with the `wasm32-wasip2` target

```powershell
rustup target add wasm32-wasip2
pnpm install
```

## Development

`pnpm dev` starts a browser preview with local mock host responses. Plugin calls use the real YRChat bridge when the UI runs inside YRChat.

`pnpm check` type-checks the UI and tests the Rust core.

## Package

```powershell
pnpm build
```

The build creates `dist/dev.yrchat.draw-guess-<version>.yrplugin`. A `.yrplugin` file is a ZIP archive with a fixed root layout:

```text
manifest.json
component.wasm
ui/
  index.html
  assets/
```

Install the package from YRChat's game settings page. Installing the same plugin ID updates the existing installation.
