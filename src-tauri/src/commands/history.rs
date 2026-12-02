use crate::database::run_db;
use crate::security::path_validator::validate_job_id;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub job_id: String,
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<u64>,
    pub file_path: Option<String>,
    pub file_size: Option<u64>,
    pub format: String,
    pub quality: String,
    pub audio_only: bool,
    pub status: String,
    pub created_at: i64,
    pub completed_at: Option<i64>,
}

#[tauri::command]
pub async fn get_history(
    page: Option<u32>,
    page_size: Option<u32>,
    state: State<'_, AppState>,
) -> Result<Vec<HistoryItem>, String> {
    let p = page.unwrap_or(0);
    let ps = page_size.unwrap_or(50);
    run_db(&state.db, move |db| db.get_history(p, ps))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_history_item(job_id: String, state: State<'_, AppState>) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    run_db(&state.db, move |db| db.delete_history_item(&job_id))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    run_db(&state.db, |db| db.clear_history())
        .await
        .map_err(|e| e.to_string())
}
