import React from "react";
import ReactDOM from "react-dom/client";
import Shelf from "./Shelf";
import "@/i18n";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <Shelf />
  </React.StrictMode>,
);
