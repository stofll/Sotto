import { useId, useState } from "react";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { Icon } from "../../components/Icon";
import { Hint } from "../../components/Hint";
import { HintIcon, type ConfigChanged } from "./controls";
import { t } from "../../i18n";
import { invoke } from "../../bridge";
import type { ConfigResult, LinuxInput } from "../../bridge/types";
import { SoundCuePanel, SoundFeedbackControl } from "./SoundCues";

export function BehaviorSection({ config, linuxInput, onConfigChanged }: { linuxInput?: LinuxInput; config: ConfigResult | null; onConfigChanged: ConfigChanged }) {
  const autoPaste = config?.auto_paste ?? true;
  const preserveClipboard = config?.preserve_clipboard ?? false;
  const duckOutput = config?.duck_output_while_recording ?? false;
  const [requesting, setRequesting] = useState(false);
  const [pasteError, setPasteError] = useState("");
  async function setKeyboardAccess(enabled: boolean) {
    setRequesting(true);
    setPasteError("");
    try {
      await invoke("set_wayland_paste", { enabled });
    } catch (error) {
      setPasteError(error instanceof Error ? error.message : String(error));
    } finally {
      setRequesting(false);
    }
  }
  const [duckTest, setDuckTest] = useState<"idle" | "running" | "done" | "error">("idle");
  const [duckTestError, setDuckTestError] = useState("");
  const [tuningSounds, setTuningSounds] = useState(false);
  const soundPanelId = useId();
  const soundsOn = config?.sound_feedback ?? true;

  async function testOutputDuck() {
    setDuckTest("running");
    setDuckTestError("");
    try {
      await tauriInvoke("preview_output_duck", { level: config?.duck_output_level ?? 0.2 });
      setDuckTest("done");
    } catch (error) {
      setDuckTestError(error instanceof Error ? error.message : String(error));
      setDuckTest("error");
    }
  }
  // One caption for every place the test's state is put into words: the
  // button's hint and the screen-reader line must say the same thing.
  const duckTestLabel = duckTest === "running" ? t("Проверяем приглушение…")
    : duckTest === "done" ? t("Громкость восстановлена")
    : duckTest === "error" ? duckTestError
    : t("Проверить");

  return (
    <div className="behavior-row behavior-row--primary">
      {/* «Пробел в конце» and «Enter после вставки» moved into
          «Дополнительно»: both depend on auto-paste, both are set once for
          a particular scenario — and all three captions together kept the
          row from fitting on a narrow window. */}
      <div className="set-cell behavior-row__paste-options">
        <span className="label-with-hint">
          <label className="checkbox-row">
            <input className="checkbox" type="checkbox" checked={autoPaste} onChange={(e) => void onConfigChanged({ auto_paste: e.target.checked })}/>
            {t("Авто-вставка текста")}
          </label>
          <HintIcon text={t("Сразу вставлять распознанный текст в активное поле. Если выключить, текст копируется в буфер обмена, а при «Не изменять буфер обмена» остаётся только в истории.")}/>
        </span>
        {linuxInput?.wayland && autoPaste && <>
          <span className="label-with-hint">
            <button type="button" className="btn btn--ghost" disabled={requesting}
              onClick={() => void setKeyboardAccess(!linuxInput.paste_granted)}>
              {requesting ? t("Ожидаем разрешения…") : linuxInput.paste_granted
                ? t("Отключить вставку Wayland") : t("Разрешить вставку Wayland")}
            </button>
            <HintIcon text={t("Для Ctrl+V разрешите управление клавиатурой до выхода из Sotto. Экран и мышь не запрашиваются. Без разрешения вставляйте текст вручную.")}/>
          </span>
          {pasteError && <p className="hotkey-display__note" role="alert">{pasteError}</p>}
        </>}
        {/* Independent of auto-paste: with it off, the setting keeps the
            text off the clipboard altogether. */}
        <span className="label-with-hint">
          <label className="checkbox-row">
            <input className="checkbox" type="checkbox" checked={preserveClipboard} onChange={(e) => void onConfigChanged({ preserve_clipboard: e.target.checked })}/>
            {t("Не изменять буфер обмена")}
          </label>
          <HintIcon text={t("При включении Sotto сохраняет содержимое буфера обмена. Распознанный текст автоматически вставляется в активное поле, но не остаётся в буфере обмена после вставки. Если авто-вставка выключена, текст не копируется и остаётся только в истории.")}/>
        </span>
      </div>
      <div className="vrule"/>
      <div className="set-cell behavior-row__sound-feedback">
        <SoundFeedbackControl
          config={config}
          onConfigChanged={onConfigChanged}
          tuning={tuningSounds}
          onToggleTuning={() => setTuningSounds((open) => !open)}
          panelId={soundPanelId}
        />
      </div>
      <div className="vrule"/>
      {/* Ducking is not processing of the recording but what the app does
          to the system while recording; and it is toggled situationally:
          unnecessary with headphones, necessary with speakers. Hence its
          place next to pasting rather than inside «Дополнительно». The
          caption is short: the hint finishes the thought with "while
          recording", and in the row those three words cost exactly the
          space that kept it from fitting. */}
      <div className="set-cell behavior-row__duck">
        <span className="label-with-hint">
          <label className="checkbox-row">
            <input className="checkbox" type="checkbox" checked={duckOutput} onChange={(e) => void onConfigChanged({ duck_output_while_recording: e.target.checked })}/>
            {t("Приглушать звук")}
          </label>
          <HintIcon text={t("На время записи убавить звук других приложений и вернуть его после. Нужно, если пишете с колонок: звук из них попадает в микрофон.")}/>
        </span>
        {/* The whole test is a single icon button, and the same button
            shows the result: a tick or a red mark instead of words beside
            it. That way the row takes the same width in every state —
            whereas the button appearing, and then the status, used to push
            the cell onto a second line and change the card's height right
            under the cursor. The result text has not gone anywhere: it is in
            the button's hint and in the hidden screen-reader line. */}
        <Hint text={duckTestLabel}>
          <button
            className="btn btn--ghost behavior-row__duck-button"
            type="button"
            data-state={duckTest}
            data-visible={duckOutput ? "true" : "false"}
            disabled={!duckOutput || duckTest === "running"}
            tabIndex={duckOutput ? undefined : -1}
            aria-hidden={duckOutput ? undefined : true}
            onClick={() => void testOutputDuck()}
            aria-label={duckTestLabel}
          >
            <Icon name={duckTest === "done" ? "check" : duckTest === "error" ? "x" : "test"} size={12}/>
          </button>
        </Hint>
        <span className="sr-only" role="status">{duckTest === "idle" ? "" : duckTestLabel}</span>
      </div>
      {/* Takes a whole line of the wrapping row, under all the cells. */}
      {soundsOn && tuningSounds && <SoundCuePanel id={soundPanelId} config={config} onConfigChanged={onConfigChanged}/>}
    </div>
  );
}
