//! Dictations that could neither be saved in history nor delivered.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::mutex_recover::lock;

#[derive(Clone, serde::Serialize)]
pub(crate) struct UnsavedDictation {
    session_id: u64,
    text: String,
}

#[derive(Default)]
pub(crate) struct Recovery(Mutex<Vec<UnsavedDictation>>);

impl Recovery {
    fn save(&self, session_id: u64, text: String) {
        lock(&self.0).push(UnsavedDictation { session_id, text });
    }

    fn list(&self) -> Vec<UnsavedDictation> {
        lock(&self.0).clone()
    }

    fn dismiss(&self, session_id: u64) {
        lock(&self.0).retain(|entry| entry.session_id != session_id);
    }
}

pub(crate) fn keep(app: &AppHandle, session_id: u64, text: String) -> String {
    app.state::<Recovery>().save(session_id, text);
    let _ = app.emit_to("main", "dictation-recovery", ());
    crate::ui_text::t(
        "Не удалось сохранить текст в историю. Откройте Sotto, чтобы скопировать диктовку.",
    )
}

#[tauri::command]
pub(crate) fn list_unsaved_dictations(recovery: State<'_, Recovery>) -> Vec<UnsavedDictation> {
    recovery.list()
}

#[tauri::command]
pub(crate) fn dismiss_unsaved_dictation(
    app: AppHandle,
    recovery: State<'_, Recovery>,
    session_id: u64,
) {
    recovery.dismiss(session_id);
    let _ = app.emit_to("main", "dictation-recovery", ());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_dictations_survive_reads_and_can_be_dismissed_independently() {
        let recovery = Recovery::default();
        recovery.save(1, "Первая диктовка.".into());
        recovery.save(2, "Second dictation.".into());

        let entries = recovery.list();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "Первая диктовка.");
        assert_eq!(entries[1].text, "Second dictation.");

        recovery.dismiss(1);
        let entries = recovery.list();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_id, 2);
        assert_eq!(entries[0].text, "Second dictation.");
    }
}
