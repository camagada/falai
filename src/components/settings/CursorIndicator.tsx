import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface CursorIndicatorProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const CursorIndicator: React.FC<CursorIndicatorProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const enabled = getSetting("cursor_indicator_enabled") ?? true;

    return (
      <ToggleSwitch
        checked={enabled}
        onChange={(checked) =>
          updateSetting("cursor_indicator_enabled", checked)
        }
        isUpdating={isUpdating("cursor_indicator_enabled")}
        label={t("settings.advanced.cursorIndicator.label")}
        description={t("settings.advanced.cursorIndicator.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        tooltipPosition="bottom"
      />
    );
  },
);
