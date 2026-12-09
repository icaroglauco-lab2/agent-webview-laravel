# Agent WebView Laravel

A Windows desktop starter for a local Rig agent, Laravel Rust, MiniJinja, and a native WebView2 child.

## Native browser callbacks

Trusted Rust code can call `components::native_webview::callbacks::evaluate_script` for a JSON result or `current_url` for the active WebView location. Calls run on the native window thread and return asynchronously, with distinct errors for an inactive view, timeout, or JavaScript exception.

Laravel's token-protected `POST /api/browser/inspect` is an example. It reads the page title and URL with a fixed script. The endpoint accepts no executable script.

## Run

Requires Rust, the WebView2 Runtime, and a recent llama.cpp server. Put `llama-server.exe` with its DLLs in `.runtime/bin`, add it to PATH, or set `LLAMA_SERVER_PATH` to its absolute path.

```powershell
.\run.ps1
```

On first launch, the app downloads the pinned OpenBMB MiniCPM5-2B Q4_K_M weights and checks their size and SHA-256 before starting llama-server. The model status and download progress appear in the window. Later launches verify and reuse the cached file under `.runtime/models`. Override that directory with `AGENT_MODEL_DIR`. The browser works during model setup. Both services bind to loopback (Laravel on 18771 and llama-server on 18081).

## Extend

- `machine/src/bootstrap.rs` configures Laravel and its embedded assets.
- `machine/src/routes` defines web and API routes.
- `machine/src/agent.rs` defines a Rig agent and its example tool. The tool approves a user-supplied URL, and Laravel dispatches it to the native view.
- `machine/src/components/native_webview` owns the child window, layout, and navigation.
- `machine/resources/views/components/native-webview.html` marks the child window's viewport. Browser controls live in `console.html`.

```powershell
.\run.ps1 -Routes
.\run.ps1 -Verify
```

Verification opens a real page directly and through the local agent, then checks child WebView2 alignment against the rendered Laravel viewport after resizing.

[OpenBMB model weights and license](https://huggingface.co/openbmb/MiniCPM5-2B-GGUF)

