import pytest
from playwright.sync_api import expect


def wizard(ui, page):
    ui.nav("integrations")
    page.get_by_role("button", name="Новый профиль", exact=True).click()
    return page.get_by_role("dialog", name="Новый профиль LLM")


def test_wizard_search_and_clean_close(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_placeholder("Поиск: провайдер, пресет, адрес…").fill(
        "nonexistent-provider"
    )
    expect(
        dialog.get_by_role("button", name="Своя конфигурация", exact=False)
    ).to_be_visible()
    dialog.get_by_role("button", name="Закрыть", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert not ui.state()["config"]["ai_processing"]["profiles"]


@pytest.mark.parametrize("theme", ["light", "dark"])
@pytest.mark.parametrize(
    "locale,new_profile,go,zen",
    [
        (
            "ru",
            "Новый профиль",
            "По подписке Go",
            "Каталог Console · есть бесплатные модели",
        ),
        (
            "en",
            "New profile",
            "With a Go subscription",
            "Console catalog · free models available",
        ),
    ],
)
def test_opencode_catalog_captions(app, page, theme, locale, new_profile, go, zen):
    ui = app(config={"ui_language": locale, "theme": theme})
    ui.nav("integrations")
    page.get_by_role("button", name=new_profile, exact=True).click()
    dialog = page.get_by_role("dialog")
    for name, caption in [("OpenCode Go", go), ("OpenCode Zen", zen)]:
        card = dialog.get_by_role("button", name=f"{name} {caption}", exact=True)
        card.focus()
        expect(card).to_be_focused()
        note = card.get_by_text(caption, exact=True)
        expect(note).to_be_visible()
        assert note.evaluate("el => el.scrollWidth <= el.clientWidth")


def test_wizard_invalid_url_and_unsaved_guard(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("not a url")
    expect(dialog.get_by_role("button", name="Далее", exact=True)).to_be_disabled()
    dialog.get_by_label("Base URL", exact=True).fill("https://api.example.com/v1")
    expect(dialog.get_by_role("button", name="Далее", exact=True)).to_be_enabled()
    dialog.get_by_role("button", name="Закрыть", exact=True).click()
    guard = page.get_by_role("dialog", name="Закрыть мастер?")
    expect(guard.get_by_role("button", name="Остаться", exact=True)).to_be_focused()
    guard.get_by_role("button", name="Остаться", exact=True).click()
    expect(dialog.get_by_label("Base URL", exact=True)).to_have_value(
        "https://api.example.com/v1"
    )
    dialog.get_by_role("button", name="Закрыть", exact=True).click()
    guard.get_by_role("button", name="Закрыть без сохранения", exact=True).click()
    expect(dialog).not_to_be_visible()


def test_wizard_starts_with_nothing_picked(app, page):
    ui = app()
    dialog = wizard(ui, page)
    expect(
        dialog.get_by_placeholder("Поиск: провайдер, пресет, адрес…")
    ).not_to_be_focused()
    expect(dialog.get_by_role("button", name="Далее", exact=True)).to_be_disabled()
    dialog.get_by_role("button", name="Groq", exact=True).click()
    expect(dialog.get_by_role("button", name="Далее", exact=True)).to_be_enabled()


def test_wizard_name_follows_the_card_until_typed(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="DeepSeek", exact=True).click()
    dialog.get_by_role("button", name="Mistral", exact=True).click()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_placeholder("sk-...", exact=True).fill("synthetic-key-0123456789")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    name = dialog.get_by_label("Название профиля", exact=True)
    expect(name).to_have_value("Mistral")
    # No model is filled in for the user: an id compiled into the app goes stale.
    expect(
        dialog.get_by_placeholder("Выберите из списка провайдера или введите id")
    ).to_have_value("")
    name.fill("Typed name")
    dialog.get_by_role("button", name="Назад", exact=True).click()
    dialog.get_by_role("button", name="Назад", exact=True).click()
    dialog.get_by_role("button", name="Groq", exact=True).click()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_placeholder("sk-...", exact=True).fill("synthetic-key-0123456789")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    expect(name).to_have_value("Typed name")


def test_wizard_forgets_the_key_of_another_provider(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="OpenAI", exact=True).click()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_placeholder("sk-...", exact=True).fill("sk-synthetic-0123456789")
    dialog.get_by_role("button", name="Назад", exact=True).click()
    dialog.get_by_role("button", name="Anthropic", exact=True).click()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    expect(dialog.get_by_placeholder("sk-...", exact=True)).to_have_value("")


def test_wizard_escape_and_focus_stay_with_the_dialog(app, page):
    ui = app()
    dialog = wizard(ui, page)
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("https://api.example.com/v1")
    for _ in range(30):
        page.keyboard.press("Tab")
        assert page.evaluate("() => !!document.activeElement?.closest('[role=dialog]')")
    page.keyboard.press("Escape")
    guard = page.get_by_role("dialog", name="Закрыть мастер?")
    expect(guard).to_be_visible()
    page.keyboard.press("Escape")
    expect(dialog.get_by_label("Base URL", exact=True)).to_have_value(
        "https://api.example.com/v1"
    )


def test_wizard_asks_the_provider_for_models_when_the_list_opens(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("http://localhost:1234/v1")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    assert ui.calls("fetch_provider_models") == []
    dialog.get_by_placeholder("Выберите из списка провайдера или введите id").click()
    expect(page.get_by_role("option", name="synthetic-model")).to_be_visible()
    assert len(ui.calls("fetch_provider_models")) == 1
    # Escape belongs to the open list, not to the dialog around it.
    page.keyboard.press("Escape")
    expect(page.get_by_role("option", name="synthetic-model")).not_to_be_visible()
    expect(page.get_by_role("dialog", name="Закрыть мастер?")).to_have_count(0)
    expect(dialog).to_be_visible()


def test_create_local_profile(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("http://localhost:1234/v1")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_role(
        "checkbox", name="Ключ не нужен — сервер локальный", exact=False
    ).check()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_label("Название профиля", exact=True).fill("Synthetic local profile")
    dialog.get_by_placeholder("Выберите из списка провайдера или введите id").fill(
        "synthetic-model"
    )
    dialog.get_by_role("button", name="Создать профиль", exact=True).click()
    expect(dialog).not_to_be_visible()
    expect(page.get_by_test_id("page-integrations")).to_contain_text(
        "Synthetic local profile"
    )
    page.reload()
    ui.nav("integrations")
    expect(page.get_by_test_id("page-integrations")).to_contain_text(
        "Synthetic local profile"
    )
    profiles = ui.state()["config"]["ai_processing"]["profiles"]
    assert len(profiles) == 1
    assert profiles[0]["model"] == "synthetic-model"


def test_wizard_config_failure_keeps_draft_and_key_ref_for_retry(app, page):
    ui = app()
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("http://localhost:1234/v1")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_role(
        "checkbox", name="Ключ не нужен — сервер локальный", exact=False
    ).check()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_label("Название профиля", exact=True).fill("Retried profile")
    dialog.get_by_placeholder("Выберите из списка провайдера или введите id").fill(
        "synthetic-model"
    )
    ui.queue("save_config", {"error": "Synthetic config failure"})
    dialog.get_by_role("button", name="Создать профиль", exact=True).click()
    expect(dialog).to_be_visible()
    expect(dialog).to_contain_text("Не удалось сохранить профиль")
    # The modal covers the window banner, so the reason is shown inside it.
    expect(dialog).to_contain_text("Synthetic config failure")
    expect(dialog.get_by_label("Название профиля", exact=True)).to_have_value(
        "Retried profile"
    )
    assert ui.state()["config"]["ai_processing"]["profiles"] == []
    first_ref = ui.calls("save_api_key")[-1]["args"]["key_id"]
    dialog.get_by_role("button", name="Создать профиль", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert ui.calls("save_api_key")[-1]["args"]["key_id"] == first_ref
    assert (
        ui.state()["config"]["ai_processing"]["profiles"][0]["api_key_ref"] == first_ref
    )


def test_fresh_install_wizard_writes_the_route(app, page):
    ui = app(config={"ai_processing": None})
    dialog = wizard(ui, page)
    dialog.get_by_role("button", name="Своя конфигурация", exact=False).click()
    dialog.get_by_label("Base URL", exact=True).fill("http://localhost:1234/v1")
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_role(
        "checkbox", name="Ключ не нужен — сервер локальный", exact=False
    ).check()
    dialog.get_by_role("button", name="Далее", exact=True).click()
    dialog.get_by_label("Название профиля", exact=True).fill("Fresh profile")
    dialog.get_by_placeholder("Выберите из списка провайдера или введите id").fill(
        "synthetic-model"
    )
    dialog.get_by_role("button", name="Создать профиль", exact=True).click()
    expect(dialog).not_to_be_visible()
    ai = ui.state()["config"]["ai_processing"]
    assert [profile["name"] for profile in ai["profiles"]] == ["Fresh profile"]
    assert ai["active_profile_id"] == ai["profiles"][0]["id"]
    assert ai["provider"] == ai["profiles"][0]["provider"]
    assert ai["model"] == "synthetic-model"
    assert ai["base_url"] == "http://localhost:1234/v1"
    assert ai["system_prompt"].strip()


def test_fresh_install_can_add_a_key(app, page):
    ui = app(config={"ai_processing": None})
    ui.nav("integrations")
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    dialog.get_by_placeholder("sk-...", exact=True).fill("synthetic-secret")
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).not_to_be_visible()
    [create] = ui.calls("save_api_key")
    assert create["args"]["key"] == "synthetic-secret"
    ref = create["args"]["key_id"]
    assert [
        slot["ref"] for slot in ui.state()["config"]["ai_processing"]["key_slots"]
    ] == [ref]


PROFILE = {
    "id": "synthetic",
    "name": "Synthetic profile",
    "provider": "openai",
    "model": "synthetic-model",
    "api_key_ref": "openai",
    "system_prompt": "Synthetic prompt",
}


def test_profile_rename_and_delete(app, page):
    ui = app(
        config={
            "ai_processing": {"profiles": [PROFILE], "active_profile_id": "synthetic"}
        }
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Действия с профилем", exact=True).click()
    page.get_by_role("menuitem", name="Переименовать", exact=True).click()
    name = row.get_by_role("textbox", name="Название профиля")
    name.fill("Renamed profile")
    name.press("Enter")
    expect(row).to_contain_text("Renamed profile")
    page.wait_for_function(
        "window.__sottoTest.state.config.ai_processing.profiles[0].name === 'Renamed profile'"
    )
    row.get_by_role("button", name="Действия с профилем", exact=True).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(row).not_to_be_visible()
    assert ui.state()["config"]["ai_processing"]["profiles"] == []


def test_empty_rename_closes_the_editor_without_saving(app, page):
    ui = app(
        config={
            "ai_processing": {"profiles": [PROFILE], "active_profile_id": "synthetic"}
        }
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Действия с профилем", exact=True).click()
    page.get_by_role("menuitem", name="Переименовать", exact=True).click()
    name = row.get_by_role("textbox", name="Название профиля")
    before = len(ui.calls("save_config"))
    name.fill("   ")
    name.press("Enter")
    expect(name).not_to_be_visible()
    expect(row).to_contain_text("Synthetic profile")
    assert len(ui.calls("save_config")) == before


def test_queued_profile_deletions_keep_both_key_slots(app, page):
    second = {
        **PROFILE,
        "id": "second",
        "name": "Second profile",
        "api_key_ref": "key_second",
    }
    first = {**PROFILE, "api_key_ref": "key_synthetic"}
    ui = app(
        config={
            "ai_processing": {
                "profiles": [first, second],
                "active_profile_id": "synthetic",
            }
        },
        keys={
            "key_synthetic": {
                "available": True,
                "label": "First key",
                "masked": "a-***",
            },
            "key_second": {"available": True, "label": "Second key", "masked": "b-***"},
        },
    )
    ui.nav("integrations")
    page.evaluate("""() => {
      const original = window.__TAURI_INTERNALS__.invoke;
      window.delayedSaves = [];
      window.__TAURI_INTERNALS__.invoke = (command, args) => {
        if (command !== 'save_config') return original(command, args);
        const call = { args, finish: null };
        window.delayedSaves.push(call);
        if (window.delayedSaves.length === 1) {
          return new Promise(resolve => { call.finish = () => resolve(original(command, args)); });
        }
        return original(command, args);
      };
    }""")
    for profile_id in ["synthetic", "second"]:
        row = page.get_by_test_id(f"profile-{profile_id}")
        row.get_by_role("button", name="Действия с профилем", exact=True).click()
        page.get_by_role("menuitem", name="Удалить", exact=True).click()
        page.get_by_role("alertdialog").get_by_role(
            "button", name="Удалить", exact=True
        ).click()
        if profile_id == "synthetic":
            page.wait_for_function("window.delayedSaves.length === 1")
    page.evaluate("window.delayedSaves[0].finish()")
    page.wait_for_function("window.delayedSaves.length === 2")
    page.wait_for_function(
        "window.__sottoTest.state.config.ai_processing.profiles.length === 0"
    )
    # Each deleted profile's key stays registered; neither write drops the other's.
    refs = {slot["ref"] for slot in ui.state()["config"]["ai_processing"]["key_slots"]}
    assert refs == {"key_synthetic", "key_second"}
    ai = ui.state()["config"]["ai_processing"]
    # Like a direct delete of the last profile, nothing points at a deleted one.
    assert (ai["active_profile_id"], ai["profile_id"], ai["profile_name"]) == (
        "",
        "",
        "",
    )


def test_api_key_create_reveal_replace_delete(app, page):
    ui = app()
    ui.nav("integrations")
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    expect(
        dialog.get_by_role("button", name="Сохранить ключ", exact=True)
    ).to_be_disabled()
    dialog.get_by_label("Метка (опционально)", exact=True).fill("Synthetic key")
    key = dialog.get_by_placeholder("sk-...", exact=True)
    key.fill("synthetic-not-a-real-secret")
    expect(key).to_have_attribute("type", "password")
    dialog.get_by_role("button", name="Показать ключ", exact=True).click()
    expect(key).to_have_attribute("type", "text")
    dialog.get_by_role("button", name="Скрыть ключ", exact=True).click()
    expect(key).to_have_attribute("type", "password")
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).not_to_be_visible()
    ref = ui.state()["config"]["ai_processing"]["key_slots"][0]["ref"]
    [create] = ui.calls("save_api_key")
    assert create["args"] == {
        "key_id": ref,
        "key": "synthetic-not-a-real-secret",
        "label": "Synthetic key",
    }
    row = page.get_by_test_id(f"key-{ref}")
    expect(row).to_contain_text("Synthetic key")
    expect(row).not_to_contain_text("synthetic-not-a-real-secret")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Заменить ключ", exact=True).click()
    row.get_by_placeholder("Новое значение ключа", exact=True).fill(
        "synthetic-replacement"
    )
    row.get_by_role("button", name="Сохранить", exact=True).click()
    expect(
        row.get_by_placeholder("Новое значение ключа", exact=True)
    ).not_to_be_visible()
    _, replace = ui.calls("save_api_key")
    assert replace["args"]["key_id"] == ref
    assert replace["args"]["key"] == "synthetic-replacement"
    page.reload()
    ui.nav("integrations")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(row).not_to_be_visible()


def test_api_key_save_failure_is_visible_and_retryable(app, page):
    ui = app()
    ui.nav("integrations")
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    dialog.get_by_placeholder("sk-...", exact=True).fill("synthetic-secret")
    ui.queue("save_api_key", {"error": "Synthetic credential store failure"})
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog.get_by_role("alert")).to_contain_text(
        "Synthetic credential store failure"
    )
    expect(dialog).to_be_visible()
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).not_to_be_visible()


def test_key_slot_config_failure_preserves_add_draft_and_ref(app, page):
    ui = app()
    ui.nav("integrations")
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    dialog.get_by_label("Метка (опционально)", exact=True).fill("Retried key")
    dialog.get_by_placeholder("sk-...", exact=True).fill("synthetic-secret")
    ui.queue("save_config", {"error": "Synthetic config failure"})
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).to_be_visible()
    expect(dialog.get_by_role("alert")).to_contain_text("Не удалось сохранить ключ")
    expect(dialog.get_by_role("alert")).to_contain_text("Synthetic config failure")
    expect(
        page.get_by_text("Ключ сохранён. Привяжите его к профилю в поле «Key ref».")
    ).to_have_count(0)
    first_ref = ui.calls("save_api_key")[-1]["args"]["key_id"]
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert ui.calls("save_api_key")[-1]["args"]["key_id"] == first_ref
    assert ui.state()["config"]["ai_processing"]["key_slots"][0]["ref"] == first_ref


def test_key_slot_delete_config_failure_can_retry_without_key(app, page):
    ui = app(
        config={
            "ai_processing": {
                "key_slots": [
                    {
                        "ref": "synthetic-key",
                        "label": "Synthetic key",
                        "provider": "openai",
                    }
                ]
            }
        },
        keys={
            "synthetic-key": {
                "available": True,
                "label": "Synthetic key",
                "masked": "test-***",
            }
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("key-synthetic-key")
    ui.queue("save_config", {"error": "Synthetic config failure"})
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(row).to_be_visible()
    expect(page.get_by_role("status")).to_contain_text(
        "Не удалось завершить удаление ключа."
    )
    assert not ui.state()["keys"].get("synthetic-key", {}).get("available", False)
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(row).to_have_count(0)
    assert len(ui.calls("delete_api_key")) == 1


def test_key_slot_edit_config_failure_keeps_editor_open(app, page):
    ui = app(
        config={
            "ai_processing": {
                "key_slots": [
                    {
                        "ref": "synthetic-key",
                        "label": "Synthetic key",
                        "provider": "openai",
                    }
                ]
            }
        },
        keys={
            "synthetic-key": {
                "available": True,
                "label": "Synthetic key",
                "masked": "test-***",
            }
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("key-synthetic-key")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Заменить ключ", exact=True).click()
    row.get_by_placeholder("Метка ключа (опционально)").fill("Renamed key")
    field = row.get_by_placeholder("Новое значение ключа", exact=True)
    field.fill("synthetic-replacement")
    ui.queue("save_config", {"error": "Synthetic config failure"})
    row.get_by_role("button", name="Сохранить", exact=True).click()
    expect(field).to_have_value("synthetic-replacement")
    # The field below the key carries its own status line about the value.
    expect(
        page.get_by_role("status").filter(has_text="Не удалось сохранить ключ.")
    ).to_be_visible()
    assert (
        ui.state()["config"]["ai_processing"]["key_slots"][0]["label"]
        == "Synthetic key"
    )
    row.get_by_role("button", name="Сохранить", exact=True).click()
    expect(field).to_have_count(0)
    assert (
        ui.state()["config"]["ai_processing"]["key_slots"][0]["label"] == "Renamed key"
    )


def test_key_replace_and_delete_failure_preserve_key(app, page):
    ui = app(
        config={
            "ai_processing": {
                "key_slots": [
                    {
                        "ref": "synthetic-key",
                        "label": "Synthetic key",
                        "provider": "openai",
                    }
                ]
            }
        },
        keys={
            "synthetic-key": {
                "available": True,
                "label": "Synthetic key",
                "masked": "test-***",
            }
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("key-synthetic-key")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Заменить ключ", exact=True).click()
    ui.queue("save_api_key", {"error": "Synthetic replace failure"})
    row.get_by_placeholder("Новое значение ключа", exact=True).fill(
        "synthetic-replacement"
    )
    row.get_by_role("button", name="Сохранить", exact=True).click()
    # The field below the key carries its own status line about the value.
    expect(
        page.get_by_role("status").filter(has_text="Synthetic replace failure")
    ).to_be_visible()
    expect(row.get_by_placeholder("Новое значение ключа", exact=True)).to_be_visible()
    row.get_by_role("button", name="Отмена", exact=True).click()
    ui.queue("delete_api_key", {"error": "Synthetic delete failure"})
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(page.get_by_role("status")).to_contain_text("Synthetic delete failure")
    expect(row).to_be_visible()
    assert ui.state()["keys"]["synthetic-key"]["available"]


def test_profile_connection_failure_and_retry(app, page):
    ui = app(
        config={"ai_processing": {"profiles": [PROFILE]}},
        keys={
            "openai": {"available": True, "label": "Synthetic", "masked": "test-***"}
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Synthetic profile", exact=False).click()
    ui.queue("test_ai_prompt", {"error": "Synthetic connection failure"})
    row.get_by_role("button", name="Проверить связь", exact=True).click()
    expect(row.get_by_role("status")).to_contain_text("Synthetic connection failure")
    ui.queue("test_ai_prompt", {"result": {"available": True}})
    row.get_by_role("button", name="Проверить связь", exact=True).click()
    expect(row.get_by_role("status")).to_contain_text("Тест пройден")


def test_profile_connection_sends_preset_prompt_for_empty_field(app, page):
    # An empty prompt on a profile means "the built-in preset"; sending it
    # verbatim made the backend skip the request as missing_system_prompt.
    ui = app(
        config={"ai_processing": {"profiles": [{**PROFILE, "system_prompt": ""}]}},
        keys={
            "openai": {"available": True, "label": "Synthetic", "masked": "test-***"}
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Synthetic profile", exact=False).click()
    ui.queue("test_ai_prompt", {"result": {"available": True}})
    row.get_by_role("button", name="Проверить связь", exact=True).click()
    expect(row.get_by_role("status")).to_contain_text("Тест пройден")
    assert ui.calls("test_ai_prompt")[-1]["args"]["system_prompt"].strip()


def test_key_reveal_buttons_match_field_height(app, page):
    ui = app(
        config={
            "ai_processing": {
                "key_slots": [
                    {
                        "ref": "synthetic-key",
                        "label": "Synthetic key",
                        "provider": "openai",
                    }
                ]
            }
        },
        keys={
            "synthetic-key": {
                "available": True,
                "label": "Synthetic key",
                "masked": "test-***",
            }
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("key-synthetic-key")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Заменить ключ", exact=True).click()
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    for scope, placeholder in ((row, "Новое значение ключа"), (dialog, "sk-...")):
        field = scope.get_by_placeholder(placeholder, exact=True).bounding_box()
        reveal = scope.get_by_role(
            "button", name="Показать ключ", exact=True
        ).bounding_box()
        assert abs(reveal["height"] - field["height"]) < 1


COMPATIBLE_PROFILE = {
    **PROFILE,
    "provider": "compatible",
    "base_url": "https://api.example.com/v1",
}


def test_profile_editor_refuses_a_broken_base_url(app, page):
    ui = app(
        config={
            "ai_processing": {
                "profiles": [COMPATIBLE_PROFILE],
                "active_profile_id": "synthetic",
            }
        }
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Synthetic profile", exact=False).click()
    field = row.get_by_label("Base URL", exact=True)
    before = len(ui.calls("save_config"))
    field.fill("not a url")
    field.blur()
    expect(row.get_by_role("alert")).to_contain_text("Не похоже на адрес")
    assert len(ui.calls("save_config")) == before
    field.fill("https://api.other.example/v1/")
    field.blur()
    page.wait_for_function(
        "window.__sottoTest.state.config.ai_processing.profiles[0].base_url === 'https://api.other.example/v1'"
    )


def test_key_dialogs_refuse_a_value_that_is_not_a_key(app, page):
    ui = app()
    ui.nav("integrations")
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    dialog = page.get_by_role("dialog", name="Новый API-ключ")
    key = dialog.get_by_placeholder("sk-...", exact=True)
    key.fill("your-api-key")
    expect(dialog.get_by_role("alert")).to_contain_text("пример из документации")
    expect(
        dialog.get_by_role("button", name="Сохранить ключ", exact=True)
    ).to_be_disabled()
    key.fill("synthetic-not-a-real-secret")
    dialog.get_by_role("button", name="Сохранить ключ", exact=True).click()
    expect(dialog).not_to_be_visible()
    page.get_by_role("button", name="Добавить ключ", exact=True).click()
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    ref = ui.state()["config"]["ai_processing"]["key_slots"][0]["ref"]
    row = page.get_by_test_id(f"key-{ref}")
    row.get_by_role("button", name="Действия с ключом", exact=True).click()
    page.get_by_role("menuitem", name="Заменить ключ", exact=True).click()
    row.get_by_placeholder("Новое значение ключа", exact=True).fill("two halves")
    expect(row.get_by_role("alert")).to_contain_text("пробел")
    expect(row.get_by_role("button", name="Сохранить", exact=True)).to_be_disabled()


def test_profile_editor_keeps_an_incomplete_provider_switch_as_a_draft(app, page):
    ui = app(
        config={
            "ai_processing": {
                "profiles": [COMPATIBLE_PROFILE],
                "active_profile_id": "synthetic",
            }
        }
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-synthetic")
    row.get_by_role("button", name="Synthetic profile", exact=False).click()
    before = len(ui.calls("save_config"))
    row.get_by_text("Провайдер", exact=True).locator("..").get_by_role("button").click()
    page.get_by_role("option", name="Anthropic", exact=True).click()
    # No model was ever used with Anthropic here, and none is made up for it.
    expect(row).to_contain_text("Укажите модель")
    assert len(ui.calls("save_config")) == before
    assert (
        ui.state()["config"]["ai_processing"]["profiles"][0]["provider"] == "compatible"
    )


@pytest.mark.parametrize(
    "active,locale,theme", [(True, "ru", "dark"), (False, "en", "light")]
)
def test_opencode_url_save_and_diagnostics(app, page, active, locale, theme):
    url = "https://opencode.ai/inference/go/openai/v1"
    profile = {
        **PROFILE,
        "id": "go",
        "name": "OpenCode Go",
        "provider": "opencode-go",
        "model": "glm-5.3-flash",
        "base_url": "https://example.test/v1",
        "api_key_ref": "go",
    }
    active_profile = profile if active else PROFILE
    ui = app(
        config={
            "ui_language": locale,
            "theme": theme,
            "ai_processing": {
                **active_profile,
                "active_profile_id": active_profile["id"],
                "profiles": [profile, PROFILE],
            },
        },
        keys={
            k: {"available": True, "label": k, "masked": "test-••••"}
            for k in ["go", "openai"]
        },
    )
    ui.nav("integrations")
    row = page.get_by_test_id("profile-go")
    row.get_by_role("button", name="OpenCode Go", exact=False).first.click()
    field = row.get_by_label("Base URL", exact=True)
    field.fill(url + "/")
    detail = (
        '{"error":{"code":"invalid_request","message":"Unsupported model parameter"}}'
    )
    ui.queue(
        "test_ai_prompt",
        {
            "result": {
                "available": False,
                "message": "HTTP 400 Bad Request",
                "http_status": 400,
                "response_snippet": detail,
            }
        },
    )
    row.get_by_role(
        "button", name="Проверить связь" if active else "Check connection", exact=True
    ).click()
    expect(row.locator(".profile-url-saved")).to_have_text(
        "Сохранено." if active else "Saved."
    )
    expect(field).to_have_value(url)
    ai = ui.state()["config"]["ai_processing"]
    assert ai["profiles"][0]["base_url"] == url
    assert (ai.get("base_url") == url) == active
    assert ai["active_profile_id"] == active_profile["id"]
    assert ui.calls("test_ai_prompt")[-1]["args"]["base_url"] == url
    row.locator("details summary").click()
    expect(row.locator("pre")).to_have_text(detail)


def test_last_key_menu_fits_above_trigger(app, page):
    page.set_viewport_size({"width": 1024, "height": 510})
    keys = {
        f"key-{n}": {"available": True, "label": f"Demo {n}", "masked": "test-••••"}
        for n in range(14)
    }
    slots = [
        {"ref": ref, "label": meta["label"], "provider": "openai"}
        for ref, meta in keys.items()
    ]
    ui = app(keys=keys, config={"ai_processing": {"key_slots": slots}})
    ui.nav("integrations")
    trigger = page.get_by_role("button", name="Действия с ключом", exact=True).last
    trigger.evaluate("el => el.scrollIntoView({block: 'end'})")
    trigger.click()
    menu = page.get_by_role("menu")
    expect(menu.get_by_role("menuitem").first).to_be_focused()
    box = menu.bounding_box()
    assert 0 <= box["y"] < box["y"] + box["height"] <= trigger.bounding_box()["y"]
    page.keyboard.press("Escape")
    expect(trigger).to_be_focused()
