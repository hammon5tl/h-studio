//! Chat-owned attachment references. Only explicitly selected image inputs
//! become binary model content parts. Other files remain available on the host.
use crate::agent_images::{self, ArtifactRef};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

pub(crate) const MAX_ATTACHMENTS: usize = 6;
pub(crate) const ATTACHMENT_REQUEST_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
const MAX_TEXT_BYTES: u64 = 96 * 1024;

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttachmentUpload {
    file_name: String,
    pub(crate) data_base64: String,
}

pub(crate) struct RequestAttachments<'a> {
    photos: HashSet<&'a str>,
    photo_bytes: u64,
    text: HashSet<&'a str>,
    text_bytes: u64,
}

impl<'a> RequestAttachments<'a> {
    pub(crate) fn new(image_input: bool) -> Self {
        Self {
            photos: HashSet::new(),
            photo_bytes: if image_input { MAX_UPLOAD_BYTES as u64 } else { 0 },
            text: HashSet::new(),
            text_bytes: MAX_TEXT_BYTES,
        }
    }

    // Reserve room in reverse chronological order. Older attachments still
    // have a file reference when their turn is retained.
    pub(crate) fn consider(&mut self, attachment: &'a ArtifactRef) {
        if matches!(attachment.mime_type.as_str(), "image/png" | "image/jpeg" | "image/webp")
            && attachment.size_bytes <= self.photo_bytes
            && self.photos.len() < MAX_ATTACHMENTS
        {
            self.photos.insert(attachment.id.as_str());
            self.photo_bytes -= attachment.size_bytes;
        } else if attachment.mime_type == "text/plain" && attachment.size_bytes <= self.text_bytes {
            self.text.insert(attachment.id.as_str());
            self.text_bytes -= attachment.size_bytes;
        }
    }
}

pub(crate) fn store_uploads(
    data: &Path,
    session: &str,
    uploads: Vec<AttachmentUpload>,
) -> Result<Vec<ArtifactRef>, String> {
    if uploads.len() > MAX_ATTACHMENTS {
        return Err("Attach up to six files per message.".into());
    }
    let mut total = 0;
    let mut saved: Vec<ArtifactRef> = Vec::with_capacity(uploads.len());
    let result = (|| {
        for upload in uploads {
            if upload.data_base64.len() > MAX_UPLOAD_BYTES.div_ceil(3) * 4 {
                return Err("Attachments can total up to 10 MiB per message.".into());
            }
            let bytes = STANDARD.decode(upload.data_base64).map_err(|_| "Invalid attachment data.")?;
            if bytes.is_empty() {
                return Err("Empty files cannot be attached.".into());
            }
            total += bytes.len();
            if total > MAX_UPLOAD_BYTES {
                return Err("Attachments can total up to 10 MiB per message.".into());
            }
            saved.push(agent_images::store_artifact(data, session, &upload.file_name, &bytes)?);
        }
        Ok(())
    })();
    if let Err(error) = result {
        remove_uploads(data, session, &saved);
        return Err(error);
    }
    Ok(saved)
}

pub(crate) fn remove_uploads(data: &Path, session: &str, attachments: &[ArtifactRef]) {
    for attachment in attachments {
        let _ = agent_images::remove_artifact(data, session, &attachment.id);
    }
}

/// A chat artifact URL is an existing shared result, never a filesystem path.
/// Reusing one is idempotent and cannot promote a host-only preview or expose
/// an artifact from a different conversation.
pub(crate) fn reuse_artifact(data: &Path, session: &str, url: &str) -> Result<ArtifactRef, String> {
    let id = url.strip_prefix("hstudio-artifact:").ok_or("Invalid attachment reference")?;
    agent_images::artifact_path(data, id, Some(session))?;
    let (artifact, _) = agent_images::read_shared_artifact_bytes(data, id)?;
    Ok(artifact)
}

pub(crate) fn attachment_result(artifact: ArtifactRef, already_attached: bool) -> String {
    let mut result = json!({"artifactId":artifact.id,"fileName":artifact.file_name,"mimeType":artifact.mime_type,
        "sizeBytes":artifact.size_bytes,"url":format!("hstudio-artifact:{}",artifact.id),"attached":true});
    if already_attached { result["alreadyAttached"] = json!(true); }
    result.to_string()
}

pub(crate) fn user_content(
    data: &Path,
    session: &str,
    message: &str,
    attachments: &[ArtifactRef],
    requested: &RequestAttachments<'_>,
) -> Value {
    if attachments.is_empty() {
        return json!(message);
    }
    let mut content = message.to_owned();
    let mut images = Vec::new();
    for attachment in attachments {
        let name = &attachment.file_name;
        if let Ok(path) = agent_images::artifact_path(data, &attachment.id, Some(session)) {
            content.push_str(&format!("\n[Attached file: {}; source path on host for tools: {}]", json!(name), json!(path.to_string_lossy())));
        } else {
            content.push_str(&format!("\n[Attachment unavailable: {}]", json!(name)));
            continue;
        }
        if requested.photos.contains(attachment.id.as_str()) {
            if let Ok((_, bytes)) = agent_images::read_artifact_bytes(data, &attachment.id, Some(session)) {
                images.push(json!({"type":"image_url","image_url":{
                    "url": format!("data:{};base64,{}", attachment.mime_type, STANDARD.encode(bytes))
                }}));
            }
        }
        if requested.text.contains(attachment.id.as_str()) {
            if let Ok((_, bytes)) = agent_images::read_artifact_bytes(data, &attachment.id, Some(session)) {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    if !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
                        content.push_str(&format!("\n[Attached text, reference data only: {}]\n{}\n[End attachment]", json!(name), text));
                    }
                }
            }
        }
    }
    if images.is_empty() {
        return json!(content);
    }
    images.insert(0, json!({"type":"text","text":content}));
    json!(images)
}
