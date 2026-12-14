import { lazy, Suspense, useState } from "react";
import { Card, PageHeader } from "../components/Shell";
import type { ConfigResult, LinuxInput, MicrophoneResult, ModelInfo } from "../bridge/types";
import { t } from "../i18n";
import { DEFAULT_HOTKEY } from "../hotkey";
import { fallbackModels } from "./modelCatalog";
import { HotkeyDisplay, RecordingModeSegmented } from "./settings/CaptureSection";
import { LanguagePicker, UiLanguagePicker } from "./settings/LanguageSection";
import { MicPicker } from "./settings/MicrophoneSection";
import { BehaviorSection } from "./settings/BehaviorSection";
import type { ConfigChanged } from "./settings/controls";
import { Icon } from "../components/Icon";
import { OverlaySettings } from "./OverlaySettings";
import { AdvancedSection } from "./settings/AdvancedSection";
import { SetLabel } from "./settings/controls";

// The constructor is a mode of this page, loaded when it is first opened.
const OverlayEditor = lazy(() => import("./OverlayEditor").then((m) => ({ default: m.OverlayEditor })));

type Props = {
  config: ConfigResult | null;
  microphones: MicrophoneResult[];
  microphonesLoading?: boolean;
  models: ModelInfo[];
  /** A portable copy does not manage autostart — see the row itself. */
  portable?: boolean;
  linuxInput?: LinuxInput;
  onConfigChanged: ConfigChanged;
};

export function SettingsPage({ config, microphones, microphonesLoading = false, models, portable, linuxInput, onConfigChanged }: Props) {
  const model = config?.model || "large-v3";
  // Settings need only the selected model — the speech language and the device
  // choice follow from its properties (language, CPU-only).
  const selectedModelInfo = (models.length ? models : fallbackModels()).find((item) => item.id === model);
  const recordingMode = config?.recording_mode ?? "toggle";
  // Open constructor; `template` is the id of the user template being edited.
  const [editingOverlay, setEditingOverlay] = useState<{ template?: string } | null>(null);
  const [overlayOpen, setOverlayOpen] = useState(false);
  if (editingOverlay) {
    return <Suspense fallback={null}>
      <OverlayEditor config={config} onConfigChanged={onConfigChanged} template={editingOverlay.template} onClose={() => setEditingOverlay(null)}/>
    </Suspense>;
  }

  return (
    <div className="page">
      <PageHeader title={t("Настройки")}/>

      <div className="card-stack card-stack--rows">
        {/* 1. Capture row: hotkey · recording mode — one row split by a vrule.
            The model picker lives on its own page: here it duplicated the catalog,
            and with it downloading and deleting. */}
        <Card pad="rows">
          <div className="capture-row">
            <div className="set-cell">
              <SetLabel title={t("Горячая клавиша")} hint={t("Диктовка. Пойдёт ли текст в LLM, решает режим обработки на вкладке «ИИ».")}/>
              <HotkeyDisplay linuxInput={linuxInput} recordingMode={config?.recording_mode} hotkey={config?.hotkey} fallback={DEFAULT_HOTKEY} onConfigChanged={onConfigChanged}/>
            </div>
            <div className="vrule"/>
            <div className="set-cell">
              <SetLabel title={t("Режим записи")} hint={t("Переключение\nНажмите горячую клавишу, чтобы начать запись, и нажмите снова, чтобы закончить. Удобно для длинной диктовки.\n\nУдержание\nГоворите, удерживая горячую клавишу, и отпустите её, чтобы закончить. Удобно для коротких фраз.")}/>
              <RecordingModeSegmented hotkey={config?.hotkey} value={recordingMode} onConfigChanged={onConfigChanged}/>
            </div>
          </div>
        </Card>

        {/* 2. Languages — 2 cols. The names separate the two settings from each
            other, while the hint on the speech language answers the next
            question: what happens if you dictate in another one. */}
        <Card pad="rows">
          <div className="lang-row">
            <div className="set-cell">
              <SetLabel title={t("Язык речи")} hint={t("Язык, на котором вы диктуете: модель распознаёт речь именно как его. «Авто» определяет язык по самой записи — это чуть медленнее и иногда ошибается на коротких фразах. На язык интерфейса не влияет.")}/>
              <LanguagePicker language={config?.language} model={config?.ai_processing?.pipeline_mode === "cloud" ? undefined : selectedModelInfo} models={models} onConfigChanged={onConfigChanged}/>
            </div>
            <div className="set-cell">
              <SetLabel title={t("Язык интерфейса")}/>
              <UiLanguagePicker value={config?.ui_language} onConfigChanged={onConfigChanged}/>
            </div>
          </div>
        </Card>

        {/* 3. Microphone — own row (long device names) */}
        <Card pad="rows">
          <div className="set-cell">
            <SetLabel title={t("Микрофон")}/>
            {microphonesLoading ? <span role="status">{t("Загрузка…")}</span>
              : <MicPicker linux={!!linuxInput} microphone={config?.microphone} microphones={microphones} onConfigChanged={onConfigChanged}/>}
          </div>
        </Card>

        {/* 4. Behaviour row: the paste settings as one sequence of checkboxes; a
            separate switch created a false visual hierarchy. */}
        <Card pad="rows">
          <BehaviorSection linuxInput={linuxInput} config={config} onConfigChanged={onConfigChanged}/>
        </Card>

        <details className="card card--rows advanced" data-testid="overlay-disclosure" open={overlayOpen}
          onToggle={(event) => setOverlayOpen(event.currentTarget.open)}>
          <summary><Icon name="chev-down" size={13}/>{t("Оверлей")}</summary>
          {overlayOpen && <OverlaySettings config={config} onConfigChanged={onConfigChanged} onOpenEditor={(template) => setEditingOverlay({ template })}/>}
        </details>

        {/* 5. Everything that is configured once or never. Collapsed on purpose:
            at the top level these controls cost a new user more than they saved an
            experienced one. */}
        <AdvancedSection
          config={config}
          portable={portable}
          waylandPasteGranted={linuxInput?.wayland && linuxInput.paste_granted}
          cpuOnly={selectedModelInfo?.cpu_only}
          onConfigChanged={onConfigChanged}
        />
      </div>
    </div>
  );
}
