import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";

type RestartStatus = "idle" | "restarting" | "restarted";

const RESTARTED_FEEDBACK_MS = 2500;

const RestartServiceButton: React.FC = () => {
  const { t } = useTranslation();
  const [status, setStatus] = useState<RestartStatus>("idle");
  const timeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (timeoutRef.current) {
        clearTimeout(timeoutRef.current);
      }
    };
  }, []);

  const handleRestart = async () => {
    if (status === "restarting") return;

    if (timeoutRef.current) {
      clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }

    setStatus("restarting");
    try {
      const result = await commands.restartTranscriptionService();
      if (result.status === "error") {
        console.error("Failed to restart transcription service:", result.error);
        setStatus("idle");
        return;
      }

      setStatus("restarted");
      timeoutRef.current = setTimeout(() => {
        setStatus("idle");
        timeoutRef.current = null;
      }, RESTARTED_FEEDBACK_MS);
    } catch (error) {
      console.error("Failed to restart transcription service:", error);
      setStatus("idle");
    }
  };

  const label =
    status === "restarting"
      ? t("footer.restartingService")
      : status === "restarted"
        ? t("footer.serviceRestarted")
        : t("footer.restartService");

  return (
    <button
      type="button"
      onClick={handleRestart}
      disabled={status !== "idle"}
      className="text-ink-2 hover:text-text transition-colors disabled:opacity-50 tabular-nums"
    >
      {label}
    </button>
  );
};

export default RestartServiceButton;
