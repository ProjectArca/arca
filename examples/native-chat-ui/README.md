# Native Chat UI (`examples/native-chat-ui`)

A **truly native macOS desktop chat UI** (inspired by ForgeADE) written in **TypeScript-native ArcaX (`.arcax`)** — JSX components + AOT-compiled Tailwind CSS + React Hooks (`useState`), rendered directly on **Apple Metal GPU + CoreText** with **zero WebView, zero Electron, and 0% idle CPU**.

## Run

```bash
cd examples/native-chat-ui
arca run src/App.arcax
```

Or build a standalone native binary:

```bash
cd examples/native-chat-ui
arca build --backend=c -O3 src/App.arcax -o build/native-chat-ui
./build/native-chat-ui
```

## What's Interactive

- **Tab bar & workspace rail (`GE`, `AR`, `INA`, `FA`):** click to switch active highlight.
- **Changed-files bar:** click `Accept All`, `Revert`, or `Review Diff`.
- **Chat composer:** type directly on your keyboard, use Backspace, and press **Enter** or click **`^`** to append a live message bubble.
- **Controls:** click `Full access v`, `* Gemini 4 Neon v`, `High v`, or `+` to cycle states live.
