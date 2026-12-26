import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { type } from "@tauri-apps/plugin-os";
import { SettingContainer } from "../../ui/SettingContainer";
import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { useSettings } from "../../../hooks/useSettings";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";
import { resolveEffectiveKeyboardImplementation } from "@/lib/utils/keyboardImplementation";

const KEYBOARD_IMPLEMENTATION_OPTIONS: DropdownOption[] = [
  { value: "tauri", label: "Tauri Global Shortcut" },
  { value: "handy_keys", label: "Handy Keys" },
  // Linux only: for Wayland, where the compositor owns keybindings and
  // triggers Handy via `handy --toggle-transcription`.
  ...(type() === "linux" ? [{ value: "none", label: "None" }] : []),
];

interface KeyboardImplementationSelectorProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

export const KeyboardImplementationSelector: React.FC<
  KeyboardImplementationSelectorProps
> = ({ descriptionMode = "tooltip", grouped = false }) => {
  const { t } = useTranslation();
  const { getSetting, isUpdating, refreshSettings } = useSettings();
  const storedImplementation = getSetting("keyboard_implementation");
  const [activeImplementation, setActiveImplementation] = useState<
    string | null
  >(null);

  useEffect(() => {
    let cancelled = false;
    commands
      .getKeyboardImplementation()
      .then((impl) => {
        if (!cancelled) setActiveImplementation(impl);
      })
      .catch(console.error);
    return () => {
      cancelled = true;
    };
  }, [storedImplementation]);

  const currentImplementation = resolveEffectiveKeyboardImplementation(
    activeImplementation,
    storedImplementation,
  );

  const handleSelect = async (value: string) => {
    if (value === currentImplementation) return;

    try {
      const result = await commands.changeKeyboardImplementationSetting(value);

      if (result.status === "error") {
        console.error(
          "Failed to update keyboard implementation:",
          result.error,
        );
        notify({ title: String(result.error) });
        const impl = await commands
          .getKeyboardImplementation()
          .catch(() => null);
        if (impl) setActiveImplementation(impl);
        return;
      }

      // If any bindings were reset due to incompatibility, notify the user
      if (result.data.reset_bindings.length > 0) {
        notify({
          title: t("settings.debug.keyboardImplementation.bindingsReset"),
          level: "warning",
        });
      }

      await refreshSettings();
      const impl = await commands.getKeyboardImplementation().catch(() => null);
      if (impl) setActiveImplementation(impl);
    } catch (error) {
      console.error("Failed to update keyboard implementation:", error);
      notify({ title: String(error) });
    }
  };

  return (
    <SettingContainer
      title={t("settings.debug.keyboardImplementation.title")}
      description={t("settings.debug.keyboardImplementation.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      layout="horizontal"
    >
      <Dropdown
        options={KEYBOARD_IMPLEMENTATION_OPTIONS}
        selectedValue={currentImplementation}
        onSelect={handleSelect}
        disabled={isUpdating("keyboard_implementation")}
      />
    </SettingContainer>
  );
};
