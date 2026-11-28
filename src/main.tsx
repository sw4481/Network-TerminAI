import ReactDOM from "react-dom/client";

async function init() {
  const root = document.getElementById("root");
  if (!root) throw new Error("Root element not found");
  const view = new URLSearchParams(window.location.search).get("view");

  // The low-trust island must not evaluate App, terminal registries or providers.
  if (view === "attention") {
    const { AttentionWindow } = await import("./features/attention/AttentionWindow");
    ReactDOM.createRoot(root).render(<AttentionWindow />);
    return;
  }

  const [
    { Terminal }, { FitAddon }, { WebLinksAddon }, { ClipboardAddon }, { SearchAddon },
    { default: App }, { DetachedEditorWindow }, { DetachedTerminalWindow },
    { ZedModeProvider }, { AppearanceProvider, applyMirroredThemeBeforeRender },
  ] = await Promise.all([
    import("@xterm/xterm"),
    import("@xterm/addon-fit"),
    import("@xterm/addon-web-links"),
    import("@xterm/addon-clipboard"),
    import("@xterm/addon-search"),
    import("./App"),
    import("./components/editor/DetachedEditorWindow"),
    import("./components/DetachedTerminalWindow"),
    import("./components/editor/ZedModeProvider"),
    import("./theme/AppearanceProvider"),
    import("@xterm/xterm/css/xterm.css"),
    import("./components/editor/zed-mode.css"),
  ]);
  applyMirroredThemeBeforeRender();
  Object.assign(window, {
    Terminal, FitAddon: { FitAddon }, WebLinksAddon: { WebLinksAddon },
    ClipboardAddon: { ClipboardAddon }, SearchAddon: { SearchAddon },
  });

  ReactDOM.createRoot(root).render(
    <AppearanceProvider>
      <ZedModeProvider>
        {view === "editor-detached" ? <DetachedEditorWindow />
          : view === "terminal-detached" ? <DetachedTerminalWindow /> : <App />}
      </ZedModeProvider>
    </AppearanceProvider>,
  );
}

void init().catch((error) => {
  console.error("Window startup failed", error);
  const root = document.getElementById("root");
  if (root) {
    root.setAttribute("role", "alert");
    root.textContent = "Unable to start this window. Restart TerminAI to retry.";
  }
});
