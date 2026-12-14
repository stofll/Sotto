import { useRef, useState } from "react";
import { invoke } from "../../bridge";
import { t } from "../../i18n";

export function keyboardAccessHint() {
  return t("Для Ctrl+V в Wayland нужен доступ к клавиатуре до выхода из Sotto. Экран и мышь не запрашиваются. Без доступа вставляйте текст вручную.");
}

export function useKeyboardAccess() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const latest = useRef(0);

  // A cancelled portal dialog can reply after the next request.
  async function setAccess(enabled: boolean) {
    const request = ++latest.current;
    setBusy(true);
    setError("");
    try {
      await invoke("set_wayland_paste", { enabled });
    } catch (e) {
      if (request === latest.current) setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (request === latest.current) setBusy(false);
    }
  }

  return { busy, error, setAccess };
}
