import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { convertFileSrc } from "@tauri-apps/api/core";
import { commands, type Shot } from "@/bindings";
import "./Shelf.css";

/** How long the strip stays after a new shot, and after the pointer leaves. */
const SHOWN_MS = 8000;
const AFTER_HOVER_MS = 1500;
const COPIED_MS = 1200;

const Shelf: React.FC = () => {
  const { t } = useTranslation();
  const [shots, setShots] = useState<Shot[]>([]);
  const [copied, setCopied] = useState<string | null>(null);
  const timer = useRef<number | undefined>(undefined);

  const hideIn = useCallback((ms: number) => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => commands.shelfHide(), ms);
  }, []);

  useEffect(() => {
    const refresh = () =>
      commands.shelfItems().then((items) => {
        setShots(items);
        hideIn(SHOWN_MS);
      });
    refresh();
    const unlisten = listen("shelf-updated", refresh);
    return () => {
      unlisten.then((stop) => stop());
      window.clearTimeout(timer.current);
    };
  }, [hideIn]);

  const copy = async (path: string) => {
    if ((await commands.shelfCopy(path)).status === "ok") {
      setCopied(path);
      window.setTimeout(() => setCopied(null), COPIED_MS);
    }
  };

  return (
    <div
      className="shelf"
      onMouseEnter={() => window.clearTimeout(timer.current)}
      onMouseLeave={() => hideIn(AFTER_HOVER_MS)}
    >
      {shots.length === 0 && (
        <span className="shelf-empty">{t("shelf.empty")}</span>
      )}
      {shots.map((shot) => (
        // A div, not a button: WebKit won't drag an image out of a button.
        <div
          key={shot.path}
          role="button"
          tabIndex={0}
          className="shelf-tile"
          title={t("shelf.copyHint")}
          onClick={() => copy(shot.path)}
          onKeyDown={(e) => e.key === "Enter" && copy(shot.path)}
        >
          <img src={convertFileSrc(shot.path)} alt="" draggable />
          {copied === shot.path && (
            <span className="shelf-copied">{t("shelf.copied")}</span>
          )}
        </div>
      ))}
      <button
        type="button"
        className="shelf-close"
        aria-label={t("shelf.close")}
        title={t("shelf.close")}
        onClick={() => commands.shelfHide()}
      >
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <path d="M2 2l6 6M8 2l-6 6" />
        </svg>
      </button>
    </div>
  );
};

export default Shelf;
