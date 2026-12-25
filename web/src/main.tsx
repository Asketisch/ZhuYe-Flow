import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@xyflow/react/dist/style.css";
import "./theme/tokens.css";
import { App } from "./App";
import { ErrorBoundary } from "./components/ui/ErrorBoundary";
import { UiFeedbackProvider } from "./components/ui/ToastProvider";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ErrorBoundary>
      <UiFeedbackProvider>
        <App />
      </UiFeedbackProvider>
    </ErrorBoundary>
  </StrictMode>,
);
