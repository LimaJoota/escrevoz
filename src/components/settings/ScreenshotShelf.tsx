import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface ScreenshotShelfProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const ScreenshotShelf: React.FC<ScreenshotShelfProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const enabled = getSetting("screenshot_shelf") ?? true;

    return (
      <ToggleSwitch
        checked={enabled}
        onChange={(enabled) => updateSetting("screenshot_shelf", enabled)}
        isUpdating={isUpdating("screenshot_shelf")}
        label={t("settings.advanced.screenshotShelf.label")}
        description={t("settings.advanced.screenshotShelf.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  },
);
