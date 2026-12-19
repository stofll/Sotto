import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "../bridge";
import { confirmDestructive } from "../components/ConfirmDialog";
import { PageHeader, SectionLabel } from "../components/Shell";
import { Icon } from "../components/Icon";
import { Hint } from "../components/Hint";
import { CustomSelect, type SelectOption } from "../components/CustomSelect";
import { FieldCheckNote } from "../components/FieldCheckNote";
import { Modal } from "../components/Modal";
import { ProviderSnippet, type ProviderDiagnostics } from "../components/ProviderSnippet";
import { RowMenu } from "../components/RowMenu";
import { ProfileWizard, type ProfileWizardSeed } from "../components/ProfileWizard";
import type { ApiKeyStatus, ConfigChange, ConfigResult } from "../bridge/types";
import { t } from "../i18n";
import {
  activeConfigFromProfile,
  effectiveSystemPrompt,
  EMPTY_KEY_INFO,
  mergeAi,
  needsBaseUrl,
  normalizeProfile,
  OPENCODE_GO_BASE_URL,
  ProviderMark,
  profileKeyRef,
  profilesForAi,
  PROVIDERS,
  providerById,
  providerCaption,
  routeFields,
  type AiConfig,
  type LlmProfile,
} from "./aiShared";
import { apiKeyBlocks, checkApiKey } from "./apiKeyFormat";
import { collectSlots, withKeySlot, type KeySlotRecord, type Slot } from "./apiKeySlots";
import { baseUrlBlocks, checkBaseUrl, normalizeBaseUrl } from "./baseUrlFormat";
import { ModelField, useProviderModels } from "./providerModels";

type Props = {
  config: AiConfig | null;
  apiKeys: ApiKeyStatus;
  onConfigChanged: (change: ConfigChange, onError?: (message: string) => void) => Promise<ConfigResult | null>;
  onApiKeysChanged: (next: ApiKeyStatus) => void;
};


type TestResponse = ProviderDiagnostics & { available: boolean; message?: string; provider_error?: string; output?: string };

/** An Azure resource address has no API version to expect in its path. */
function profileUrlCheck(profile: LlmProfile) {
  if (!needsBaseUrl(profile.provider) && !profile.base_url?.trim()) return null;
  return checkBaseUrl(profile.base_url ?? "", providerById(profile.provider)?.endpointExample ? "resource" : "api");
}

/** The profile key used in `testingKey` and `testResults`. One function for
 *  every place it is built: a string assembled ad hoc drifts apart silently. */
function testKeyFor(profile: LlmProfile): string {
  return JSON.stringify([profile.id, profile.provider, profile.model.trim(), profileKeyRef(profile), normalizeBaseUrl(profile.base_url ?? "")]);
}

/** A key action runs from JSX, where a rejected promise would otherwise become
 *  an unhandled rejection instead of a message the user can read. */
function failureText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Applies one render's slot edits (`before` → `next`) to the latest saved
 *  list, so slots that another queued write added or removed are kept. */
function mergeKeySlots(before: KeySlotRecord[], next: KeySlotRecord[], latest: KeySlotRecord[]): KeySlotRecord[] {
  const beforeByRef = new Map(before.map((slot) => [slot.ref, slot]));
  const desired = new Map(next.map((slot) => [slot.ref, slot]));
  const removed = new Set(before.filter((slot) => !desired.has(slot.ref)).map((slot) => slot.ref));
  const merged = latest.filter((slot) => !removed.has(slot.ref)).map((slot) => {
    const replacement = desired.get(slot.ref);
    const previous = beforeByRef.get(slot.ref);
    return replacement && previous && JSON.stringify(previous) !== JSON.stringify(replacement) ? replacement : slot;
  });
  for (const slot of next) {
    if (!beforeByRef.has(slot.ref) && !merged.some((item) => item.ref === slot.ref)) merged.push(slot);
  }
  return merged;
}

/** «Интеграции»: provider profiles on top, key slots below.
 *
 * These used to be two pages. The catalog of 15 providers and the grid of
 * OpenAI-compatible presets that stood at the top of «Провайдеры» are removed
 * entirely: both duplicated the first step of the «Новый профиль» wizard, where
 * the choice stands in context, while on the page they simply occupied the first
 * screen. Along with the catalog went the provider default-model editor (the
 * value is still read from the config as a hint for the wizard) and the
 * provider-level test — a profile test is more honest, it checks the real
 * key + model + Base
 * URL. */
