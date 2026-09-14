import { Component, StrictMode, type ErrorInfo, type ReactNode } from "react"
import { createRoot } from "react-dom/client"
import App from "./App"
import "./index.css"

type ErrorBoundaryState = { error: Error | null }

class ErrorBoundary extends Component<{ children: ReactNode }, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("Peeker frontend failed to render", error, info)
  }

  render() {
    if (this.state.error) {
      return (
        <main className="grid min-h-dvh place-items-center bg-background p-6 text-foreground">
          <section className="w-full max-w-xl rounded-lg border border-destructive bg-card p-4" role="alert">
            <h1 className="text-lg font-semibold">Peeker Failed to Start</h1>
            <p className="mt-2 text-sm text-muted-foreground">The review UI encountered an unexpected frontend error.</p>
            <pre className="mt-3 overflow-auto whitespace-pre-wrap rounded-md bg-muted p-3 font-mono text-xs">{this.state.error.message}</pre>
          </section>
        </main>
      )
    }

    return this.props.children
  }
}

function storedTheme() {
  try {
    return localStorage.getItem("peeker-theme") === "light" ? "light" : "nord"
  } catch {
    return "nord"
  }
}

const theme = storedTheme()
document.documentElement.dataset.theme = theme
const themeColor = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
if (themeColor) themeColor.content = theme === "nord" ? "#2e3440" : "#f7f8fa"

const root = document.getElementById("root")
if (!root) throw new Error("Peeker could not find its root element.")

createRoot(root).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
)
