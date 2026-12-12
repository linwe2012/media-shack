use super::{LlmConfig, LlmOrganizationProposal};
use crate::db::Database;
use crate::organize::{preview_batch_move_or_copy, preview_batch_rename, RenameOptions};
use std::path::Path;

// ============================================================================
// 12. Optional Local Language Model Integration (Ollama / LM Studio / OpenAI-compat)
// ============================================================================

pub fn get_llm_config(db: &Database) -> Result<LlmConfig, String> {
    Ok(db
        .get_setting::<LlmConfig>("llm_config")?
        .unwrap_or_default())
}

pub fn save_llm_config(db: &Database, cfg: &LlmConfig) -> Result<(), String> {
    db.set_setting("llm_config", cfg)
}

pub fn generate_llm_organization_proposal(
    db: &Database,
    instruction: &str,
    file_keys: &[String],
) -> Result<LlmOrganizationProposal, String> {
    let cfg = get_llm_config(db)?;
    if !cfg.enabled {
        return Err("Local LLM integration is disabled. Enable it in Settings first.".to_string());
    }
    let all_selected = crate::catalog::load_entries_by_file_keys(db, file_keys)?;
    let total_selected = all_selected.len();
    let selected: Vec<_> = all_selected.into_iter().take(40).collect();
    if selected.is_empty() {
        return Err("No catalog items selected for organization proposal.".to_string());
    }
    let analyzed_count = selected.len();
    let omitted_count = total_selected.saturating_sub(analyzed_count);
    let analyzed_keys: Vec<String> = selected.iter().map(|e| e.file_key.clone()).collect();
    let analyzed_key_set: std::collections::HashSet<&str> =
        analyzed_keys.iter().map(String::as_str).collect();

    let context_items: Vec<serde_json::Value> = selected
        .iter()
        .map(|e| {
            serde_json::json!({
                "file_key": e.file_key,
                "filename": e.filename,
                "title": e.title,
                "creator": e.creator,
                "codec": e.video_codec,
                "width": e.width,
                "height": e.height,
                "tags": e.tags.iter().map(|t| t.name.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();

    let prompt = format!(
        "You are a local media archival assistant. Respond ONLY with valid JSON matching:\n\
         {{\"summary\": \"...\", \"rename_template\": \"optional template using {{creator}},{{date}},{{title}},{{resolution}},{{index}}.{{extension}}\", \
         \"folder_template\": \"optional e.g. Media/{{creator}}/{{year}}/{{title}}.{{extension}}\", \
         \"suggested_tags\": [{{\"file_key\": \"...\", \"tags\": [\"...\"]}}]}}\n\
         User instruction: {instruction}\n\
         Media items: {}",
        serde_json::to_string(&context_items).unwrap_or_default()
    );

    let raw_text = call_local_llm_endpoint(&cfg, &prompt)?;
    let parsed: serde_json::Value = extract_json_object(&raw_text).ok_or_else(|| {
        "Local LLM returned malformed JSON instead of a valid organization proposal object."
            .to_string()
    })?;
    if !parsed.is_object() {
        return Err(
            "Local LLM response was not a JSON object; unable to build organization proposal."
                .to_string(),
        );
    }

    let mut summary = parsed
        .get("summary")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Proposed organization rules from local LLM")
        .to_string();
    if omitted_count > 0 {
        summary.push_str(&format!(
            " (Analyzed first {analyzed_count} of {total_selected} selected items; {omitted_count} omitted.)"
        ));
    }

    let mut suggested_tags = Vec::new();
    if let Some(arr) = parsed.get("suggested_tags").and_then(|v| v.as_array()) {
        for item in arr {
            if let (Some(fk), Some(tarr)) = (
                item.get("file_key").and_then(|v| v.as_str()),
                item.get("tags").and_then(|v| v.as_array()),
            ) {
                if !analyzed_key_set.contains(fk) {
                    continue;
                }
                let tags: Vec<String> = tarr
                    .iter()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect();
                if !tags.is_empty() {
                    suggested_tags.push((fk.to_string(), tags));
                }
            }
        }
    }

    let mut preview_errors = Vec::new();

    // Validate all proposed filesystem rules through the existing preview engine (NEVER execute directly!)
    let rename_preview = match parsed
        .get("rename_template")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        Some(tmpl) => match preview_batch_rename(
            db,
            &analyzed_keys,
            &RenameOptions {
                template: tmpl.to_string(),
                ..Default::default()
            },
        ) {
            Ok(prev) => Some(prev),
            Err(e) => {
                preview_errors.push(format!("Rename preview failed: {e}"));
                None
            }
        },
        None => None,
    };

    let move_preview = match parsed
        .get("folder_template")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        Some(tmpl) => {
            let base = Path::new(&selected[0].parent_dir);
            match preview_batch_move_or_copy(
                db,
                &analyzed_keys,
                base,
                Some(tmpl),
                false,
                Some("first"),
            ) {
                Ok(prev) => Some(prev),
                Err(e) => {
                    preview_errors.push(format!("Move preview failed: {e}"));
                    None
                }
            }
        }
        None => None,
    };

    Ok(LlmOrganizationProposal {
        summary,
        suggested_tags,
        rename_preview,
        move_preview,
        raw_model_output: raw_text,
        preview_errors,
        analyzed_count,
        omitted_count,
    })
}

fn call_local_llm_endpoint(cfg: &LlmConfig, prompt: &str) -> Result<String, String> {
    let base = cfg.endpoint_url.trim_end_matches('/');
    if cfg.provider == "ollama" {
        let url = format!("{base}/api/generate");
        let resp = ureq::post(&url)
            .timeout(std::time::Duration::from_secs(30))
            .send_json(serde_json::json!({
                "model": cfg.model_name,
                "prompt": prompt,
                "stream": false
            }))
            .map_err(|e| format!("Local Ollama endpoint unreachable ({url}): {e}"))?;
        let val: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
        return Ok(val
            .get("response")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string());
    }

    // LM Studio / OpenAI-compatible `/v1/chat/completions`
    let url = if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    let mut req = ureq::post(&url).timeout(std::time::Duration::from_secs(30));
    if let Some(ref key) = cfg.api_key {
        if !key.trim().is_empty() {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
    }
    let resp = req
        .send_json(serde_json::json!({
            "model": cfg.model_name,
            "messages": [{"role": "user", "content": prompt}],
            "temperature": 0.2
        }))
        .map_err(|e| format!("Local OpenAI-compatible LLM unreachable ({url}): {e}"))?;
    let val: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    Ok(val["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string())
}

fn extract_json_object(s: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
        return Some(v);
    }
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end > start {
        serde_json::from_str(&s[start..=end]).ok()
    } else {
        None
    }
}