export function IntegrationsPage({ config: ai, apiKeys, onConfigChanged, onApiKeysChanged }: Props) {
  const profiles = useMemo(() => profilesForAi(ai), [ai]);
  const providerModels = useMemo(() => ai?.provider_models ?? {}, [ai?.provider_models]);

  const [draftProfiles, setDraftProfiles] = useState<LlmProfile[]>(profiles);
  const [expandedProfiles, setExpandedProfiles] = useState<Set<string>>(() => new Set());
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [savedUrl, setSavedUrl] = useState<{ id: string; url: string } | null>(null);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [testingKey, setTestingKey] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<Record<string, { ok: boolean; text: string; diagnostics?: ProviderDiagnostics }>>({});
  const [wizardSeed, setWizardSeed] = useState<ProfileWizardSeed | null>(null);
  // One search for the whole page: profiles and keys are two views of the same
  // set-up, and looking for «cerebras» in one of them and not the other made no
  // sense. The provider filter and the «с ключом / без ключа» selector are gone
  // — both are covered by the same query, and three controls above a list of
  // three rows were more chrome than content.
  const [search, setSearch] = useState("");
  const remoteModels = useProviderModels();

  // ── Keys ───────────────────────────────────────────────────────────────
  const [adding, setAdding] = useState(false);
  const [newProvider, setNewProvider] = useState<string>(PROVIDERS[0].id);
  const [newLabel, setNewLabel] = useState("");
  const [newKey, setNewKey] = useState("");
  const [newKeyError, setNewKeyError] = useState<string | null>(null);
  const pendingNewKeyRef = useRef<string | null>(null);
  const [newRevealed, setNewRevealed] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [replaceLabel, setReplaceLabel] = useState("");
  const [replaceKey, setReplaceKey] = useState("");
  const [replaceRevealed, setReplaceRevealed] = useState(false);
  const keysRef = useRef<HTMLDivElement>(null);

  const slots = useMemo(() => collectSlots(ai, apiKeys), [ai, apiKeys]);

  const query = search.trim().toLowerCase();

  /** The provider's display name, so that a search for «Cerebras» finds a row
   *  whose id is `cerebras` and whose title says something else entirely. */
  function providerName(id: string): string {
    return PROVIDERS.find((item) => item.id === id)?.name ?? id;
  }

  /**
   * What a profile can point at: exactly the rows the «API-ключи» list shows,
   * under the same names.
   *
   * The options used to be built from the key store and led with the profile's
   * own provider slot — an option named `compatible` that matched no row on the
   * page and, more often than not, held no key. A profile can still point at a
   * slot that has since been emptied, so the current value is added when it is
   * missing rather than silently swapped for another.
   */
  function keyRefOptions(currentRef: string): Array<SelectOption<string>> {
    const options = slots.map<SelectOption<string>>((slot) => ({
      value: slot.ref,
      label: slot.title,
      meta: slot.info.available ? (slot.info.masked || "•••") : t("нет ключа"),
    }));
    if (!options.some((option) => option.value === currentRef)) {
      options.unshift({ value: currentRef, label: currentRef, meta: t("нет ключа") });
    }
    return options;
  }

  const visibleProfiles = useMemo(() => {
    if (!query) return draftProfiles;
    return draftProfiles.filter((profile) => {
      const hay = `${profile.name} ${providerName(profile.provider)} ${profile.provider} ${profile.model} ${profileKeyRef(profile)}`;
      return hay.toLowerCase().includes(query);
    });
  }, [draftProfiles, query]);

  const filteredSlots = useMemo(() => {
    if (!query) return slots;
    return slots.filter((slot) => {
      const hay = `${slot.title} ${slot.sub} ${slot.ref} ${providerName(slot.provider)} ${slot.info.label} ${slot.info.masked}`;
      return hay.toLowerCase().includes(query);
    });
  }, [slots, query]);

  // eslint-disable-next-line react-hooks/exhaustive-deps -- reset the draft when the saved profiles change in content, not on every new array.
  useEffect(() => setDraftProfiles(profiles), [JSON.stringify(profiles)]);

  function showMessage(text: string) {
    setMessage(text);
    window.setTimeout(() => setMessage((current) => (current === text ? null : current)), 2500);
  }

  /** `onError` takes a failed write's reason for callers inside a modal, which
   *  covers the window banner. */
  async function saveAi(nextAi: AiConfig, text: string, onError?: (message: string) => void): Promise<boolean> {
    setSaving(true);
    try {
      const baseAi = mergeAi(ai, {});
      const saved = await onConfigChanged((current) => {
        const currentAi = mergeAi(current.ai_processing ?? null, {});
        const patch: Partial<AiConfig> = {};
        for (const key of Object.keys(nextAi) as Array<keyof AiConfig>) {
          if (key === "profiles" || key === "key_slots" || key === "provider_models") continue;
          if (JSON.stringify(baseAi[key]) !== JSON.stringify(nextAi[key])) {
            Object.assign(patch, { [key]: nextAi[key] });
          }
        }
        if (JSON.stringify(baseAi.profiles) !== JSON.stringify(nextAi.profiles)) {
          const before = profiles;
          const desired = nextAi.profiles ?? [];
          const beforeById = new Map(before.map((profile) => [profile.id, profile]));
          const desiredById = new Map(desired.map((profile) => [profile.id, profile]));
          const currentProfiles = profilesForAi(currentAi);
          const merged = currentProfiles
            .filter((profile) => !beforeById.has(profile.id) || desiredById.has(profile.id))
            .map((profile) => {
              const previous = beforeById.get(profile.id);
              const changed = desiredById.get(profile.id);
              if (!previous || !changed) return profile;
              const fields = Object.fromEntries(Object.entries(changed).filter(([key, value]) =>
                JSON.stringify(previous[key as keyof LlmProfile]) !== JSON.stringify(value)));
              return { ...profile, ...fields };
            });
          for (const profile of desired) {
            if (!beforeById.has(profile.id) && !merged.some((item) => item.id === profile.id)) merged.push(profile);
          }
          patch.profiles = merged;
        }
        if (JSON.stringify(baseAi.key_slots) !== JSON.stringify(nextAi.key_slots)) {
          patch.key_slots = mergeKeySlots(baseAi.key_slots ?? [], nextAi.key_slots ?? [], currentAi.key_slots ?? []);
        }
        if (JSON.stringify(baseAi.provider_models) !== JSON.stringify(nextAi.provider_models)) {
          patch.provider_models = { ...(currentAi.provider_models ?? {}), ...(nextAi.provider_models ?? {}) };
        }
        // Write the whole flat route of the profile that ends up active, from
        // the latest config: a field equal to the interface default is still
        // absent from a fresh config.
        const nextProfiles = patch.profiles ?? profilesForAi(currentAi);
        const activeId = patch.active_profile_id ?? currentAi.active_profile_id;
        const active = nextProfiles.find((profile) => profile.id === activeId) ?? nextProfiles[0];
        if (active) Object.assign(patch, routeFields(currentAi, active, nextProfiles));
        else if (patch.profiles?.length === 0) Object.assign(patch, { active_profile_id: "", profile_id: "", profile_name: "" });
        return { ai_processing: patch };
      }, onError);
      if (!saved) {
        if (!onError) showMessage(t("Не удалось сохранить профиль. Проверьте ошибку и повторите попытку."));
        return false;
      }
      if (text) showMessage(text);
      return true;
    } finally {
      setSaving(false);
    }
  }

  function patchedProfile(profile: LlmProfile, patch: Partial<LlmProfile>): LlmProfile {
    const nextProvider = patch.provider ?? profile.provider;
    const providerChanged = patch.provider && patch.provider !== profile.provider;
    return {
      ...profile,
      ...patch,
      // The model last used with that provider, or none: an id compiled into
      // the app goes stale, and the provider's list is fetched right below.
      model: providerChanged
        ? providerModels[nextProvider] || ""
        : (patch.model ?? profile.model),
      // A key for one provider does not authenticate with another, so changing
      // the provider hands the profile back to its own slot — which is what an
      // empty ref means to `profileKeyRef`. It used to be handed the bare
      // provider id instead, and no such slot exists: every ref the app creates
      // is `key_<id>` (the wizard) or `key_<timestamp>` (the «Добавить ключ»
      // button), and the bare id is a legacy spelling that only the profile
      // literally called «default» still answers to. The profile came out
      // pointing at nothing, and the model list was requested with no key.
      api_key_ref: providerChanged ? "" : (patch.api_key_ref ?? profile.api_key_ref),
      base_url:
        providerChanged && nextProvider === "opencode-go"
          ? OPENCODE_GO_BASE_URL
          : (patch.base_url ?? profile.base_url ?? ""),
    };
  }

  /**
   * A field edit.
   *
   * `commit` writes the result to the config at once. Dropdowns pass it — a
   * choice from a list is a finished action; text fields do not, they commit on
   * blur through `commitProfile`, otherwise every keystroke would be a write.
   *
   * The «Сохранить» / «Отмена» pair the editor used to end with is gone along
   * with the dirty-tracking behind it: renaming already saved on the spot (the
   * pencil sits in a collapsed row, the button lived in the expanded one), so
   * the page had two save models at once and the «Есть изменения» pill in the
   * header told only half the truth.
   */
  function updateProfile(profileId: string, patch: Partial<LlmProfile>, commit = false) {
    const next = draftProfiles.map((profile) => (profile.id === profileId ? patchedProfile(profile, patch) : profile));
    setDraftProfiles(next);
    if (commit) {
      const patched = next.find((profile) => profile.id === profileId);
      const ready = patched && writableProfile(patched);
      if (ready) void writeProfiles(profiles.map((item) => (item.id === profileId ? ready : item)), t("Сохранено."));
    }
    // Changing the provider invalidates the fetched list: it was about a
    // different API. We fetch a new one at once — this is an explicit user
    // action rather than background polling, and without it the suggestions
    // would keep somebody else's models.
    if (patch.provider) {
      const profile = next.find((item) => item.id === profileId);
      const nextBaseUrl = patch.provider === "opencode-go" ? OPENCODE_GO_BASE_URL : profile?.base_url;
      void remoteModels.load(profileId, {
        provider: patch.provider,
        baseUrl: nextBaseUrl || undefined,
        // The ref the patched profile actually reads, not the provider id:
        // asked for under a name no slot answers to, the list came back empty
        // even when the profile's own slot held a key.
        apiKeyRef: profile ? profileKeyRef(profile) : undefined,
      });
    }
  }

  /** Writes the whole list of profiles, keeping whichever one is active. */
  async function writeProfiles(next: LlmProfile[], text: string): Promise<boolean> {
    const base = mergeAi(ai, {});
    const activeId = base.active_profile_id || base.profile_id || next[0]?.id;
    const activeProfile = next.find((item) => item.id === activeId) ?? next[0];
    if (!activeProfile) return false;
    return saveAi(activeConfigFromProfile(base, activeProfile, next), text);
  }

  /** The draft as it may be written, or `null` while it would break the
   *  route: no model, or an OpenAI-compatible address that cannot work. The
   *  draft stays on screen with the reason under the field, and every way of
   *  saving — a blur or a pick from a list — goes through here. */
  function writableProfile(draft: LlmProfile, model?: string): LlmProfile | null {
    const nextModel = (model ?? draft.model).trim();
    if (!nextModel) return null;
    if (baseUrlBlocks(profileUrlCheck(draft))) return null;
    return { ...draft, model: nextModel, base_url: normalizeBaseUrl(draft.base_url ?? "") };
  }

  /** Commits a text field on blur.
   *
   *  `model` is passed when the value being committed is not yet in the draft:
   *  picking one from the combobox's list changes and commits in a single
   *  event, and `draftProfiles` still holds the previous id until React
   *  re-renders — the write would compare the old value against itself and
   *  conclude there was nothing to save. */
  async function commitProfile(profileId: string, model?: string) {
    const draft = draftProfiles.find((item) => item.id === profileId);
    const saved = profiles.find((item) => item.id === profileId);
    if (!draft || !saved) return;
    const normalized = writableProfile(draft, model);
    if (!normalized || JSON.stringify(normalized) === JSON.stringify(saved)) return;
    // The saved list, not the drafts: another profile's half-typed field is
    // not this write's to make.
    const urlChanged = normalized.base_url !== saved.base_url;
    const written = await writeProfiles(profiles.map((item) => (item.id === profileId ? normalized : item)), urlChanged ? "" : t("Сохранено."));
    if (written && urlChanged) setSavedUrl({ id: profileId, url: normalized.base_url ?? "" });
  }

  async function setActiveProfile(profile: LlmProfile) {
    const target = profiles.find((item) => item.id === profile.id) ?? profile;
    await saveAi(activeConfigFromProfile(mergeAi(ai, {}), target, profiles), t("Профиль «{p0}» теперь активный.", { p0: target.name }));
  }

  function startRename(profile: LlmProfile) {
    setRenamingId(profile.id);
    setRenameDraft(profile.name);
  }

/// The saved profile is used as the base rather than the draft: a field the
  /// user is still typing into has not been committed yet, and a rename must
  /// not drag it into the config along with the name.
  async function commitRename(profile: LlmProfile) {
    const next = renameDraft.trim();
    if (!next || next === profile.name) {
      setRenamingId(null);
      return;
    }
    const saved = await writeProfiles(profiles.map((item) => (item.id === profile.id ? { ...item, name: next } : item)), t("Профиль переименован."));
    if (saved) setRenamingId(null);
  }

  /// A duplicate inherits the original's key rather than an empty slot: copies
  /// are made for a different model or prompt, and demanding the same key be
  /// entered again was a step too many.
  async function duplicateProfile(source: LlmProfile) {
    const base = mergeAi(ai, {});
    const id = `profile_${Date.now().toString(36)}`;
    const copy = normalizeProfile(base, {
      ...source,
      id,
      name: t("{p0} копия", { p0: source.name }),
      api_key_ref: profileKeyRef(source),
    });
    const nextProfiles = [...profiles, copy];
    await saveAi(activeConfigFromProfile(base, copy, nextProfiles), t("Профиль продублирован."));
    setExpandedProfiles((prev) => new Set([...prev, id]));
  }

  async function deleteProfile(target: LlmProfile) {
    const base = mergeAi(ai, {});
    if (!await confirmDestructive(t("Удалить профиль «{p0}»? Ключ останется в списке, не привязанным к профилю.", { p0: target.name }))) return;
    // The key is not deleted with the profile, so its ref has to survive the
    // profile it was created with — otherwise it is lost, see `withKeySlot`.
    // This covers profiles made before the wizard began registering them.
    const keyRef = profileKeyRef(target);
    const keySlots = apiKeys[keyRef]?.available
      ? withKeySlot(base.key_slots ?? [], {
          ref: keyRef,
          label: apiKeys[keyRef].label || target.name,
          provider: target.provider,
        })
      : (base.key_slots ?? []);
    const nextProfiles = profiles.filter((profile) => profile.id !== target.id);
    if (nextProfiles.length === 0) {
      // The last profile was deleted: the flat LLM fields stay operational and
      // only the reference to the active one goes out — the same state as on a
      // fresh install.
      await saveAi(
        mergeAi(base, { profiles: [], active_profile_id: "", profile_id: "", key_slots: keySlots }),
        t("Профиль удалён."),
      );
      return;
    }
    const nextActiveId = base.active_profile_id === target.id
      ? nextProfiles[0].id
      : (base.active_profile_id || nextProfiles[0].id);
    const nextActive = nextProfiles.find((profile) => profile.id === nextActiveId) ?? nextProfiles[0];
    await saveAi(
      { ...activeConfigFromProfile(base, nextActive, nextProfiles), key_slots: keySlots },
      t("Профиль удалён."),
    );
  }

  function toggleProfile(id: string) {
    setExpandedProfiles((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  async function runTest(key: string, payload: Record<string, unknown>) {
    setTestingKey(key);
    setTestResults((prev) => { const next = { ...prev }; delete next[key]; return next; });
    try {
      const result = await invoke<TestResponse>("test_ai_prompt", payload);
      const text = result.available
        ? t("Тест пройден — LLM ответила.")
        : (result.message || result.provider_error || t("Тест не прошёл."));
      const diagnostics = result.response_snippet && !result.available
        ? { response_snippet: result.response_snippet, http_status: result.http_status }
        : undefined;
      setTestResults((prev) => ({ ...prev, [key]: { ok: result.available, text, diagnostics } }));
    } catch (e) {
      setTestResults((prev) => ({ ...prev, [key]: { ok: false, text: e instanceof Error ? e.message : String(e) } }));
    } finally {
      setTestingKey((current) => (current === key ? null : current));
    }
  }

  async function testProfile(profile: LlmProfile) {
    const testKey = testKeyFor(profile);
    const model = profile.model?.trim();
    if (!model) {
      setTestResults((prev) => ({ ...prev, [testKey]: { ok: false, text: t("Укажите модель перед тестом.") } }));
      return;
    }
    const keyRef = profileKeyRef(profile);
    if (!apiKeys[keyRef]?.available) {
      setTestResults((prev) => ({ ...prev, [testKey]: { ok: false, text: t("Слот не содержит ключ. Сохраните ключ или выберите другой слот.") } }));
      return;
    }
    await runTest(testKey, {
      profile_id: profile.id,
      profile_name: profile.name,
      provider: profile.provider,
      model,
      api_key_ref: keyRef,
      base_url: normalizeBaseUrl(profile.base_url ?? ""),
      system_prompt: effectiveSystemPrompt(profile),
      llm_reasoning: profile.llm_reasoning,
      llm_output_limit: profile.llm_output_limit,
    });
  }

  async function createProfileFromWizard(payload: { profile: LlmProfile; newKey?: { ref: string; value: string; label: string } }) {
    const base = mergeAi(ai, {});
    if (payload.newKey) {
      const result = await invoke<{ saved: boolean; label: string; masked: string }>("save_api_key", {
        key_id: payload.newKey.ref,
        key: payload.newKey.value,
        label: payload.newKey.label,
      });
      if (!result.saved) throw new Error(t("Не удалось сохранить ключ."));
      onApiKeysChanged({ ...apiKeys, [payload.newKey.ref]: { available: true, label: result.label, masked: result.masked } });
    }
    const nextProfiles = [...profiles, payload.profile];
    const nextConfig = activeConfigFromProfile(base, payload.profile, nextProfiles);
    // The key is registered right away, not only once the profile goes: a ref
    // the app has not written down is a ref it can never ask the store about.
    const keySlots = payload.newKey
      ? withKeySlot(base.key_slots ?? [], {
          ref: payload.newKey.ref,
          label: payload.newKey.label,
          provider: payload.profile.provider,
        })
      : (base.key_slots ?? []);
    let reason = "";
    const saved = await saveAi(
      { ...nextConfig, key_slots: keySlots },
      t("Профиль «{p0}» создан.", { p0: payload.profile.name }),
      (message) => { reason = message; },
    );
    if (!saved) {
      throw new Error(reason
        ? t("Не удалось сохранить профиль: {p0}", { p0: reason })
        : t("Не удалось сохранить профиль. Проверьте ошибку и повторите попытку."));
    }
    setExpandedProfiles((prev) => new Set([...prev, payload.profile.id]));
  }

  // ── Keys: saving, deleting, adding ─────────────────────────────────────

  /// Writes the list of profile-less slots into the config. The label is stored
  /// here rather than only in the OS store: a portable field for it exists only
  /// on Windows, and on macOS and Linux it would be lost on restart.
  async function saveKeySlots(next: KeySlotRecord[], onError?: (message: string) => void): Promise<boolean> {
    const before = ai?.key_slots ?? [];
    const saved = await onConfigChanged((current) => ({
      ai_processing: { key_slots: mergeKeySlots(before, next, current.ai_processing?.key_slots ?? []) },
    }), onError);
    return Boolean(saved);
  }

  async function saveSlot(slot: Slot, label: string, key: string) {
    const trimmed = key.trim();
    if (!trimmed) {
      showMessage(t("Введите значение ключа."));
      return;
    }
    const result = await invoke<{ saved: boolean; label: string; masked: string }>("save_api_key", {
      key_id: slot.ref,
      key: trimmed,
      label: label.trim(),
    });
    if (!result.saved) {
      showMessage(t("Не удалось сохранить ключ."));
      return;
    }
    onApiKeysChanged({ ...apiKeys, [slot.ref]: { available: true, label: result.label, masked: result.masked } });
    if (slot.kind === "standalone") {
      if (!await saveKeySlots(
        (ai?.key_slots ?? []).map((item) => (item.ref === slot.ref ? { ...item, label: result.label } : item)),
      )) {
        showMessage(t("Не удалось сохранить ключ."));
        return;
      }
    }
    showMessage(t("Ключ сохранён."));
    cancelEdit();
  }

  async function deleteSlot(slot: Slot) {
    if (!await confirmDestructive(t("Удалить ключ «{p0}»? Профили, ссылающиеся на этот слот, останутся без ключа.", { p0: slot.title }))) return;
    if (slot.info.available) await invoke<{ deleted: boolean }>("delete_api_key", { key_id: slot.ref });
    const next = { ...apiKeys };
    next[slot.ref] = EMPTY_KEY_INFO;
    onApiKeysChanged(next);
    // The registry entry goes with the key, whatever kind of row it was shown
    // as: it exists to remember a ref that has a key behind it, and this one no
    // longer has. A row belonging to a live profile stays — drawn from the
    // profile, now without a key.
    if (!await saveKeySlots((ai?.key_slots ?? []).filter((item) => item.ref !== slot.ref))) {
      showMessage(t("Не удалось завершить удаление ключа. Повторите попытку."));
      return;
    }
    showMessage(t("Ключ удалён."));
  }

  async function addCustomKey() {
    setNewKeyError(null);
    const trimmed = newKey.trim();
    if (!trimmed) {
      // Inside the dialog, not in the page-level toast the overlay covers.
      setNewKeyError(t("Введите значение ключа."));
      return;
    }
    const ref = pendingNewKeyRef.current ??= `key_${Date.now().toString(36)}`;
    const label = newLabel.trim() || PROVIDERS.find((p) => p.id === newProvider)?.name || "";
    const result = await invoke<{ saved: boolean; label: string; masked: string }>("save_api_key", {
      key_id: ref,
      key: trimmed,
      label,
    });
    if (!result.saved) {
      setNewKeyError(t("Не удалось сохранить ключ."));
      return;
    }
    onApiKeysChanged({ ...apiKeys, [ref]: { available: true, label: result.label, masked: result.masked } });
    let reason = "";
    if (!await saveKeySlots([...(ai?.key_slots ?? []), { ref, label, provider: newProvider }], (message) => { reason = message; })) {
      setNewKeyError(reason ? t("Не удалось сохранить ключ: {p0}", { p0: reason }) : t("Не удалось сохранить ключ."));
      return;
    }
    pendingNewKeyRef.current = null;
    setNewKey("");
    setNewLabel("");
    setNewRevealed(false);
    setAdding(false);
    showMessage(t("Ключ сохранён. Привяжите его к профилю в поле «Key ref»."));
  }

  function startAdding() {
    setNewKeyError(null);
    setAdding(true);
  }

  function closeAdding() {
    setAdding(false);
    setNewRevealed(false);
  }

  // Checked as it is typed, against the provider picked in the same dialog.
  const newKeyCheck = newKey.trim() ? checkApiKey(newProvider, null, newKey) : null;

  function startEdit(slot: Slot) {
    setEditing(slot.ref);
    setReplaceLabel(slot.info.label);
    setReplaceKey("");
    setReplaceRevealed(false);
  }

  function cancelEdit() {
    setEditing(null);
    setReplaceKey("");
    setReplaceLabel("");
    setReplaceRevealed(false);
  }

  /// «Задать ключ» from a profile row. This used to navigate to a neighbouring
  /// tab; now the keys are on the same page, so we open the right slot's editor
  /// and bring the screen to it. The slot may not exist yet — then the add modal
  /// opens with the provider already selected.
  function focusKeyForProfile(profile: LlmProfile) {
    const ref = profileKeyRef(profile);
    const slot = slots.find((item) => item.ref === ref);
    if (slot) {
      startEdit(slot);
      keysRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
      return;
    }
    setNewProvider(profile.provider);
    startAdding();
  }

  const activeProfileId = ai?.active_profile_id || ai?.profile_id || null;
  const missingProfileKeys = draftProfiles.filter((profile) => !apiKeys[profileKeyRef(profile)]?.available).length;

  return (
    <div className="page">
      {/* No actions in the header: each list carries its own «add», in its own
          heading, in the same style. The «Есть изменения / Синхронизировано»
          pill went with the explicit save — edits are written as they are
          made. */}
      <PageHeader title={t("Провайдеры и ключи")}/>

      {/* One search box for both lists, at the top of the page rather than over
          one of them. It is shown once there is enough on the page for looking
          things up to beat reading them. */}
      {slots.length + draftProfiles.length > 3 && (
        <label className="input-search input-search--clearable page-search">
          <span className="input-search__icon"><Icon name="search" size={13}/></span>
          <input
            className="field"
            type="text"
            placeholder={t("Поиск по профилям и ключам: имя, провайдер, модель, slot…")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          {search && (
            <button type="button" className="icon-btn input-search__clear" onClick={() => setSearch("")} aria-label={t("Очистить поиск")}>
              <Icon name="x" size={12}/>
            </button>
          )}
        </label>
      )}

      {message && (
        <div role="status" style={{ padding: "10px 12px", borderRadius: "var(--radius-sm)", background: "var(--bg-2)", border: "1px solid var(--line)", font: "500 12px/1.4 var(--font-sans)", marginBottom: 12 }}>
          {message}
        </div>
      )}
      {missingProfileKeys > 0 && (
        <div role="alert" style={{ padding: "10px 12px", borderRadius: "var(--radius-sm)", background: "var(--accent-soft)", border: "1px solid var(--accent-soft-2)", color: "var(--ink)", font: "500 12px/1.4 var(--font-sans)", display: "flex", gap: 8, alignItems: "center", marginBottom: 12 }}>
          <Icon name="info" size={12}/> {missingProfileKeys}  {t("проф. ссылаются на отсутствующий API-ключ. Добавьте ключ или выберите другой slot.")} </div>
      )}

      {/* ── Provider profiles ───────────────────────────────────────────── */}
      <div className="section-head">
        <SectionLabel>{t("Профили провайдеров")}</SectionLabel>
        <span className="section-head__count">
          {query ? `${visibleProfiles.length} / ${draftProfiles.length}` : draftProfiles.length}
        </span>
        <button className="btn btn--primary" onClick={() => setWizardSeed({})}>
          <Icon name="plus" size={12}/>  {t("Новый профиль")} </button>
      </div>

      <section className="card prov-list-card">
        {draftProfiles.length === 0 && (
          <div className="list-empty">
            <span>{t("Профилей ещё нет. Профиль — это связка «провайдер + ключ + модель»; из него LLM-обработка берёт всё, что ей нужно.")}</span>
          </div>
        )}
        {draftProfiles.length > 0 && visibleProfiles.length === 0 && (
          <div className="list-empty"><span>{t("Под запрос ничего не подошло.")}</span></div>
        )}
        {visibleProfiles.map((profile, i) => {
          const provider = PROVIDERS.find((item) => item.id === profile.provider) ?? PROVIDERS[0];
          const keyRef = profileKeyRef(profile);
          const keyInfo = apiKeys[keyRef];
          const urlCheck = profileUrlCheck(profile);
          const isOpen = expandedProfiles.has(profile.id);
          const isActive = profile.id === activeProfileId;
          const isRenaming = renamingId === profile.id;
          const maskedKey = keyInfo?.available ? (keyInfo.masked || "—") : "";
          const testKey = testKeyFor(profile);
          const testState = testResults[testKey];
          const testRunning = testingKey === testKey;

          return (
            <div key={profile.id} data-testid={`profile-${profile.id}`} style={{ borderTop: i === 0 ? "none" : "1px solid var(--line-soft)" }}>
              {/* The row is not one big button: a pencil and a rename field go
                  inside it, and a button inside a button is invalid. */}
              <div className="prov-row prov-row--split">
                <button type="button" className="prov-row__main" onClick={() => toggleProfile(profile.id)} aria-expanded={isOpen}>
                  <span className="prov-chev" data-open={isOpen ? "true" : "false"}>
                    <Icon name="chev-right" size={14}/>
                  </span>
                  <Hint asChild text={isActive ? t("Активный профиль") : undefined}><span className="row-dot" data-active={isActive ? "true" : "false"}/></Hint>
                  <ProviderMark provider={provider} size={14}/>
                  <div className="prov-id">
                    <div className="prov-id__top">
                      {!isRenaming && <span className="prov-id__name">{profile.name}</span>}
                    </div>
                    <span className="prov-id__sub mono">
                      {provider.name} · {profile.model}{maskedKey ? ` · ${maskedKey}` : ""}
                    </span>
                  </div>
                </button>

                {isRenaming && (
                  <input
                    className="field"
                    autoFocus
                    value={renameDraft}
                    onChange={(e) => setRenameDraft(e.target.value)}
                    onBlur={() => void commitRename(profile)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                      else if (e.key === "Escape") setRenamingId(null);
                    }}
                    maxLength={64}
                    style={{ height: 28, flex: "1 1 200px", minWidth: 0, fontSize: 13 }}
                    aria-label={t("Название профиля")}
                  />
                )}

                {/* Only the problem is worth a pill: that the key is in place
                    is already said by the mask in the line above. */}
                <div className="prov-meta">
                  {!keyInfo?.available && <span className="pill warn">{t("нет ключа")}</span>}
                </div>

                <div className="prov-row__tools">
                  <RowMenu
                    label={t("Действия с профилем")}
                    items={[
                      { id: "rename", label: t("Переименовать"), icon: "pencil", disabled: isRenaming, onSelect: () => startRename(profile) },
                      { id: "duplicate", label: t("Дублировать"), icon: "copy", onSelect: () => void duplicateProfile(profile) },
                      { id: "delete", label: t("Удалить"), icon: "trash", danger: true, onSelect: () => void deleteProfile(profile) },
                    ]}
                  />
                </div>
              </div>

              {isOpen && (
                <div className="prov-exp">
                  <div className="prov-exp-grid">
                    <div className="set-cell">
                      <span className="set-label">{t("Провайдер")}</span>
                      <CustomSelect<string>
                        value={profile.provider}
                        options={PROVIDERS.map<SelectOption<string>>((item) => ({
                          value: item.id, label: item.name, meta: providerCaption(item.id, item.id === profile.provider ? profile.base_url : undefined),
                        }))}
                        onChange={(next) => updateProfile(profile.id, { provider: next }, true)}
                      />
                    </div>
                    <div className="set-cell">
                      <span className="set-label">{t("Модель")}</span>
                      {/* The cache key is the profile, not the provider: every
                          profile has its own base_url and key, and therefore
                          its own model list. */}
                      <ModelField
                        cacheKey={profile.id}
                        value={profile.model}
                        onChange={(next) => updateProfile(profile.id, { model: next })}
                        onCommit={(next) => commitProfile(profile.id, next)}
                        query={{
                          provider: profile.provider,
                          baseUrl: profile.base_url ?? undefined,
                          apiKeyRef: keyRef,
                        }}
                        state={remoteModels}
                      />
                    </div>
                    <div className="set-cell">
                      <span className="set-label">{t("Слот ключа")}</span>
                      <CustomSelect<string>
                        value={keyRef}
                        inlineMeta
                        options={keyRefOptions(keyRef)}
                        onChange={(next) => updateProfile(profile.id, { api_key_ref: next }, true)}
                      />
                    </div>
                  </div>

                  {(needsBaseUrl(profile.provider) || profile.provider === "opencode-go" || profile.base_url) && (
                    <div className="set-cell">
                      <span className="set-label">
                        Base URL{" "}
                        <span className="profile-url-saved" aria-live="polite">
                          {savedUrl?.id === profile.id && savedUrl.url === profile.base_url && t("Сохранено.")}
                        </span>
                      </span>
                      <input
                        className="field mono"
                        aria-label="Base URL"
                        value={profile.base_url ?? ""}
                        onChange={(e) => {
                          setSavedUrl(null);
                          updateProfile(profile.id, { base_url: e.target.value });
                        }}
                        onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); }}
                        onBlur={() => commitProfile(profile.id)}
                        placeholder={profile.provider === "opencode-go" ? OPENCODE_GO_BASE_URL : (provider.endpointExample ?? "https://api.example.com/v1")}
                        aria-invalid={baseUrlBlocks(urlCheck)}
                        aria-describedby={urlCheck ? `base-url-check-${profile.id}` : undefined}
                      />
                      <FieldCheckNote id={`base-url-check-${profile.id}`} check={urlCheck} value={profile.base_url ?? ""}/>
                    </div>
                  )}

                  {!keyInfo?.available && (
                    <div style={{ padding: "8px 10px", borderRadius: "var(--radius-sm)", background: "var(--accent-soft)", border: "1px solid var(--accent-soft-2)", color: "var(--ink)", font: "500 11px/1.4 var(--font-sans)", display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                      <span>{t("Слот")} <span className="mono">{keyRef}</span> {t("пуст.")}</span>
                      <button className="btn btn--ghost" style={{ height: 24 }} onClick={() => focusKeyForProfile(profile)}>
                        <Icon name="key" size={11}/>  {t("Задать ключ")} </button>
                    </div>
                  )}

                  {!profile.model.trim() && (
                    <div className="set-warn">{t("Укажите модель — без неё профиль не сохраняется.")}</div>
                  )}

                  <div className="prov-exp__actions">
                    {/* The active profile had a disabled button reading
                        «Активный профиль» — a control that does nothing, lights
                        up under the cursor, and carried a hint offering to do
                        what had already been done. It is a statement now, and
                        the action is a button only where there is something to
                        press. */}
                    {isActive ? (
                      <span className="prov-exp__active">
                        <Icon name="check" size={12}/> {t("Активный профиль")}
                      </span>
                    ) : (
                      <Hint text={t("Сделать этот профиль активным для pipeline")}>
                        <button className="btn btn--primary" onClick={() => void setActiveProfile(profile)} disabled={saving}>
                          <Icon name="check" size={12}/> {t("Сделать активным")}
                        </button>
                      </Hint>
                    )}
                    <div className="grow"/>
                    {/* The check is an LLM request, which a transcription-only
                        provider cannot answer. */}
                    {!provider.transcriptionOnly && (
                      <Hint text={t("Короткий запрос к провайдеру: жив ли ключ и отвечает ли эндпоинт")}>
                        <button
                          className="btn btn--ghost"
                          onClick={() => void testProfile(profile)}
                          disabled={testRunning || !profile.model.trim() || baseUrlBlocks(urlCheck)}
                        >
                          <Icon name="test" size={12}/>
                          {testRunning ? t("Проверяю…") : t("Проверить связь")}
                        </button>
                      </Hint>
                    )}
                  </div>
                  {testState && (
                    <div
                      role="status"
                      style={{
                        marginTop: 8,
                        padding: "8px 10px",
                        borderRadius: "var(--radius-sm)",
                        font: "500 12px/1.4 var(--font-sans)",
                        background: testState.ok ? "var(--accent-soft)" : "var(--bg-2)",
                        border: `1px solid ${testState.ok ? "var(--accent-soft-2)" : "var(--line)"}`,
                        color: testState.ok ? "var(--ink)" : "var(--err)",
                      }}
                    >
                      <Icon name={testState.ok ? "check" : "info"} size={12}/>{" "}
                      {testState.text}
                      {testState.diagnostics && <ProviderSnippet result={testState.diagnostics}/>}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </section>

      {/* ── API keys ────────────────────────────────────────────────────── */}
      <div ref={keysRef} className="integrations-split">
        <div className="section-head">
          <SectionLabel>{t("API-ключи")}</SectionLabel>
          <span className="section-head__count">
            {query ? `${filteredSlots.length} / ${slots.length}` : slots.length}
          </span>
          <button className="btn btn--primary" onClick={startAdding}>
            <Icon name="plus" size={12}/>  {t("Добавить ключ")} </button>
        </div>

        <section className="card keys-card">
          {slots.length === 0 && (
            <div className="list-empty">
              <span>{t("Сохранённых ключей нет. Добавьте первый ключ — он появится в этом списке и сможет быть привязан к любому профилю.")}</span>
            </div>
          )}
          {slots.length > 0 && filteredSlots.length === 0 && (
            <div className="list-empty"><span>{t("Под запрос ничего не подошло.")}</span></div>
          )}
          {filteredSlots.map((slot) => {
            const provider = PROVIDERS.find((p) => p.id === slot.provider) ?? PROVIDERS[0];
            const isEditing = editing === slot.ref;
            // The same checks as typing a key into the wizard: a value that cannot
            // be a key is not saved over the one that works.
            const replaceCheck = isEditing && replaceKey.trim() ? checkApiKey(slot.provider, null, replaceKey) : null;
            return (
              <div key={slot.ref} data-testid={`key-${slot.ref}`} className="keys-row">
                <Hint asChild text={slot.isActive ? t("Используется активным профилем") : undefined}><span className="row-dot" data-active={slot.isActive ? "true" : "false"}/></Hint>
                <ProviderMark provider={provider} size={16}/>
                <div className="keys-row__id">
                  <div className="keys-row__title">{slot.title}</div>
                  <div className="keys-row__sub">{slot.sub}</div>
                </div>
                <div className="keys-row__chips">
                  {/* Three green things said one thing: a dot, a badge and the
                      text inside it. The mask is left as plain text — the badge
                      shape stays reserved for the problem below. */}
                  {slot.info.available
                    ? <span className="keys-row__mask mono">{slot.info.masked || "•••"}</span>
                    : <span className="pill warn">{t("не задан")}</span>}
                </div>
                <div className="keys-row__actions">
                  <RowMenu
                    label={t("Действия с ключом")}
                    items={[
                      slot.info.available
                        ? { id: "edit", label: t("Заменить ключ"), icon: "pencil", onSelect: () => startEdit(slot) }
                        : { id: "edit", label: t("Задать ключ"), icon: "key", onSelect: () => startEdit(slot) },
                      ...(slot.info.available || slot.kind === "standalone"
                        ? [{ id: "delete", label: t("Удалить"), icon: "trash", danger: true, onSelect: () => void deleteSlot(slot).catch((error) => showMessage(failureText(error))) }]
                        : []),
                    ]}
                  />
                </div>
                {isEditing && (
                  <div className="keys-row__edit">
                    <input
                      className="field"
                      value={replaceLabel}
                      onChange={(e) => setReplaceLabel(e.target.value)}
                      placeholder={t("Метка ключа (опционально)")}
                      maxLength={64}
                      style={{ height: 30 }}
                    />
                    <div className="keys-row__edit-row">
                      <input
                        className="field mono"
                        type={replaceRevealed ? "text" : "password"}
                        value={replaceKey}
                        onChange={(e) => setReplaceKey(e.target.value)}
                        placeholder={t("Новое значение ключа")}
                        style={{ flex: 1, fontSize: 12 }}
                        autoFocus
                        aria-invalid={apiKeyBlocks(replaceCheck)}
                        aria-describedby={replaceCheck ? `key-check-${slot.ref}` : undefined}
                      />
                      <Hint asChild text={replaceRevealed ? t("Скрыть ключ") : t("Показать ключ")}>
                        <button
                          type="button"
                          className="btn btn--icon field-reveal"
                          onClick={() => setReplaceRevealed((v) => !v)}
                          aria-label={replaceRevealed ? t("Скрыть ключ") : t("Показать ключ")}
                        >
                          <Icon name={replaceRevealed ? "eye-off" : "eye"} size={13}/>
                        </button>
                      </Hint>
                      <button className="btn btn--primary" onClick={() => void saveSlot(slot, replaceLabel, replaceKey).catch((error) => showMessage(failureText(error)))} disabled={!replaceKey.trim() || apiKeyBlocks(replaceCheck)} style={{ height: 30 }}>
                        <Icon name="check" size={12}/>  {t("Сохранить")} </button>
                      <button className="btn btn--ghost" onClick={cancelEdit} style={{ height: 30 }}>{t("Отмена")}</button>
                    </div>
                    <FieldCheckNote id={`key-check-${slot.ref}`} check={replaceCheck} value={replaceKey}/>
                  </div>
                )}
              </div>
            );
          })}
        </section>
      </div>

      {wizardSeed && (
        <ProfileWizard
          apiKeys={apiKeys}
          existingProfiles={draftProfiles}
          seed={wizardSeed}
          onClose={() => setWizardSeed(null)}
          onCreate={createProfileFromWizard}
        />
      )}

      {adding && (
        <Modal title={t("Новый API-ключ")} onClose={closeAdding} showHeader={false}>
          <div className="modal__head">
            <div>
              <h2>{t("Новый API-ключ")}</h2>
              <div className="sub">{t("Ключ сохраняется в системном хранилище учётных данных. Привязать его к профилю можно позже.")}</div>
            </div>
          </div>
          <div className="modal__body">
            <label className="wizard-field">
              <span className="wizard-label">{t("Провайдер")}</span>
              <CustomSelect<string>
                value={newProvider}
                options={PROVIDERS.map<SelectOption<string>>((p) => ({ value: p.id, label: p.name, meta: providerCaption(p.id) }))}
                onChange={(next) => setNewProvider(next)}
              />
            </label>
            <label className="wizard-field">
              <span className="wizard-label">{t("Метка (опционально)")}</span>
              <input className="field" value={newLabel} onChange={(e) => setNewLabel(e.target.value)} placeholder={t("например \"Личный Cerebras\"")} maxLength={64}/>
            </label>
            <label className="wizard-field">
              <span className="wizard-label">{t("Ключ")}</span>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="field mono"
                  type={newRevealed ? "text" : "password"}
                  value={newKey}
                  onChange={(e) => setNewKey(e.target.value)}
                  placeholder="sk-..."
                  style={{ flex: 1 }}
                  aria-invalid={apiKeyBlocks(newKeyCheck)}
                  aria-describedby={newKeyCheck ? "new-key-check" : undefined}
                />
                <Hint asChild text={newRevealed ? t("Скрыть ключ") : t("Показать ключ")}>
                  <button
                    type="button"
                    className="btn btn--icon field-reveal"
                    onClick={() => setNewRevealed((v) => !v)}
                    aria-label={newRevealed ? t("Скрыть ключ") : t("Показать ключ")}
                  >
                    <Icon name={newRevealed ? "eye-off" : "eye"} size={13}/>
                  </button>
                </Hint>
              </div>
            </label>
            <FieldCheckNote id="new-key-check" check={newKeyCheck} value={newKey}/>
            {newKeyError && <div role="alert" className="set-warn">{newKeyError}</div>}
          </div>
          <div className="modal__foot">
            <button className="btn btn--primary" onClick={() => void addCustomKey().catch((error) => setNewKeyError(failureText(error)))} disabled={!newKey.trim() || apiKeyBlocks(newKeyCheck)}>
              <Icon name="check" size={12}/>  {t("Сохранить ключ")} </button>
            <button className="btn btn--ghost" onClick={closeAdding}>{t("Отмена")}</button>
          </div>
        </Modal>
      )}
    </div>
  );
}
