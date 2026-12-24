//! Read bounded GGUF metadata and tensor descriptors; tensor data stays on disk.
#[path = "gguf_memory.rs"]
mod memory;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime},
};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(skip)]
    pub header_bytes: u64,
    pub name: Option<String>,
    pub architecture: Option<String>,
    pub context_length: Option<u64>,
    pub parameter_count: Option<u64>,
    pub file_type: Option<u64>,
    pub quantization: Option<String>,
    pub role: ModelRole,
    pub role_source: String,
    pub tensor_count: u64,
    pub tensor_info_complete: bool,
    #[serde(skip)]
    pub split_index: Option<u64>,
    #[serde(skip)]
    pub split_count: Option<u64>,
    #[serde(skip)]
    pub required_file_bytes: Option<u64>,
    #[serde(skip)]
    pub tensor_span_error: Option<String>,
    pub compatibility_error: Option<String>,
    #[serde(skip)]
    pub draft_metadata: DraftMetadata,
    #[serde(skip)]
    pub adapter_type: Option<String>,
    #[serde(skip)]
    pub(crate) tensor_dimensions: HashMap<String, [u64; 4]>,
    pub model_defaults: ModelDefaults,
    pub capabilities: ModelCapabilities,
    pub memory_metadata: MemoryMetadata,
}
impl Metadata {
    /// Header-only inspection can pass the publisher's total length; local
    /// preflight passes the real file length. Parsing a prefix itself never
    /// pretends that the downloaded prefix contains all model weights.
    pub fn validate_weight_span(&self, actual_file_bytes: u64) -> Result<(), String> {
        if let Some(error) = &self.tensor_span_error {
            return Err(error.clone());
        }
        if self
            .required_file_bytes
            .is_some_and(|required| required > actual_file_bytes)
        {
            return Err("The GGUF file is truncated: its tensor data extends beyond the available file bytes. Download the complete file again.".into());
        }
        Ok(())
    }

    pub(crate) fn standalone_split_issue(&self) -> Option<String> {
        if let Some(count) = self.split_count.filter(|count| *count > 1) {
            let part = match self.split_index.filter(|index| *index < count) {
                Some(index) => format!("part {} of", index + 1),
                None => "part of".into(),
            };
            return Some(format!(
                "This GGUF is {part} a {count}-file model. Download the complete shard set to use it."
            ));
        }
        self.split_index.is_some_and(|index| index > 0).then(|| {
            "This GGUF is a secondary shard. Download the complete shard set to use it.".into()
        })
    }

    /// Only call after every member of a split set has been verified/merged.
    pub fn finalize_split_role(&mut self) {
        self.update_split_role();
        self.set_draft_method();
        self.set_embedded_mtp_capability();
    }

    fn update_split_role(&mut self) {
        if self.role_source == "gguf.type"
            || !matches!(
                self.architecture.as_deref(),
                Some("qwen35" | "qwen35moe" | "qwen3next" | "qwen4exp")
            )
            || !self.memory_metadata.tensor_footprint_complete
        {
            return;
        }
        if let (Some(blocks), Some(nextn)) = (
            self.memory_metadata.block_count,
            self.memory_metadata.nextn_predict_layers,
        ) {
            if nextn > 0 && blocks > nextn {
                let base = blocks - nextn;
                let indices = &self.memory_metadata.tensor_layer_footprints;
                if indices.iter().any(|layer| layer.index < base) {
                    self.role = ModelRole::Primary;
                    self.role_source = "gguf.tensorLayout".into();
                } else if !indices.is_empty()
                    && self.memory_metadata.has_mtp_projection
                    && indices
                        .iter()
                        .all(|layer| layer.index >= base && layer.index < blocks)
                {
                    self.role = ModelRole::Draft;
                    self.role_source = "gguf.tensorLayout".into();
                    self.capabilities.draft_method = Some("draft-mtp".into());
                }
            }
        }
    }

    fn set_embedded_mtp_capability(&mut self) {
        let memory = &self.memory_metadata;
        let verified = self.role == ModelRole::Primary
            && matches!(self.architecture.as_deref(), Some(
                "qwen35" | "qwen35moe" | "qwen3next" | "qwen4exp" | "deepseek2" | "deepseek32"
                | "deepseek4" | "glm4moe" | "glm5-next" | "glm-dsa" | "cohere2moe"
                | "bailingmoe3" | "mimo2" | "mellum" | "nemotron_h_moe" | "hy_v3" | "step35"
            ))
            && memory.has_native_mtp_projection
            && memory.nextn_predict_layers.zip(memory.block_count)
                .is_some_and(|(nextn, blocks)| nextn > 0 && blocks > nextn)
            && memory.tensor_layer_footprints.iter().any(|layer| layer.index == 0);
        self.capabilities.embedded_mtp = verified.then_some(true);
    }

    fn set_draft_method(&mut self) {
        let memory = &self.memory_metadata;
        self.capabilities.draft_method = match self.architecture.as_deref() {
            Some("dflash") if memory.dspark_markov_w1 && memory.dspark_markov_w2 => Some("draft-dspark"),
            Some("dflash") if memory.dspark_markov_w1 || memory.dspark_markov_w2 => {
                self.compatibility_error.get_or_insert_with(|| "The DSpark GGUF has an incomplete Markov head".into());
                None
            }
            Some("dflash") => Some("draft-dflash"),
            Some("eagle3") => Some("draft-eagle3"),
            Some("gemma4-assistant") => Some("draft-mtp"),
            _ if self.role == ModelRole::Draft && memory.has_native_mtp_projection => Some("draft-mtp"),
            _ => None,
        }.map(str::to_owned);
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftMetadata {
    pub embedding_length_out: Option<u64>,
    pub target_embedding_length: Option<u64>,
    pub target_layers: Option<Vec<i64>>,
    pub dspark_block_size: Option<u64>,
    pub dspark_has_confidence_head: bool,
    pub tokenizer_model: Option<String>,
    pub bos_token_id: Option<u64>,
    pub eos_token_id: Option<u64>,
    pub add_bos_token: Option<bool>,
    pub add_eos_token: Option<bool>,
    pub vocab: Option<VocabFingerprint>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VocabFingerprint {
    pub token_count: u64,
    pub prefix_hashes: Vec<VocabPrefix>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VocabPrefix {
    pub end_token_id_exclusive: u64,
    pub sha256: String,
}

/// Mirror llama.cpp's vocabulary comparison range (IDs >=5, at most128 extra
/// tokens), using hashes instead of retaining every tokenizer string. Unlike a
/// name-based family guess this catches equal-size vocabularies with different
/// token assignments. Unknown evidence is left to the engine's final check.
fn read_vocab(f: &mut HeaderReader, kind: u32) -> Result<Option<VocabFingerprint>, String> {
    if kind != 9 {
        value(f, kind, 0, false)?;
        return Ok(None);
    }
    let item = u32le(f)?;
    let count = u64le(f)?;
    f.add_items(count)?;
    if count > MAX_METADATA_ITEMS {
        return Err("GGUF metadata array is too large".into());
    }
    if item != 8 {
        for _ in 0..count {
            value(f, item, 1, false)?;
        }
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut prefixes = Vec::new();
    for index in 0..count {
        let length = u64le(f)?;
        if length > 1_048_576 {
            return Err("GGUF string is too large".into());
        }
        let mut token = vec![0; length as usize];
        f.read_exact(&mut token).map_err(|e| e.to_string())?;
        if index >= 5 {
            hash.update(length.to_le_bytes());
            hash.update(token);
        }
        let end = index + 1;
        if end >= count.saturating_sub(128) {
            prefixes.push(VocabPrefix {
                end_token_id_exclusive: end,
                sha256: format!("{:x}", hash.clone().finalize()),
            });
        }
    }
    Ok(Some(VocabFingerprint {
        token_count: count,
        prefix_hashes: prefixes,
    }))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRole {
    Primary,
    Embedding,
    Projector,
    Draft,
    Adapter,
    #[default]
    Unknown,
}
impl ModelRole {
    pub fn is_auxiliary(self) -> bool {
        matches!(self, Self::Projector | Self::Draft | Self::Adapter)
    }
}

/// Sidecar names are a fallback, not proof that a complete language model can
/// only be used as a draft. In particular, ordinary small draft models remain
/// valid primary models. GGUF tensor/architecture evidence takes precedence.
pub fn filename_role(name: &str) -> ModelRole {
    let lower = name.to_ascii_lowercase();
    let name = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    if name.starts_with("mmproj-") || name.starts_with("mmproj_") {
        ModelRole::Projector
    } else if [
        "mtp-", "mtp_", "mtp-only", "dflash-", "dflash_", "drafter-", "drafter_",
        "eagle3-", "eagle3_", "dspark-", "dspark_",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        || matches!(name, "dflash.gguf" | "drafter.gguf" | "dspark.gguf" | "eagle3.gguf")
    {
        ModelRole::Draft
    } else if name.starts_with("projector-") || name.starts_with("projector_") {
        ModelRole::Projector
    } else {
        ModelRole::Unknown
    }
}

fn removed_quantization(format: &str, replacement: &str) -> String {
    format!("{format} is no longer supported by the bundled llama.cpp runtime. Download this model in {replacement} or another supported quantization; renaming the file will not convert its weights.")
}

/// Catalog guidance when no header has been inspected yet. Tensor descriptors
/// and GGUF file_type remain authoritative for renamed or misleading files.
pub fn removed_quantization_error(name: &str) -> Option<String> {
    let upper = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_uppercase();
    [
        ("Q4_0_4_4", "Q4_0"),
        ("Q4_0_4_8", "Q4_0"),
        ("Q4_0_8_8", "Q4_0"),
        ("IQ4_NL_4_4", "IQ4_NL"),
        ("IQ4_NL_4_8", "IQ4_NL"),
        ("IQ4_NL_8_8", "IQ4_NL"),
    ]
    .into_iter()
    .find_map(|(format, replacement)| {
        upper
            .match_indices(format)
            .any(|(start, _)| {
                let before = upper.as_bytes().get(start.wrapping_sub(1));
                let after = upper.as_bytes().get(start + format.len());
                before.is_none_or(|b| !b.is_ascii_alphanumeric())
                    && after.is_none_or(|b| !b.is_ascii_alphanumeric())
            })
            .then(|| removed_quantization(format, replacement))
    })
}

fn tensor_quantization_error(kind: u32) -> Option<String> {
    match kind {
        31 => Some(removed_quantization("Q4_0_4_4", "Q4_0")),
        32 => Some(removed_quantization("Q4_0_4_8", "Q4_0")),
        33 => Some(removed_quantization("Q4_0_8_8", "Q4_0")),
        36 => Some(removed_quantization("IQ4_NL_4_4", "IQ4_NL")),
        37 => Some(removed_quantization("IQ4_NL_4_8", "IQ4_NL")),
        38 => Some(removed_quantization("IQ4_NL_8_8", "IQ4_NL")),
        _ => None,
    }
}

/// Reject demonstrated incompatibility before llama.cpp can hit an assertion.
/// Missing model metadata never becomes a fabricated compatibility guarantee;
/// the engine still performs its full load-time checks.
pub fn validate_draft_compatibility(
    primary: &Metadata,
    draft: &Metadata,
    mode: &str,
) -> Result<(), String> {
    if primary.role == ModelRole::Embedding || draft.role == ModelRole::Embedding {
        return Err("Embedding and encoder models cannot be used as generative chat or speculative draft models".into());
    }
    let architecture = draft.architecture.as_deref();
    if let Some(required) = match architecture {
        Some("dflash") if draft.capabilities.draft_method.as_deref() == Some("draft-dspark") => Some("draft-dspark"),
        Some("dflash") => Some("draft-dflash"),
        Some("eagle3") => Some("draft-eagle3"),
        Some("gemma4-assistant") => Some("draft-mtp"),
        _ if draft.role == ModelRole::Draft && draft.role_source == "gguf.tensorLayout" => {
            Some("draft-mtp")
        }
        _ => None,
    } {
        if mode != required {
            return Err(format!("This auxiliary requires the {required} draft type"));
        }
    }
    if mode == "draft-dspark" && (draft.capabilities.draft_method.as_deref() != Some("draft-dspark")
        || draft.draft_metadata.dspark_block_size.is_none_or(|size| !(2..=128).contains(&size)))
    {
        return Err("DSpark requires a GGUF with the Markov head and a valid draft block size".into());
    }
    if matches!(mode, "draft-dflash" | "draft-dspark" | "draft-eagle3") {
        let required = if mode == "draft-eagle3" { "eagle3" } else { "dflash" };
        if architecture.is_some_and(|arch| arch != required) {
            return Err(format!(
                "{mode} requires an auxiliary with the {required} architecture"
            ));
        }
        if architecture == Some(required) {
            let layers = draft.draft_metadata.target_layers.as_deref().ok_or(
                "This auxiliary has no target layer metadata; choose a compatible GGUF conversion",
            )?;
            if layers.is_empty() || mode == "draft-eagle3" && layers.len() != 3 {
                return Err(
                    "The auxiliary target layer layout is invalid for this draft type".into(),
                );
            }
            let maximum = primary.memory_metadata.block_count;
            if layers.iter().any(|layer| {
                *layer < 0
                    || maximum.is_some_and(|maximum| {
                        if mode == "draft-eagle3" {
                            *layer as u64 > maximum
                        } else {
                            *layer as u64 >= maximum
                        }
                    })
            }) {
                return Err("The auxiliary refers to target layers outside the primary model; choose an auxiliary trained for this model".into());
            }
            let expected_width = draft.draft_metadata.target_embedding_length.or_else(|| {
                (required == "dflash")
                    .then_some(draft.memory_metadata.embedding_length)
                    .flatten()
            });
            if let (Some(target), Some(expected)) =
                (primary.memory_metadata.embedding_length, expected_width)
            {
                if target != expected {
                    return Err(
                        "The auxiliary target hidden width does not match the primary model".into(),
                    );
                }
            }
        }
    }
    if mode == "draft-simple" && draft.role.is_auxiliary() {
        return Err(
            "Simple drafting requires a complete language model, not auxiliary weights".into(),
        );
    }
    if mode == "draft-mtp" {
        let target_arch = match architecture {
            Some("gemma4-assistant") => Some("gemma4"),
            Some("qwen35" | "qwen35moe" | "qwen3next" | "qwen4exp" | "deepseek2" | "deepseek3" | "deepseek32") => architecture,
            _ => None,
        };
        if let (Some(expected), Some(actual)) = (target_arch, primary.architecture.as_deref()) {
            if expected != actual {
                return Err(format!(
                    "This MTP auxiliary requires a {expected} primary model"
                ));
            }
        }
        if draft.memory_metadata.nextn_predict_layers == Some(0) {
            return Err("This file declares no MTP prediction layers; choose an MTP auxiliary or another draft type".into());
        }
        if architecture == Some("gemma4-assistant") {
            if let (Some(nextn), Some(blocks)) = (
                draft.memory_metadata.nextn_predict_layers,
                draft.memory_metadata.block_count,
            ) {
                if nextn == 0 || nextn != blocks {
                    return Err(
                        "The Gemma assistant MTP layer layout is incompatible with this runtime"
                            .into(),
                    );
                }
            }
        }
        let width = |metadata: &Metadata| {
            metadata
                .draft_metadata
                .embedding_length_out
                .or(metadata.memory_metadata.embedding_length)
        };
        if let (Some(target), Some(auxiliary)) = (width(primary), width(draft)) {
            if target != auxiliary {
                return Err("The MTP auxiliary hidden width does not match the primary model; select an auxiliary trained for this model".into());
            }
        }
    }
    // EAGLE3 can intentionally use a reduced vocabulary with a learned token
    // map. Applying ordinary draft vocab equality to it would reject valid pairs.
    if mode == "draft-eagle3" {
        return Ok(());
    }
    let target = &primary.draft_metadata;
    let auxiliary = &draft.draft_metadata;
    let known_tokenizer =
        |model: &str| matches!(model, "llama" | "gpt2" | "bert" | "t5" | "rwkv" | "plamo2");
    if let (Some(a), Some(b)) = (
        target.tokenizer_model.as_deref(),
        auxiliary.tokenizer_model.as_deref(),
    ) {
        if known_tokenizer(a) && known_tokenizer(b) && a != b {
            return Err("Draft and primary tokenizer types do not match".into());
        }
    }
    for (label, a, b, a_id, b_id) in [
        (
            "BOS",
            target.add_bos_token,
            auxiliary.add_bos_token,
            target.bos_token_id,
            auxiliary.bos_token_id,
        ),
        (
            "EOS",
            target.add_eos_token,
            auxiliary.add_eos_token,
            target.eos_token_id,
            auxiliary.eos_token_id,
        ),
    ] {
        if let (Some(a), Some(b)) = (a, b) {
            if a != b || a && matches!((a_id, b_id), (Some(x), Some(y)) if x != y) {
                return Err(format!(
                    "Draft and primary {label} token settings do not match"
                ));
            }
        }
    }
    if let (Some(a), Some(b)) = (&target.vocab, &auxiliary.vocab) {
        if a.token_count.abs_diff(b.token_count) > 128 {
            return Err("Draft and primary vocabularies differ by more than 128 tokens".into());
        }
        let end = a.token_count.min(b.token_count);
        let hash = |vocab: &VocabFingerprint| {
            vocab
                .prefix_hashes
                .iter()
                .find(|prefix| prefix.end_token_id_exclusive == end)
                .map(|prefix| prefix.sha256.clone())
        };
        if matches!((hash(a), hash(b)), (Some(x), Some(y)) if x != y) {
            return Err("Draft and primary vocabularies assign different text to the same token IDs; choose a compatible draft model".into());
        }
    }
    Ok(())
}

#[derive(Default)]
struct TensorLayout {
    blocks: HashSet<u64>,
    has_legacy_mtp: bool,
    has_mtp_projection: bool,
    mtp_projection_layers: HashSet<u64>,
    dspark_markov_w1: bool,
    dspark_markov_w2: bool,
}
impl TensorLayout {
    fn observe(&mut self, name: &str) {
        if let Some((index, _)) = name.strip_prefix("blk.").and_then(|s| s.split_once('.')) {
            if let Ok(index) = index.parse() {
                self.blocks.insert(index);
                if name.ends_with(".nextn.eh_proj.weight") {
                    self.mtp_projection_layers.insert(index);
                }
            }
        }
        self.has_legacy_mtp |= name.starts_with("mtp.");
        self.has_mtp_projection |= name.contains(".nextn.") || name.contains(".eh_proj.");
        self.dspark_markov_w1 |= name == "markov_w1.weight";
        self.dspark_markov_w2 |= name == "markov_w2.weight";
    }
}

fn model_role(
    kv: &HashMap<String, String>,
    layout: &TensorLayout,
    path: &Path,
) -> (ModelRole, String) {
    let arch = kv
        .get("general.architecture")
        .map(String::as_str)
        .unwrap_or_default();
    let kind = kv
        .get("general.type")
        .map(String::as_str)
        .unwrap_or_default();
    let explicit = match kind {
        "projector" | "mmproj" => Some(ModelRole::Projector),
        "adapter" => Some(ModelRole::Adapter),
        "mtp" | "drafter" | "draft" => Some(ModelRole::Draft),
        "embedding" | "embeddings" => Some(ModelRole::Embedding),
        _ => None,
    };
    if let Some(role) = explicit {
        return (role, "gguf.type".into());
    }
    // These are dedicated encoder/embedding architectures in the pinned
    // llama.cpp runtime. Do not infer this from model titles or pooling flags:
    // a decoder may support both generation and embeddings.
    if matches!(
        arch,
        "bert"
            | "modern-bert"
            | "nomic-bert"
            | "nomic-bert-moe"
            | "neo-bert"
            | "jina-bert-v2"
            | "jina-bert-v3"
            | "eurobert"
            | "gemma-embedding"
            | "gemma-embedding2"
    ) {
        return (ModelRole::Embedding, "gguf.architecture".into());
    }
    if matches!(arch, "clip" | "vision") {
        return (ModelRole::Projector, "gguf.architecture".into());
    }
    if arch.is_empty() && has_projector_metadata(kv) {
        return (ModelRole::Projector, "gguf.projectorMetadata".into());
    }
    if matches!(arch, "gemma4-assistant" | "dflash" | "eagle3") {
        return (ModelRole::Draft, "gguf.architecture".into());
    }
    let number = |suffix: &str| {
        kv.get(&format!("{arch}.{suffix}"))
            .and_then(|v| v.parse::<u64>().ok())
    };
    // Qwen's --mtp converter preserves the base architecture and declared
    // block_count. Only its tensor directory distinguishes a standalone head
    // from the same architecture with embedded MTP weights. Never infer this
    // from one shard: other shards may contain all the primary layers.
    let single_file = kv
        .get("split.count")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1)
        <= 1
        && !crate::library::is_split_gguf(&path.to_string_lossy());
    if single_file && matches!(arch, "qwen35" | "qwen35moe" | "qwen3next" | "qwen4exp") {
        if let (Some(blocks), Some(nextn)) = (number("block_count"), number("nextn_predict_layers"))
        {
            if nextn > 0 && blocks > nextn {
                let primary_blocks = blocks - nextn;
                let has_primary = layout.blocks.iter().any(|index| *index < primary_blocks);
                let head_only = !layout.blocks.is_empty()
                    && layout
                        .blocks
                        .iter()
                        .all(|index| *index >= primary_blocks && *index < blocks);
                if !has_primary && layout.has_mtp_projection && (head_only || layout.has_legacy_mtp)
                {
                    return (ModelRole::Draft, "gguf.tensorLayout".into());
                }
                if has_primary {
                    return (ModelRole::Primary, "gguf.tensorLayout".into());
                }
            }
        }
    }
    // A complete ordinary transformer is usable as a primary even when its
    // filename says draft. Naming alone must not override actual model layers.
    if layout.blocks.contains(&0) {
        return (ModelRole::Primary, "gguf.tensorLayout".into());
    }
    let named = filename_role(&path.to_string_lossy());
    if !single_file && !arch.is_empty() {
        return (ModelRole::Primary, "gguf.architecture".into());
    }
    if named.is_auxiliary() {
        return (named, "filename".into());
    }
    if !arch.is_empty() {
        (ModelRole::Primary, "gguf.architecture".into())
    } else {
        (ModelRole::Unknown, "unavailable".into())
    }
}

fn runtime_architecture(name: &str) -> Option<&'static str> {
    static ARCHITECTURES: OnceLock<serde_json::Value> = OnceLock::new();
    let catalog = ARCHITECTURES.get_or_init(|| {
        serde_json::from_str(include_str!("../../src/lib/llamaRuntimeArchitectures.json"))
            .expect("bundled llama.cpp architecture catalog must be valid JSON")
    });
    catalog["architectures"].get(name)?.get("cache")?.as_str()
}

pub(crate) fn runtime_loads_architecture(name: &str) -> bool {
    matches!(
        runtime_architecture(name),
        Some("kv" | "special" | "none" | "auxiliary")
    )
}

fn has_projector_metadata(kv: &HashMap<String, String>) -> bool {
    kv.get("clip.projector_type")
        .is_some_and(|value| !value.is_empty())
        && ["clip.has_vision_encoder", "clip.has_audio_encoder"]
            .iter()
            .any(|key| kv.get(*key).is_some_and(|value| value == "true"))
}

fn architecture_from_namespace(kv: &HashMap<String, String>) -> Option<String> {
    if has_projector_metadata(kv) {
        return Some("clip".into());
    }
    let mut candidates = kv.iter().filter_map(|(key, value)| {
        let prefix = key.strip_suffix(".block_count")?;
        let positive = |v: Option<&String>| {
            v.and_then(|v| v.parse::<u64>().ok()).is_some_and(|n| n > 0)
        };
        (runtime_architecture(prefix).is_some()
            && positive(Some(value))
            && positive(kv.get(&format!("{prefix}.embedding_length")))
            && positive(kv.get(&format!("{prefix}.context_length"))))
        .then_some(prefix)
    });
    let candidate = candidates.next()?;
    candidates.next().is_none().then(|| candidate.to_owned())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDefaults {
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u64>,
    pub min_p: Option<f64>,
    pub repeat_penalty: Option<f64>,
    pub source: String,
}
impl Default for ModelDefaults {
    fn default() -> Self {
        Self {
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            repeat_penalty: None,
            source: "unavailable".into(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct ModelCapabilities {
    pub reasoning: Option<bool>,
    pub thinking_toggle: Option<bool>,
    pub reasoning_effort: Option<bool>,
    pub reasoning_effort_levels: Option<Vec<String>>,
    pub reasoning_effort_default: Option<String>,
    pub tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_input: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_output: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded_mtp: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_method: Option<String>,
    pub source: String,
}
impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            reasoning: None,
            thinking_toggle: None,
            reasoning_effort: None,
            reasoning_effort_levels: None,
            reasoning_effort_default: None,
            tool_calls: None,
            image_input: None,
            image_output: None,
            embedded_mtp: None,
            draft_method: None,
            source: "unavailable".into(),
        }
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct MemoryMetadata {
    pub architecture: Option<String>,
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub attention_head_count: Option<u64>,
    pub attention_head_count_kv: Option<u64>,
    pub attention_key_length: Option<u64>,
    pub attention_value_length: Option<u64>,
    pub context_length: Option<u64>,
    pub tensor_data_bytes: Option<u64>,
    pub tensor_layer_bytes: Option<Vec<u64>>,
    pub tensor_layer_max_bytes: Option<Vec<u64>>,
    pub tensor_layer_footprints: Vec<TensorLayerFootprint>,
    pub tensor_input_bytes: Option<u64>,
    pub tensor_input_embedding_bytes: Option<u64>,
    pub tensor_output_bytes: Option<u64>,
    pub tensor_output_projection_bytes: Option<u64>,
    pub tensor_output_max_bytes: Option<u64>,
    pub tensor_other_bytes: Option<u64>,
    pub largest_tensor_bytes: Option<u64>,
    pub output_embedding_tied: Option<bool>,
    pub tensor_footprint_complete: bool,
    pub has_mtp_projection: bool,
    #[serde(skip)]
    pub has_native_mtp_projection: bool,
    #[serde(skip)]
    pub dspark_markov_w1: bool,
    #[serde(skip)]
    pub dspark_markov_w2: bool,
    pub attention_head_counts: Option<Vec<u64>>,
    pub attention_head_counts_kv: Option<Vec<u64>>,
    pub attention_key_lengths: Option<Vec<u64>>,
    pub attention_value_lengths: Option<Vec<u64>>,
    pub sliding_window_pattern: Option<Vec<bool>>,
    pub sliding_window_interval: Option<u64>,
    pub attention_key_length_swa: Option<u64>,
    pub attention_value_length_swa: Option<u64>,
    pub attention_kv_lora_rank: Option<u64>,
    pub rope_dimension_count: Option<u64>,
    pub attention_key_length_mla: Option<u64>,
    pub attention_value_length_mla: Option<u64>,
    pub attention_shared_kv_layers: Option<u64>,
    pub feed_forward_length: Option<u64>,
    pub feed_forward_lengths: Option<Vec<u64>>,
    pub vocab_size: Option<u64>,
    pub sliding_window: Option<u64>,
    pub recurrent_layers: Option<Vec<bool>>,
    pub full_attention_interval: Option<u64>,
    pub nextn_predict_layers: Option<u64>,
    pub ssm_conv_kernel: Option<u64>,
    pub ssm_inner_size: Option<u64>,
    pub ssm_state_size: Option<u64>,
    pub ssm_group_count: Option<u64>,
    pub short_conv_cache: Option<u64>,
    pub causal_attention: Option<bool>,
    pub decision_block_count: Option<u64>,
    pub wkv_head_size: Option<u64>,
    pub token_shift_count: Option<u64>,
    pub attention_indexer_key_length: Option<u64>,
    pub attention_indexer_pool_size: Option<u64>,
    pub attention_indexer_type: Option<u64>,
    pub attention_indexer_types: Option<Vec<u64>>,
    pub attention_kv_source_map: Option<Vec<u64>>,
    pub attention_kv_source_layers: Option<Vec<u64>>,
    pub attention_indexer_source_layers: Option<Vec<u64>>,
    pub attention_compression_ratios: Option<Vec<u64>>,
    pub attention_compression_ratio: Option<u64>,
    pub kda_head_dimension: Option<u64>,
    pub ple_layers: Option<Vec<u64>>,
    pub ple_conv_kernel: Option<u64>,
    pub ple_ngram_size: Option<u64>,
    pub hyper_connection_count: Option<u64>,
    pub has_recurrent_state: bool,
    pub has_per_layer_attention: bool,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TensorLayerFootprint {
    pub index: u64,
    pub bytes: u64,
    pub max_tensor_bytes: u64,
}
impl MemoryMetadata {
    /// Combine descriptors from a verified complete shard set. Never use one
    /// shard's encoded bytes as the footprint of the whole model.
    pub fn merge_tensor_footprint(&mut self, other: &Self) {
        let add = |a: Option<u64>, b: Option<u64>| a.zip(b).and_then(|(a, b)| a.checked_add(b));
        self.tensor_data_bytes = add(self.tensor_data_bytes, other.tensor_data_bytes);
        self.tensor_input_bytes = add(self.tensor_input_bytes, other.tensor_input_bytes);
        self.tensor_input_embedding_bytes = add(
            self.tensor_input_embedding_bytes,
            other.tensor_input_embedding_bytes,
        );
        self.tensor_output_bytes = add(self.tensor_output_bytes, other.tensor_output_bytes);
        self.tensor_output_projection_bytes = add(
            self.tensor_output_projection_bytes,
            other.tensor_output_projection_bytes,
        );
        self.tensor_output_max_bytes = self
            .tensor_output_max_bytes
            .zip(other.tensor_output_max_bytes)
            .map(|(a, b)| a.max(b));
        self.tensor_other_bytes = add(self.tensor_other_bytes, other.tensor_other_bytes);
        self.largest_tensor_bytes = self
            .largest_tensor_bytes
            .zip(other.largest_tensor_bytes)
            .map(|(a, b)| a.max(b));
        // gguf-split copies architecture metadata only to shard0. Sparse layer
        // records therefore carry attribution independently of its presence.
        let mut layers = std::collections::BTreeMap::<u64, (u64, u64)>::new();
        let mut layer_overflow = false;
        for record in self
            .tensor_layer_footprints
            .iter()
            .chain(&other.tensor_layer_footprints)
        {
            let item = layers.entry(record.index).or_default();
            if let Some(bytes) = item.0.checked_add(record.bytes) {
                item.0 = bytes;
            } else {
                layer_overflow = true;
            }
            item.1 = item.1.max(record.max_tensor_bytes);
        }
        self.tensor_layer_footprints = layers
            .iter()
            .map(|(index, (bytes, max))| TensorLayerFootprint {
                index: *index,
                bytes: *bytes,
                max_tensor_bytes: *max,
            })
            .collect();
        self.tensor_layer_bytes = self
            .block_count
            .filter(|count| *count <= 100_000 && !layer_overflow)
            .map(|count| {
                (0..count)
                    .map(|index| layers.get(&index).map(|(bytes, _)| *bytes).unwrap_or(0))
                    .collect()
            });
        self.tensor_layer_max_bytes = self
            .block_count
            .filter(|count| *count <= 100_000 && !layer_overflow)
            .map(|count| {
                (0..count)
                    .map(|index| layers.get(&index).map(|(_, max)| *max).unwrap_or(0))
                    .collect()
            });
        self.tensor_footprint_complete &=
            other.tensor_footprint_complete && self.tensor_data_bytes.is_some();
        self.has_mtp_projection |= other.has_mtp_projection;
        self.has_native_mtp_projection |= other.has_native_mtp_projection;
        self.dspark_markov_w1 |= other.dspark_markov_w1;
        self.dspark_markov_w2 |= other.dspark_markov_w2;
        self.output_embedding_tied = self
            .tensor_input_embedding_bytes
            .zip(self.tensor_output_projection_bytes)
            .map(|(input, output)| input > 0 && output == 0);
    }
}

const MAX_HEADER_BYTES: u64 = 32 * 1024 * 1024;
const MAX_METADATA_ITEMS: u64 = 1_000_000;
struct HeaderReader {
    file: BufReader<File>,
    size: u64,
    position: u64,
    items: u64,
}
impl HeaderReader {
    fn read_exact(&mut self, buffer: &mut [u8]) -> std::io::Result<()> {
        if self.position.saturating_add(buffer.len() as u64) > MAX_HEADER_BYTES {
            return Err(std::io::Error::other(
                "GGUF header exceeds the 32 MiB scan budget",
            ));
        }
        self.file.read_exact(buffer)?;
        self.position += buffer.len() as u64;
        Ok(())
    }
    fn add_items(&mut self, n: u64) -> Result<(), String> {
        self.items = self
            .items
            .checked_add(n)
            .ok_or("GGUF metadata item overflow")?;
        if self.items > MAX_METADATA_ITEMS {
            return Err("GGUF metadata exceeds the aggregate scan budget".into());
        }
        Ok(())
    }
}
fn bytes<const N: usize>(f: &mut HeaderReader) -> Result<[u8; N], String> {
    let mut b = [0; N];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}
fn u32le(f: &mut HeaderReader) -> Result<u32, String> {
    Ok(u32::from_le_bytes(bytes(f)?))
}
fn u64le(f: &mut HeaderReader) -> Result<u64, String> {
    Ok(u64::from_le_bytes(bytes(f)?))
}
fn string(f: &mut HeaderReader) -> Result<String, String> {
    let n = u64le(f)?;
    if n > 1_048_576 {
        return Err("GGUF string is too large".into());
    }
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    String::from_utf8(b).map_err(|_| "Invalid UTF-8 in GGUF header".into())
}
fn skip(f: &mut HeaderReader, n: u64) -> Result<(), String> {
    let pos = f.position;
    let end = pos.checked_add(n).ok_or("GGUF header overflow")?;
    if end > f.size {
        return Err("Truncated GGUF header".into());
    }
    if end > MAX_HEADER_BYTES {
        return Err("GGUF header exceeds the 32 MiB scan budget".into());
    }
    f.file.seek_relative(n as i64).map_err(|e| e.to_string())?;
    f.position = end;
    Ok(())
}
fn value(
    f: &mut HeaderReader,
    kind: u32,
    depth: u8,
    capture: bool,
) -> Result<Option<String>, String> {
    if depth > 2 {
        return Err("Nested GGUF metadata is too deep".into());
    }
    match kind {
        0 => Ok(Some(bytes::<1>(f)?[0].to_string())),
        1 => Ok(Some((bytes::<1>(f)?[0] as i8).to_string())),
        2 => Ok(Some(u16::from_le_bytes(bytes(f)?).to_string())),
        3 => Ok(Some(i16::from_le_bytes(bytes(f)?).to_string())),
        4 => Ok(Some(u32le(f)?.to_string())),
        5 => Ok(Some(i32::from_le_bytes(bytes(f)?).to_string())),
        6 => {
            let value = f32::from_le_bytes(bytes(f)?);
            Ok((capture && value.is_finite()).then(|| value.to_string()))
        }
        7 => Ok(Some((bytes::<1>(f)?[0] != 0).to_string())),
        8 => {
            if capture {
                Ok(Some(string(f)?))
            } else {
                let n = u64le(f)?;
                skip(f, n)?;
                Ok(None)
            }
        }
        9 => {
            let item = u32le(f)?;
            let n = u64le(f)?;
            if n > MAX_METADATA_ITEMS {
                return Err("GGUF metadata array is too large".into());
            }
            let width = match item {
                0 | 1 | 7 => Some(1),
                2 | 3 => Some(2),
                4..=6 => Some(4),
                10..=12 => Some(8),
                _ => None,
            };
            if capture && depth == 0 && n <= 4096 && matches!(item, 4 | 5 | 7 | 10 | 11) {
                f.add_items(n)?;
                let mut values = Vec::new();
                for _ in 0..n {
                    values.push(value(f, item, depth + 1, true)?.unwrap_or_default());
                }
                return Ok(Some(format!("[{}]", values.join(","))));
            }
            if let Some(w) = width {
                // Fixed-width arrays skipped by one seek count against the
                // byte budget, not the per-element parsing budget.
                skip(f, n.checked_mul(w).ok_or("GGUF array overflow")?)?;
            } else {
                f.add_items(n)?;
                for _ in 0..n {
                    value(f, item, depth + 1, false)?;
                }
            }
            Ok(None)
        }
        10 => Ok(Some(u64le(f)?.to_string())),
        11 => Ok(Some(i64::from_le_bytes(bytes(f)?).to_string())),
        12 => {
            let value = f64::from_le_bytes(bytes(f)?);
            Ok((capture && value.is_finite()).then(|| value.to_string()))
        }
        _ => Err(format!("Unsupported GGUF metadata type {kind}")),
    }
}

pub fn read(path: &Path) -> Result<Metadata, String> {
    read_metadata(path, false)
}

/// Scans, sends and estimates keep asking for the same headers, and hashing a
/// large vocabulary takes tens of milliseconds. Reuse a parsed header until the
/// size or modification time of its file changes.
pub(crate) fn read_metadata(path: &Path, retain_dimensions: bool) -> Result<Metadata, String> {
    // ponytail: a deleted file keeps its entry (about 15 KB) until exit; drop
    // missing paths after a scan if libraries ever churn enough to matter.
    type Parsed = HashMap<(PathBuf, bool), ((u64, SystemTime), Metadata)>;
    static PARSED: OnceLock<Mutex<Parsed>> = OnceLock::new();
    let parsed = PARSED.get_or_init(Default::default);
    let key = (path.to_path_buf(), retain_dimensions);
    let file = File::open(path).map_err(|e| e.to_string())?;
    // A file written moments ago can change again within the same timestamp.
    let version = file
        .metadata()
        .ok()
        .and_then(|file| Some((file.len(), file.modified().ok()?)))
        .filter(|(_, modified)| {
            modified
                .elapsed()
                .is_ok_and(|age| age > Duration::from_secs(2))
        });
    if let Some((saved, header)) = parsed
        .lock()
        .map_err(|_| "Model headers unavailable")?
        .get(&key)
    {
        if version == Some(*saved) {
            return Ok(header.clone());
        }
    }
    let header = read_metadata_file(file, path, false, retain_dimensions)?;
    if let Some(version) = version {
        parsed
            .lock()
            .map_err(|_| "Model headers unavailable")?
            .insert(key, (version, header.clone()));
    }
    Ok(header)
}

pub(crate) fn read_metadata_as(
    path: &Path,
    published_name: Option<&str>,
    retain_dimensions: bool,
) -> Result<Metadata, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    read_metadata_file(
        file,
        published_name.map_or(path, Path::new),
        published_name.is_some(),
        retain_dimensions,
    )
}

pub(crate) fn read_metadata_file(
    file: File,
    logical_path: &Path,
    remote: bool,
    retain_dimensions: bool,
) -> Result<Metadata, String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut f = HeaderReader {
        file: BufReader::new(file),
        size,
        position: 0,
        items: 0,
    };
    if bytes::<4>(&mut f)? != *b"GGUF" {
        return Err("File has no GGUF header".into());
    }
    let version = u32le(&mut f)?;
    if !(2..=3).contains(&version) {
        return Err(format!("Unsupported GGUF version {version}"));
    }
    let tensors = u64le(&mut f)?;
    if tensors > 100_000 {
        return Err("GGUF tensor count exceeds the scan budget".into());
    }
    let n = u64le(&mut f)?;
    if n > 100_000 {
        return Err("GGUF metadata count is too large".into());
    }
    f.add_items(n)?;
    let mut kv = HashMap::new();
    let mut per_layer = false;
    let mut recurrent = false;
    let mut vocab = None;
    for _ in 0..n {
        let key = string(&mut f)?;
        let kind = u32le(&mut f)?;
        let wanted = matches!(
            key.as_str(),
            "general.name"
                | "general.architecture"
                | "general.type"
                | "adapter.type"
                | "dflash.block_size"
                | "dflash.has_confidence_head"
                | "general.file_type"
                | "general.alignment"
                | "split.count"
                | "split.no"
                | "tokenizer.ggml.model"
                | "tokenizer.ggml.bos_token_id"
                | "tokenizer.ggml.eos_token_id"
                | "tokenizer.ggml.add_bos_token"
                | "tokenizer.ggml.add_eos_token"
                | "general.parameter_count"
                | "general.sampling.temp"
                | "general.sampling.top_p"
                | "general.sampling.top_k"
                | "general.sampling.min_p"
                | "general.sampling.penalty_repeat"
                | "tokenizer.chat_template"
        ) || (matches!(key.as_str(), "clip.has_vision_encoder" | "clip.has_audio_encoder") && kind == 7)
            || (key == "clip.projector_type" && kind == 8) || [
            ".context_length",
            ".block_count",
            ".embedding_length",
            ".embedding_length_out",
            ".target_hidden_size",
            ".target_layers",
            ".attention.head_count",
            ".attention.head_count_kv",
            ".attention.key_length",
            ".attention.value_length",
            ".attention.sliding_window",
            ".attention.sliding_window_pattern",
            ".attention.key_length_swa",
            ".attention.value_length_swa",
            ".attention.kv_lora_rank",
            ".attention.key_length_mla",
            ".attention.value_length_mla",
            ".attention.shared_kv_layers",
            ".feed_forward_length",
            ".vocab_size",
            ".rope.dimension_count",
            ".attention.recurrent_layers",
            ".full_attention_interval",
            ".nextn_predict_layers",
            ".ssm.conv_kernel",
            ".ssm.inner_size",
            ".ssm.state_size",
            ".ssm.group_count",
            ".shortconv.l_cache",
            ".attention.causal",
            ".decision.block_count",
            ".wkv.head_size",
            ".token_shift_count",
            ".attention.indexer.key_length",
            ".attention.indexer.kpool",
            ".attention.indexer.types",
            ".attention.kv_source_map",
            ".attention.kv_source_layers",
            ".attention.indexer.source_layers",
            ".attention.compress_ratios",
            ".kda.head_dim",
            ".ple.layers",
            ".ple.conv_kernel",
            ".ple.ngram_size",
            ".hyper_connection.count",
        ]
        .iter()
        .any(|suffix| key.ends_with(suffix));
        per_layer |=
            kind == 9 && key.contains(".attention.") && !key.ends_with(".recurrent_layers");
        recurrent |= key.contains(".ssm.") || key.contains(".recurrent.");
        if key == "tokenizer.ggml.tokens" {
            vocab = read_vocab(&mut f, kind)?;
            continue;
        }
        if let Some(v) = value(&mut f, kind, 0, wanted)? {
            if wanted && (key != "general.architecture" || (kind == 8 && !v.is_empty())) {
                kv.insert(key, v);
            }
        }
    }
    let architecture = kv.get("general.architecture").cloned();
    let memory_architecture = architecture
        .clone()
        .or_else(|| architecture_from_namespace(&kv));
    // The download catalog also recognizes legacy diffusion files by tensor
    // layout. Ordinary models and secondary shards do not need a second index.
    let retain_dimensions = retain_dimensions
        || (remote
            && architecture
                .as_deref()
                .is_none_or(|name| runtime_architecture(name).is_none())
            && kv.get("split.no").is_none_or(|value| value == "0"));
    // Tensor descriptors contain names, dimensions, scalar types and offsets;
    // this never seeks into or allocates any tensor's weight data. Requiring a
    // complete index also lets remote header inspection request the next range
    // instead of making a role/compatibility guess from a truncated prefix.
    let mut layout = TensorLayout::default();
    let mut footprint = memory::TensorFootprint::new();
    let alignment = kv
        .get("general.alignment")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(32);
    let valid_alignment = alignment > 0 && alignment.is_power_of_two() && alignment <= 1_048_576;
    let mut tensor_span_error =
        (!valid_alignment).then(|| "The GGUF tensor alignment is invalid".to_string());
    let mut expected_offset = Some(0u64);
    let mut largest_end = 0u64;
    let mut tensor_names = HashSet::new();
    let mut tensor_dimensions = HashMap::new();
    let mut compatibility_error = None;
    f.add_items(tensors)?;
    for _ in 0..tensors {
        let name = string(&mut f)?;
        if !tensor_names.insert(name.clone()) && tensor_span_error.is_none() {
            tensor_span_error = Some("The GGUF header contains duplicate tensor names".into());
        }
        let dimensions = u32le(&mut f)?;
        if dimensions > 4 {
            return Err("Invalid GGUF tensor dimension count".into());
        }
        let mut shape = Vec::with_capacity(dimensions as usize);
        for _ in 0..dimensions {
            let dimension = u64le(&mut f)?;
            shape.push(dimension);
        }
        let kind = u32le(&mut f)?;
        let offset = u64le(&mut f)?;
        if let Some(error) = memory::tensor_shape_error(&shape, kind) {
            tensor_span_error.get_or_insert_with(|| error.to_string());
        }
        if expected_offset.is_some_and(|expected| offset != expected) && tensor_span_error.is_none()
        {
            tensor_span_error = Some(
                "The GGUF tensor data offsets are inconsistent with the tensor sizes and alignment"
                    .into(),
            );
        }
        if let Some(size) = memory::encoded_tensor_bytes(&shape, kind) {
            if let Some(end) = offset.checked_add(size) {
                largest_end = largest_end.max(end);
                expected_offset = if valid_alignment {
                    end.checked_add(alignment - 1)
                        .map(|value| value / alignment * alignment)
                } else {
                    None
                };
                if expected_offset.is_none() && tensor_span_error.is_none() {
                    tensor_span_error =
                        Some("The GGUF tensor data size overflows its supported range".into());
                }
            } else {
                tensor_span_error =
                    Some("The GGUF tensor data size overflows its supported range".into());
                expected_offset = None;
            }
        } else {
            expected_offset = None;
        }
        if compatibility_error.is_none() {
            compatibility_error = tensor_quantization_error(kind);
        }
        layout.observe(&name);
        footprint.observe(&name, &shape, kind);
        if retain_dimensions {
            let mut dimensions = [1; 4];
            for (dimension, actual) in dimensions.iter_mut().zip(shape) {
                *dimension = actual;
            }
            tensor_dimensions.insert(name, dimensions);
        }
    }
    let architecture_value = |suffix: &str| {
        memory_architecture
            .as_ref()
            .and_then(|a| kv.get(&format!("{a}.{suffix}")))
    };
    let architecture_number = |suffix: &str| {
        architecture_value(suffix).and_then(|value| value.parse::<u64>().ok())
    };
    let architecture_bool = |suffix: &str| {
        architecture_value(suffix).and_then(|value| value.parse::<bool>().ok())
    };
    let architecture_array = |suffix: &str| {
        architecture_value(suffix)
            .and_then(|value| serde_json::from_str::<Vec<u64>>(value).ok())
    };
    let architecture_mask = |suffix: &str| {
        architecture_value(suffix)
            .and_then(|value| {
                let values = serde_json::from_str::<Vec<serde_json::Value>>(value).ok()?;
                values
                    .into_iter()
                    .map(|value| match value {
                        serde_json::Value::Bool(value) => Some(value),
                        serde_json::Value::Number(value) => match value.as_u64() {
                            Some(0) => Some(false),
                            Some(1) => Some(true),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect::<Option<Vec<bool>>>()
            })
    };
    let layer_bytes = architecture_number("block_count")
        .filter(|count| *count <= 100_000)
        .map(|count| {
            (0..count)
                .map(|index| footprint.layers.get(&index).copied().unwrap_or(0))
                .collect()
        });
    let layer_max_bytes = architecture_number("block_count")
        .filter(|count| *count <= 100_000)
        .map(|count| {
            (0..count)
                .map(|index| footprint.layer_max.get(&index).copied().unwrap_or(0))
                .collect()
        });
    let weights_known = footprint.complete
        && (tensors > 0
            || kv
                .get("split.count")
                .and_then(|value| value.parse::<u64>().ok())
                .is_some_and(|count| count > 1));
    let required_file_bytes = if weights_known && tensors > 0 && valid_alignment {
        f.position
            .checked_add(alignment - 1)
            .map(|value| value / alignment * alignment)
            .and_then(|start| start.checked_add(largest_end))
    } else {
        None
    };
    if weights_known && tensors > 0 && valid_alignment && required_file_bytes.is_none() {
        tensor_span_error = Some("The GGUF tensor data size overflows its supported range".into());
    }
    // The runtime parses --ctx-size as a signed 32-bit integer. Do not publish
    // zero or an unusable metadata value as a client's supported token budget.
    let memory_context_length = architecture_number("context_length")
        .filter(|value| *value > 0 && *value <= i32::MAX as u64);
    let memory_metadata = MemoryMetadata {
        architecture: memory_architecture.clone(),
        block_count: architecture_number("block_count"),
        embedding_length: architecture_number("embedding_length"),
        attention_head_count: architecture_number("attention.head_count"),
        attention_head_count_kv: architecture_number("attention.head_count_kv"),
        attention_key_length: architecture_number("attention.key_length"),
        attention_value_length: architecture_number("attention.value_length"),
        context_length: memory_context_length,
        sliding_window: architecture_number("attention.sliding_window"),
        recurrent_layers: architecture_mask("attention.recurrent_layers"),
        full_attention_interval: architecture_number("full_attention_interval"),
        nextn_predict_layers: architecture_number("nextn_predict_layers"),
        ssm_conv_kernel: architecture_number("ssm.conv_kernel"),
        ssm_inner_size: architecture_number("ssm.inner_size"),
        ssm_state_size: architecture_number("ssm.state_size"),
        ssm_group_count: architecture_number("ssm.group_count"),
        short_conv_cache: architecture_number("shortconv.l_cache"),
        causal_attention: architecture_bool("attention.causal"),
        decision_block_count: architecture_number("decision.block_count"),
        wkv_head_size: architecture_number("wkv.head_size"),
        token_shift_count: architecture_number("token_shift_count"),
        attention_indexer_key_length: architecture_number("attention.indexer.key_length"),
        attention_indexer_pool_size: architecture_number("attention.indexer.kpool"),
        attention_indexer_type: architecture_number("attention.indexer.types")
            .or_else(|| architecture_bool("attention.indexer.types").map(u64::from)),
        attention_indexer_types: architecture_mask("attention.indexer.types")
            .map(|values| values.into_iter().map(u64::from).collect()),
        attention_kv_source_map: architecture_array("attention.kv_source_map"),
        attention_kv_source_layers: architecture_array("attention.kv_source_layers"),
        attention_indexer_source_layers: architecture_array("attention.indexer.source_layers"),
        attention_compression_ratios: architecture_array("attention.compress_ratios"),
        attention_compression_ratio: architecture_number("attention.compress_ratios"),
        kda_head_dimension: architecture_number("kda.head_dim"),
        ple_layers: architecture_array("ple.layers"),
        ple_conv_kernel: architecture_number("ple.conv_kernel"),
        ple_ngram_size: architecture_number("ple.ngram_size"),
        hyper_connection_count: architecture_number("hyper_connection.count"),
        has_recurrent_state: recurrent,
        has_per_layer_attention: per_layer,
        tensor_data_bytes: weights_known.then_some(footprint.total),
        tensor_layer_bytes: if weights_known { layer_bytes } else { None },
        tensor_layer_max_bytes: if weights_known { layer_max_bytes } else { None },
        tensor_layer_footprints: if weights_known {
            footprint
                .layers
                .iter()
                .map(|(index, bytes)| TensorLayerFootprint {
                    index: *index,
                    bytes: *bytes,
                    max_tensor_bytes: footprint.layer_max.get(index).copied().unwrap_or(0),
                })
                .collect()
        } else {
            Vec::new()
        },
        tensor_input_bytes: weights_known.then_some(footprint.input),
        tensor_input_embedding_bytes: weights_known.then_some(footprint.input_embedding),
        tensor_output_bytes: weights_known.then_some(footprint.output),
        tensor_output_projection_bytes: weights_known.then_some(footprint.output_projection),
        tensor_output_max_bytes: weights_known.then_some(footprint.output_max),
        tensor_other_bytes: weights_known.then_some(footprint.other),
        largest_tensor_bytes: weights_known.then_some(footprint.largest),
        output_embedding_tied: weights_known
            .then_some(!footprint.has_output && footprint.input_embedding > 0),
        tensor_footprint_complete: weights_known,
        has_mtp_projection: layout.has_mtp_projection,
        has_native_mtp_projection: architecture_number("block_count")
            .zip(architecture_number("nextn_predict_layers"))
            .and_then(|(blocks, nextn)| blocks.checked_sub(nextn))
            .is_some_and(|layer| layout.mtp_projection_layers.contains(&layer)),
        dspark_markov_w1: layout.dspark_markov_w1,
        dspark_markov_w2: layout.dspark_markov_w2,
        attention_head_counts: architecture_array("attention.head_count"),
        attention_head_counts_kv: architecture_array("attention.head_count_kv"),
        attention_key_lengths: architecture_array("attention.key_length"),
        attention_value_lengths: architecture_array("attention.value_length"),
        sliding_window_pattern: architecture_mask("attention.sliding_window_pattern"),
        sliding_window_interval: architecture_number("attention.sliding_window_pattern"),
        attention_key_length_swa: architecture_number("attention.key_length_swa"),
        attention_value_length_swa: architecture_number("attention.value_length_swa"),
        attention_kv_lora_rank: architecture_number("attention.kv_lora_rank"),
        rope_dimension_count: architecture_number("rope.dimension_count"),
        attention_key_length_mla: architecture_number("attention.key_length_mla"),
        attention_value_length_mla: architecture_number("attention.value_length_mla"),
        attention_shared_kv_layers: architecture_number("attention.shared_kv_layers"),
        feed_forward_length: architecture_number("feed_forward_length"),
        feed_forward_lengths: architecture_array("feed_forward_length"),
        vocab_size: architecture_number("vocab_size")
            .or_else(|| vocab.as_ref().map(|v| v.token_count)),
    };
    let number = |key: &str, low: f64, high: f64| {
        kv.get(key)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= low && *v <= high)
    };
    let mut model_defaults = ModelDefaults {
        temperature: number("general.sampling.temp", 0.0, 10.0),
        top_p: number("general.sampling.top_p", 0.0, 1.0),
        top_k: kv
            .get("general.sampling.top_k")
            .and_then(|v| v.parse::<u32>().ok())
            .map(u64::from),
        min_p: number("general.sampling.min_p", 0.0, 1.0),
        repeat_penalty: number("general.sampling.penalty_repeat", 0.0, 10.0),
        ..ModelDefaults::default()
    };
    if model_defaults.temperature.is_some()
        || model_defaults.top_p.is_some()
        || model_defaults.top_k.is_some()
        || model_defaults.min_p.is_some()
        || model_defaults.repeat_penalty.is_some()
    {
        model_defaults.source = "gguf".into();
    }
    let mut capabilities = kv
        .get("tokenizer.chat_template")
        .map(|template| crate::template::capabilities(template))
        .unwrap_or_default();
    capabilities.image_input = kv
        .get("clip.has_vision_encoder")
        .and_then(|value| value.parse().ok());
    let file_type = kv.get("general.file_type").and_then(|v| v.parse().ok());
    // GGUF file_type and GGML tensor type are different enumerations. In
    // particular file_type=32 is BF16 and file_type=36/37 are valid TQ formats.
    if compatibility_error.is_none() && tensors == 0 {
        compatibility_error = match file_type {
            Some(33) => Some(removed_quantization("Q4_0_4_4", "Q4_0")),
            Some(34) => Some(removed_quantization("Q4_0_4_8", "Q4_0")),
            Some(35) => Some(removed_quantization("Q4_0_8_8", "Q4_0")),
            _ => None,
        };
    }
    let quantization = file_type
        .and_then(|v| match v {
            0 => Some("F32"),
            1 => Some("F16"),
            2 => Some("Q4_0"),
            3 => Some("Q4_1"),
            7 => Some("Q8_0"),
            8 => Some("Q5_0"),
            9 => Some("Q5_1"),
            10 => Some("Q2_K"),
            11 => Some("Q3_K_S"),
            12 => Some("Q3_K_M"),
            13 => Some("Q3_K_L"),
            14 => Some("Q4_K_S"),
            15 => Some("Q4_K_M"),
            16 => Some("Q5_K_S"),
            17 => Some("Q5_K_M"),
            18 => Some("Q6_K"),
            19 => Some("IQ2_XXS"),
            20 => Some("IQ2_XS"),
            21 => Some("Q2_K_S"),
            22 => Some("IQ3_XS"),
            23 => Some("IQ3_XXS"),
            24 => Some("IQ1_S"),
            25 => Some("IQ4_NL"),
            26 => Some("IQ3_S"),
            27 => Some("IQ3_M"),
            28 => Some("IQ2_S"),
            29 => Some("IQ2_M"),
            30 => Some("IQ4_XS"),
            31 => Some("IQ1_M"),
            32 => Some("BF16"),
            33 => Some("Q4_0_4_4"),
            34 => Some("Q4_0_4_8"),
            35 => Some("Q4_0_8_8"),
            36 => Some("TQ1_0"),
            37 => Some("TQ2_0"),
            38 => Some("MXFP4_MOE"),
            39 => Some("NVFP4"),
            40 => Some("Q1_0"),
            41 => Some("Q2_0"),
            _ => None,
        })
        .map(str::to_string);
    let (role, role_source) = model_role(&kv, &layout, logical_path);
    let integer = |key: &str| kv.get(key).and_then(|v| v.parse().ok());
    let boolean = |key: &str| kv.get(key).and_then(|v| v.parse().ok());
    let draft_metadata = DraftMetadata {
        embedding_length_out: architecture_number("embedding_length_out"),
        target_embedding_length: architecture_number("target_hidden_size"),
        target_layers: architecture
            .as_ref()
            .and_then(|a| kv.get(&format!("{a}.target_layers")))
            .and_then(|v| serde_json::from_str(v).ok()),
        dspark_block_size: integer("dflash.block_size"),
        dspark_has_confidence_head: boolean("dflash.has_confidence_head") == Some(true),
        tokenizer_model: kv.get("tokenizer.ggml.model").cloned(),
        bos_token_id: integer("tokenizer.ggml.bos_token_id"),
        eos_token_id: integer("tokenizer.ggml.eos_token_id"),
        add_bos_token: boolean("tokenizer.ggml.add_bos_token"),
        add_eos_token: boolean("tokenizer.ggml.add_eos_token"),
        vocab,
    };
    let mut metadata = Metadata {
        header_bytes: f.position,
        name: kv.get("general.name").cloned(),
        context_length: architecture.as_ref().and(memory_context_length),
        parameter_count: kv
            .get("general.parameter_count")
            .and_then(|v| v.parse().ok()),
        architecture,
        file_type,
        quantization,
        role,
        role_source,
        tensor_count: tensors,
        tensor_info_complete: true,
        split_index: kv.get("split.no").and_then(|v| v.parse().ok()),
        split_count: kv.get("split.count").and_then(|v| v.parse().ok()),
        required_file_bytes,
        tensor_span_error,
        compatibility_error,
        draft_metadata,
        adapter_type: kv.get("adapter.type").cloned(),
        tensor_dimensions,
        model_defaults,
        capabilities,
        memory_metadata,
    };
    if metadata.split_count.is_none_or(|count| count <= 1)
        && !crate::library::is_split_gguf(&logical_path.to_string_lossy())
    {
        metadata.set_draft_method();
        metadata.set_embedded_mtp_capability();
    }
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn gemma4_vocabulary_fits_when_fixed_width_arrays_are_skipped() {
        let array = |kind: u32, count: u64, width: usize| {
            let mut bytes = kind.to_le_bytes().to_vec();
            bytes.extend(count.to_le_bytes());
            bytes.resize(bytes.len() + count as usize * width, 0);
            bytes
        };
        let path = fixture(vec![
            ("general.architecture", 8, text("gemma4-assistant")),
            ("tokenizer.ggml.tokens", 9, array(8, 262_144, 8)),
            ("tokenizer.ggml.token_type", 9, array(5, 262_144, 4)),
            ("tokenizer.ggml.scores", 9, array(6, 262_144, 4)),
            ("tokenizer.ggml.merges", 9, array(8, 514_906, 8)),
        ]);
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.draft_metadata.vocab.unwrap().token_count, 262_144);
        assert_eq!(metadata.capabilities.draft_method.as_deref(), Some("draft-mtp"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn embedded_mtp_requires_both_trunk_and_native_nextn_weights() {
        for (tensors, expected) in [
            (&[("blk.0.attn_q.weight", 2), ("blk.2.nextn.eh_proj.weight", 2)][..], Some(true)),
            (&[("blk.0.attn_q.weight", 2)][..], None),
            (&[("blk.2.nextn.eh_proj.weight", 2)][..], None),
        ] {
            let path = tensor_fixture(vec![
                ("general.architecture", 8, text("qwen35")),
                ("qwen35.block_count", 4, 3u32.to_le_bytes().to_vec()),
                ("qwen35.nextn_predict_layers", 4, 1u32.to_le_bytes().to_vec()),
            ], tensors);
            let metadata = read(&path).unwrap();
            assert_eq!(metadata.capabilities.embedded_mtp, expected);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn dspark_requires_both_markov_tensors_and_cannot_be_loaded_as_dflash() {
        let layers = {
            let mut value = 5u32.to_le_bytes().to_vec();
            value.extend(2u64.to_le_bytes());
            value.extend(0i32.to_le_bytes());
            value.extend(1i32.to_le_bytes());
            value
        };
        let entries = vec![
            ("general.architecture", 8, text("dflash")),
            ("dflash.block_size", 4, 7u32.to_le_bytes().to_vec()),
            ("dflash.target_layers", 9, layers),
        ];
        let path = tensor_fixture(entries.clone(), &[("markov_w1.weight", 2), ("markov_w2.weight", 2)]);
        let draft = read(&path).unwrap();
        let primary = Metadata::default();
        assert_eq!(draft.capabilities.draft_method.as_deref(), Some("draft-dspark"));
        assert!(validate_draft_compatibility(&primary, &draft, "draft-dspark").is_ok());
        assert!(validate_draft_compatibility(&primary, &draft, "draft-dflash").is_err());
        std::fs::remove_file(path).unwrap();
        let path = tensor_fixture(entries, &[("markov_w1.weight", 2)]);
        assert!(read(&path).unwrap().compatibility_error.unwrap().contains("incomplete Markov"));
        std::fs::remove_file(path).unwrap();
    }

    fn fixture(entries: Vec<(&str, u32, Vec<u8>)>) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("h-studio-metadata-{}", uuid::Uuid::new_v4()));
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend((entries.len() as u64).to_le_bytes());
        for (key, kind, value) in entries {
            bytes.extend((key.len() as u64).to_le_bytes());
            bytes.extend(key.as_bytes());
            bytes.extend(kind.to_le_bytes());
            bytes.extend(value);
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
    fn text(value: &str) -> Vec<u8> {
        let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
        bytes.extend(value.as_bytes());
        bytes
    }
    fn tensor_fixture(
        entries: Vec<(&str, u32, Vec<u8>)>,
        tensors: &[(&str, u32)],
    ) -> std::path::PathBuf {
        let path = fixture(entries);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[8..16].copy_from_slice(&(tensors.len() as u64).to_le_bytes());
        for (name, kind) in tensors {
            bytes.extend(text(name));
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(32u64.to_le_bytes());
            bytes.extend(kind.to_le_bytes());
            bytes.extend(0u64.to_le_bytes());
        }
        // No tensor payload: header inspection must never require loading it.
        std::fs::write(&path, bytes).unwrap();
        path
    }
    fn qwen_entries() -> Vec<(&'static str, u32, Vec<u8>)> {
        vec![
            ("general.type", 8, text("model")),
            ("general.architecture", 8, text("qwen35")),
            ("qwen35.block_count", 4, 65u32.to_le_bytes().to_vec()),
            (
                "qwen35.nextn_predict_layers",
                4,
                1u32.to_le_bytes().to_vec(),
            ),
        ]
    }
    #[test]
    fn hyperparameter_namespace_identifies_an_architecture_without_claiming_runtime_support() {
        let metadata = vec![
            ("qwen35.block_count", 4, 32u32.to_le_bytes().to_vec()),
            ("qwen35.context_length", 4, 32768u32.to_le_bytes().to_vec()),
            ("qwen35.embedding_length", 4, 4096u32.to_le_bytes().to_vec()),
        ];
        let path = fixture(metadata.clone());
        let result = read(&path).unwrap();
        assert_eq!(result.architecture, None);
        assert_eq!(result.context_length, None);
        assert_eq!(result.memory_metadata.architecture.as_deref(), Some("qwen35"));
        assert_eq!(result.memory_metadata.context_length, Some(32768));
        std::fs::remove_file(path).unwrap();

        let path = fixture(metadata.into_iter().chain([
            ("llama.block_count", 4, 32u32.to_le_bytes().to_vec()),
            ("llama.context_length", 4, 32768u32.to_le_bytes().to_vec()),
            ("llama.embedding_length", 4, 4096u32.to_le_bytes().to_vec()),
        ]).collect());
        assert_eq!(read(&path).unwrap().memory_metadata.architecture, None);
        std::fs::remove_file(path).unwrap();
        assert!(runtime_loads_architecture("qwen35"));
        assert!(!runtime_loads_architecture("gptj"));
        assert!(!runtime_loads_architecture("audiocpp"));
    }

    #[test]
    fn remote_roles_can_use_real_filenames_and_projector_metadata() {
        let path = fixture(vec![]);
        assert_eq!(read(&path).unwrap().role, ModelRole::Unknown);
        let remote = read_metadata_as(&path, Some("vision/mmproj-f16.gguf"), false).unwrap();
        assert_eq!(remote.role, ModelRole::Projector);
        assert_eq!(remote.role_source, "filename");
        std::fs::remove_file(path).unwrap();

        let path = fixture(vec![
            ("clip.projector_type", 8, text("mlp")),
            ("clip.has_vision_encoder", 7, vec![1]),
        ]);
        let projector = read(&path).unwrap();
        assert_eq!(projector.role, ModelRole::Projector);
        assert_eq!(projector.role_source, "gguf.projectorMetadata");
        assert_eq!(projector.memory_metadata.architecture.as_deref(), Some("clip"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn renamed_qwen_mtp_head_is_distinguished_from_embedded_mtp_by_tensors() {
        let head = tensor_fixture(
            qwen_entries(),
            &[("token_embd.weight", 2), ("blk.64.nextn.eh_proj.weight", 2)],
        );
        let metadata = read(&head).unwrap();
        assert_eq!(metadata.role, ModelRole::Draft);
        assert_eq!(metadata.role_source, "gguf.tensorLayout");
        assert_eq!(metadata.tensor_count, 2);
        assert!(metadata.tensor_info_complete);
        let complete = tensor_fixture(
            qwen_entries(),
            &[
                ("blk.0.attn_q.weight", 2),
                ("blk.64.nextn.eh_proj.weight", 2),
            ],
        );
        assert_eq!(read(&complete).unwrap().role, ModelRole::Primary);
        // Merely declaring MTP support, or a high layer number, is insufficient.
        let ambiguous = tensor_fixture(qwen_entries(), &[("blk.64.attn_q.weight", 2)]);
        assert_eq!(read(&ambiguous).unwrap().role, ModelRole::Primary);
        for p in [head, complete, ambiguous] {
            std::fs::remove_file(p).unwrap();
        }
    }
    #[test]
    fn one_shard_is_not_misclassified_as_a_standalone_mtp_head() {
        let mut entries = qwen_entries();
        entries.push(("split.count", 2, 2u16.to_le_bytes().to_vec()));
        let path = tensor_fixture(entries, &[("blk.64.nextn.eh_proj.weight", 2)]);
        assert_eq!(read(&path).unwrap().role, ModelRole::Primary);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn dedicated_architectures_and_explicit_types_work_without_filename_hints() {
        for (key, value, role) in [
            ("general.architecture", "clip", ModelRole::Projector),
            ("general.architecture", "gemma4-assistant", ModelRole::Draft),
            ("general.architecture", "dflash", ModelRole::Draft),
            ("general.architecture", "eagle3", ModelRole::Draft),
            ("general.type", "mmproj", ModelRole::Projector),
            ("general.type", "adapter", ModelRole::Adapter),
            ("general.type", "mtp", ModelRole::Draft),
        ] {
            let path = fixture(vec![(key, 8, text(value))]);
            assert_eq!(read(&path).unwrap().role, role);
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn explicit_embeddings_are_distinct_from_auxiliaries_and_ordinary_decoders() {
        for arch in [
            "bert",
            "modern-bert",
            "nomic-bert",
            "nomic-bert-moe",
            "neo-bert",
            "jina-bert-v2",
            "jina-bert-v3",
            "eurobert",
            "gemma-embedding",
            "gemma-embedding2",
        ] {
            let path = tensor_fixture(
                vec![("general.architecture", 8, text(arch))],
                &[("blk.0.ffn_down.weight", 2)],
            );
            let metadata = read(&path).unwrap();
            assert_eq!(metadata.role, ModelRole::Embedding);
            assert!(!metadata.role.is_auxiliary());
            assert!(metadata.compatibility_error.is_none());
            std::fs::remove_file(path).unwrap();
        }
        let path = fixture(vec![("general.type", 8, text("embedding"))]);
        assert_eq!(read(&path).unwrap().role, ModelRole::Embedding);
        std::fs::remove_file(path).unwrap();
        let path = tensor_fixture(
            vec![
                ("general.architecture", 8, text("qwen3")),
                ("general.name", 8, text("My Qwen3 Embedding Experiment")),
            ],
            &[("blk.0.ffn_down.weight", 2)],
        );
        assert_eq!(read(&path).unwrap().role, ModelRole::Primary);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_complete_small_model_can_be_both_a_primary_and_an_ordinary_draft() {
        let original = tensor_fixture(
            vec![("general.architecture", 8, text("llama"))],
            &[("blk.0.attn_q.weight", 2)],
        );
        let root =
            std::env::temp_dir().join(format!("h-studio-draft-name-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for name in [
            "draft-instruct.gguf",
            "mtp-complete.gguf",
            "drafter-complete.gguf",
        ] {
            let path = root.join(name);
            std::fs::copy(&original, &path).unwrap();
            assert_eq!(read(&path).unwrap().role, ModelRole::Primary);
        }
        assert_eq!(filename_role("mtp-Qwen3.8-27B-Q4_0.gguf"), ModelRole::Draft);
        assert_eq!(
            filename_role("a-small-draft-instruct.gguf"),
            ModelRole::Unknown
        );
        std::fs::remove_file(original).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn removed_tensor_quantizations_are_detected_in_renamed_files() {
        for (kind, expected) in [
            (31, "Q4_0_4_4"),
            (32, "Q4_0_4_8"),
            (33, "Q4_0_8_8"),
            (36, "IQ4_NL_4_4"),
            (37, "IQ4_NL_4_8"),
            (38, "IQ4_NL_8_8"),
        ] {
            let path = tensor_fixture(vec![], &[("blk.0.ffn_down.weight", kind)]);
            assert!(read(&path)
                .unwrap()
                .compatibility_error
                .unwrap()
                .contains(expected));
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn file_type_and_tensor_type_numbering_are_not_confused() {
        // file_type32=BF16,36/37=TQ; tensor types30=BF16,34/35=TQ.
        for (file_type, tensor_type, label) in
            [(32u32, 30, "BF16"), (36, 34, "TQ1_0"), (37, 35, "TQ2_0")]
        {
            let path = tensor_fixture(
                vec![("general.file_type", 4, file_type.to_le_bytes().to_vec())],
                &[("blk.0.ffn_down.weight", tensor_type)],
            );
            let metadata = read(&path).unwrap();
            assert!(metadata.compatibility_error.is_none());
            assert_eq!(metadata.quantization.as_deref(), Some(label));
            std::fs::remove_file(path).unwrap();
        }
        for kind in [33u32, 34, 35] {
            let path = fixture(vec![("general.file_type", 4, kind.to_le_bytes().to_vec())]);
            assert!(read(&path).unwrap().compatibility_error.is_some());
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn truncated_tensor_directory_needs_more_header_bytes() {
        let path = tensor_fixture(vec![], &[("blk.0.ffn_down.weight", 2)]);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.truncate(bytes.len() - 1);
        std::fs::write(&path, bytes).unwrap();
        assert!(read(&path)
            .unwrap_err()
            .contains("failed to fill whole buffer"));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn header_footprint_uses_tensor_shapes_and_local_span_validation_is_separate() {
        let path = tensor_fixture(
            vec![
                ("general.architecture", 8, text("llama")),
                ("llama.block_count", 4, 1u32.to_le_bytes().to_vec()),
            ],
            &[("blk.0.ffn_down.weight", 2)],
        );
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.memory_metadata.tensor_data_bytes, Some(18));
        assert_eq!(metadata.memory_metadata.tensor_layer_bytes, Some(vec![18]));
        assert_eq!(metadata.memory_metadata.largest_tensor_bytes, Some(18));
        assert!(metadata.memory_metadata.tensor_footprint_complete);
        let required = metadata.required_file_bytes.unwrap();
        assert!(metadata.validate_weight_span(required).is_ok());
        assert!(metadata
            .validate_weight_span(required - 1)
            .unwrap_err()
            .contains("truncated"));
        assert!(metadata
            .validate_weight_span(std::fs::metadata(&path).unwrap().len())
            .is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn descriptor_aliases_and_invalid_offsets_are_rejected_only_when_validating_payload() {
        let path = tensor_fixture(
            vec![],
            &[("blk.0.ffn_down.weight", 2), ("blk.0.ffn_down.weight", 2)],
        );
        assert!(read(&path)
            .unwrap()
            .validate_weight_span(u64::MAX)
            .unwrap_err()
            .contains("duplicate"));
        std::fs::remove_file(path).unwrap();
        let path = tensor_fixture(
            vec![],
            &[("blk.0.ffn_down.weight", 2), ("blk.1.ffn_down.weight", 2)],
        );
        assert!(read(&path)
            .unwrap()
            .validate_weight_span(u64::MAX)
            .unwrap_err()
            .contains("offsets"));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn invalid_native_tensor_geometry_is_reported_before_loading_payloads() {
        let name = "blk.0.ffn_down.weight";
        for dimension in [u64::MAX, 31] {
            let path = tensor_fixture(vec![], &[(name, 2)]);
            let mut bytes = std::fs::read(&path).unwrap();
            let dimension_offset = 24 + 8 + name.len() + 4;
            bytes[dimension_offset..dimension_offset + 8].copy_from_slice(&dimension.to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
            let metadata = read(&path).unwrap();
            assert!(metadata.validate_weight_span(u64::MAX).is_err());
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn split_tensor_footprints_merge_by_layer_and_not_by_file_size() {
        let path = tensor_fixture(
            vec![
                ("general.architecture", 8, text("llama")),
                ("llama.block_count", 4, 2u32.to_le_bytes().to_vec()),
            ],
            &[("blk.0.ffn_down.weight", 2)],
        );
        let mut metadata = read(&path).unwrap().memory_metadata;
        // Standard gguf-split emits architecture/layer metadata only in shard0.
        let other = tensor_fixture(
            vec![
                ("split.no", 2, 1u16.to_le_bytes().to_vec()),
                ("split.count", 2, 2u16.to_le_bytes().to_vec()),
            ],
            &[("blk.1.ffn_down.weight", 0)],
        );
        metadata.merge_tensor_footprint(&read(&other).unwrap().memory_metadata);
        assert_eq!(metadata.tensor_data_bytes, Some(146));
        assert_eq!(metadata.tensor_layer_bytes, Some(vec![18, 128]));
        assert_eq!(metadata.largest_tensor_bytes, Some(128));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(other).unwrap();
    }
    #[test]
    fn metadata_only_first_split_has_zero_known_weights_and_role_waits_for_all_parts() {
        let mut entries = qwen_entries();
        entries.push(("split.count", 2, 2u16.to_le_bytes().to_vec()));
        entries.push(("split.no", 2, 0u16.to_le_bytes().to_vec()));
        let first = tensor_fixture(entries, &[]);
        let mut metadata = read(&first).unwrap();
        assert_eq!(metadata.memory_metadata.tensor_data_bytes, Some(0));
        let other = tensor_fixture(
            vec![
                ("split.count", 2, 2u16.to_le_bytes().to_vec()),
                ("split.no", 2, 1u16.to_le_bytes().to_vec()),
            ],
            &[("blk.64.nextn.eh_proj.weight", 2)],
        );
        let other_metadata = read(&other).unwrap();
        metadata
            .memory_metadata
            .merge_tensor_footprint(&other_metadata.memory_metadata);
        metadata.finalize_split_role();
        assert_eq!(metadata.role, ModelRole::Draft);
        assert_eq!(metadata.memory_metadata.tensor_data_bytes, Some(18));
        let path = tensor_fixture(vec![], &[("blk.0.ffn_down.weight", 2)]);
        metadata
            .memory_metadata
            .merge_tensor_footprint(&read(&path).unwrap().memory_metadata);
        metadata.finalize_split_role();
        assert_eq!(metadata.role, ModelRole::Primary);
        for path in [first, other, path] {
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn catalog_removed_format_hints_are_token_bounded_and_ignore_parent_folders() {
        assert!(removed_quantization_error("SmolLM2-Q4_0_8_8.gguf").is_some());
        assert!(removed_quantization_error("model-IQ4_NL_4_8.gguf").is_some());
        assert!(removed_quantization_error("model-Q4_0.gguf").is_none());
        assert!(removed_quantization_error("model-Q4_0_8_80.gguf").is_none());
        assert!(removed_quantization_error("repo-Q4_0_8_8/model-Q4_0.gguf").is_none());
    }
    fn tokenizer_entries(tokens: &[&str]) -> Vec<(&'static str, u32, Vec<u8>)> {
        let mut array = 8u32.to_le_bytes().to_vec();
        array.extend((tokens.len() as u64).to_le_bytes());
        for token in tokens {
            array.extend(text(token));
        }
        vec![
            ("tokenizer.ggml.tokens", 9, array),
            ("tokenizer.ggml.model", 8, text("gpt2")),
        ]
    }
    #[test]
    fn draft_vocab_fingerprints_allow_extra_tokens_and_reject_mismatched_assignments() {
        let base = ["0", "1", "2", "3", "4", "hello", "world"];
        let main = tensor_fixture(tokenizer_entries(&base), &[]);
        let metadata = read(&main).unwrap();
        let extended = tensor_fixture(
            tokenizer_entries(&["0", "1", "2", "3", "4", "hello", "world", "extra"]),
            &[],
        );
        let compatible = read(&extended).unwrap();
        assert!(validate_draft_compatibility(&metadata, &compatible, "draft-simple").is_ok());
        let changed = tensor_fixture(
            tokenizer_entries(&["0", "1", "2", "3", "4", "different", "world"]),
            &[],
        );
        assert!(
            validate_draft_compatibility(&metadata, &read(&changed).unwrap(), "draft-simple")
                .unwrap_err()
                .contains("different text")
        );
        let serialized = serde_json::to_string(&metadata.draft_metadata).unwrap();
        assert!(!serialized.contains("hello"));
        // EAGLE3 intentionally supports a reduced vocabulary via a token map.
        let mut eagle = read(&changed).unwrap();
        eagle.architecture = Some("eagle3".into());
        eagle.role = ModelRole::Draft;
        eagle.draft_metadata.target_layers = Some(vec![0, 1, 2]);
        assert!(validate_draft_compatibility(&metadata, &eagle, "draft-eagle3").is_ok());
        for p in [main, extended, changed] {
            std::fs::remove_file(p).unwrap();
        }
    }
    #[test]
    fn dedicated_draft_mode_and_known_mtp_dimensions_are_validated() {
        let mut main = Metadata {
            architecture: Some("qwen35".into()),
            ..Default::default()
        };
        main.memory_metadata.embedding_length = Some(4096);
        let mut draft = Metadata {
            architecture: Some("qwen35".into()),
            role: ModelRole::Draft,
            role_source: "gguf.tensorLayout".into(),
            ..Default::default()
        };
        draft.memory_metadata.embedding_length = Some(4096);
        draft.memory_metadata.nextn_predict_layers = Some(1);
        assert!(validate_draft_compatibility(&main, &draft, "draft-mtp").is_ok());
        assert!(validate_draft_compatibility(&main, &draft, "draft-simple")
            .unwrap_err()
            .contains("draft-mtp"));
        draft.memory_metadata.embedding_length = Some(2048);
        assert!(validate_draft_compatibility(&main, &draft, "draft-mtp")
            .unwrap_err()
            .contains("hidden width"));
        draft.memory_metadata.embedding_length = Some(4096);
        main.architecture = Some("llama".into());
        assert!(validate_draft_compatibility(&main, &draft, "draft-mtp")
            .unwrap_err()
            .contains("qwen35 primary"));
        let unknown = Metadata::default();
        assert!(validate_draft_compatibility(&unknown, &unknown, "draft-mtp").is_ok());
    }
    #[test]
    fn draft_special_token_flags_only_reject_known_mismatches() {
        let mut main = Metadata::default();
        let mut draft = Metadata::default();
        main.draft_metadata.add_bos_token = Some(true);
        main.draft_metadata.bos_token_id = Some(1);
        assert!(validate_draft_compatibility(&main, &draft, "draft-simple").is_ok());
        draft.draft_metadata.add_bos_token = Some(true);
        draft.draft_metadata.bos_token_id = Some(2);
        assert!(validate_draft_compatibility(&main, &draft, "draft-simple")
            .unwrap_err()
            .contains("BOS"));
    }
    #[test]
    fn reads_signed_target_layers_written_by_the_gguf_converter() {
        // GGUFWriter.add_target_layers infers INT32 for Python integer arrays.
        for item in [4u32, 5] {
            let mut layers = item.to_le_bytes().to_vec();
            layers.extend(2u64.to_le_bytes());
            layers.extend(0i32.to_le_bytes());
            layers.extend(7i32.to_le_bytes());
            let path = fixture(vec![
                ("general.architecture", 8, text("dflash")),
                ("dflash.target_layers", 9, layers),
            ]);
            let metadata = read(&path).unwrap();
            assert_eq!(metadata.draft_metadata.target_layers, Some(vec![0, 7]));
            assert!(
                serde_json::to_value(&metadata)
                    .unwrap()
                    .get("draftMetadata")
                    .is_none(),
                "Pairing fingerprints must not enlarge public metadata"
            );
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn target_layer_validation_preserves_eagle_final_layer_and_rejects_dflash_out_of_range() {
        let mut main = Metadata::default();
        main.memory_metadata.block_count = Some(32);
        let mut draft = Metadata {
            architecture: Some("eagle3".into()),
            role: ModelRole::Draft,
            ..Default::default()
        };
        draft.draft_metadata.target_layers = Some(vec![0, 16, 32]);
        assert!(validate_draft_compatibility(&main, &draft, "draft-eagle3").is_ok());
        draft.draft_metadata.target_layers = Some(vec![0, 16, 33]);
        assert!(validate_draft_compatibility(&main, &draft, "draft-eagle3")
            .unwrap_err()
            .contains("outside"));
        draft.architecture = Some("dflash".into());
        draft.draft_metadata.target_layers = Some(vec![0, 32]);
        assert!(validate_draft_compatibility(&main, &draft, "draft-dflash")
            .unwrap_err()
            .contains("outside"));
        draft.draft_metadata.target_layers = Some(vec![0, 31]);
        assert!(validate_draft_compatibility(&main, &draft, "draft-dflash").is_ok());
        main.memory_metadata.embedding_length = Some(4096);
        draft.memory_metadata.embedding_length = Some(2048);
        assert!(validate_draft_compatibility(&main, &draft, "draft-dflash")
            .unwrap_err()
            .contains("hidden width"));
        draft.memory_metadata.embedding_length = Some(4096);
        assert!(validate_draft_compatibility(&main, &draft, "draft-dflash").is_ok());
    }
    #[test]
    #[ignore = "requires bounded real base/head GGUF header fixtures; no inference or weight data is needed"]
    fn real_qwen_mtp_and_primary_headers_have_distinct_roles() {
        let head = std::env::var("H_STUDIO_MTP_HEAD_HEADER").unwrap();
        let primary = std::env::var("H_STUDIO_MTP_PRIMARY_HEADER").unwrap();
        let head = read(Path::new(&head)).unwrap();
        let primary = read(Path::new(&primary)).unwrap();
        assert_eq!(head.role, ModelRole::Draft);
        assert_eq!(primary.role, ModelRole::Primary);
        assert!(head.tensor_count < primary.tensor_count);
        assert!(validate_draft_compatibility(&primary, &head, "draft-mtp").is_ok());
    }
    #[test]
    #[ignore = "requires an explicitly selected real primary/draft pair; only bounded GGUF headers are read"]
    fn real_speculative_pair_generates_a_preset_without_loading_weights() {
        let primary_path = std::env::var("H_STUDIO_PAIR_PRIMARY").unwrap();
        let draft_path = std::env::var("H_STUDIO_PAIR_DRAFT").unwrap();
        let method = std::env::var("H_STUDIO_PAIR_METHOD").unwrap();
        let primary = read(Path::new(&primary_path)).unwrap();
        let draft = read(Path::new(&draft_path)).unwrap();
        assert_eq!(primary.role, ModelRole::Primary);
        assert_eq!(draft.role, ModelRole::Draft);
        validate_draft_compatibility(&primary, &draft, &method).unwrap();
        let settings = crate::settings::Settings {
            model_profiles: vec![crate::settings::ModelProfile {
                id: "pair-fixture".into(),
                api_alias: "pair-fixture".into(),
                model_path: primary_path,
                draft: Some(crate::settings::DraftProfile {
                    model_path: draft_path,
                    spec_type: method.clone(),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let preset = crate::library::generate_preset(&settings).unwrap();
        assert!(preset.contains(&format!("spec-type = {method}")));
    }
    #[test]
    fn reads_hybrid_boolean_layer_mask_and_state_dimensions() {
        let mut mask = 7u32.to_le_bytes().to_vec();
        mask.extend(4u64.to_le_bytes());
        mask.extend([1, 1, 1, 0]);
        let path = fixture(vec![
            ("general.architecture", 8, text("qwen35")),
            ("qwen35.attention.recurrent_layers", 9, mask),
            ("qwen35.ssm.state_size", 4, 128u32.to_le_bytes().to_vec()),
            (
                "qwen35.nextn_predict_layers",
                4,
                1u32.to_le_bytes().to_vec(),
            ),
        ]);
        let m = read(&path).unwrap().memory_metadata;
        assert_eq!(m.recurrent_layers, Some(vec![true, true, true, false]));
        assert_eq!(m.ssm_state_size, Some(128));
        assert_eq!(m.nextn_predict_layers, Some(1));
        assert!(!m.has_per_layer_attention);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn reads_short_convolution_rwkv_and_sparse_attention_metadata() {
        let mut mask = 7u32.to_le_bytes().to_vec();
        mask.extend(3u64.to_le_bytes());
        mask.extend([1, 0, 1]);
        let mut sources = 4u32.to_le_bytes().to_vec();
        sources.extend(2u64.to_le_bytes());
        sources.extend(0u32.to_le_bytes());
        sources.extend(2u32.to_le_bytes());
        let path = fixture(vec![
            ("general.architecture", 8, text("glm5-next")),
            (
                "glm5-next.shortconv.l_cache",
                4,
                3u32.to_le_bytes().to_vec(),
            ),
            ("glm5-next.wkv.head_size", 4, 64u32.to_le_bytes().to_vec()),
            (
                "glm5-next.token_shift_count",
                4,
                2u32.to_le_bytes().to_vec(),
            ),
            ("glm5-next.kda.head_dim", 4, 128u32.to_le_bytes().to_vec()),
            (
                "glm5-next.attention.indexer.key_length",
                4,
                128u32.to_le_bytes().to_vec(),
            ),
            (
                "glm5-next.attention.indexer.kpool",
                4,
                4u32.to_le_bytes().to_vec(),
            ),
            ("glm5-next.attention.indexer.types", 9, mask),
            ("glm5-next.attention.indexer.source_layers", 9, sources),
            ("glm5-next.attention.causal", 7, vec![0]),
        ]);
        let memory = read(&path).unwrap().memory_metadata;
        assert_eq!(memory.short_conv_cache, Some(3));
        assert_eq!(memory.wkv_head_size, Some(64));
        assert_eq!(memory.token_shift_count, Some(2));
        assert_eq!(memory.kda_head_dimension, Some(128));
        assert_eq!(memory.attention_indexer_key_length, Some(128));
        assert_eq!(memory.attention_indexer_pool_size, Some(4));
        assert_eq!(memory.attention_indexer_types, Some(vec![1, 0, 1]));
        assert_eq!(memory.attention_indexer_source_layers, Some(vec![0, 2]));
        assert_eq!(memory.causal_attention, Some(false));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn reads_native_integer_swa_masks_and_split_coordinates() {
        let mut pattern = 4u32.to_le_bytes().to_vec();
        pattern.extend(4u64.to_le_bytes());
        for value in [1u32, 0, 1, 0] {
            pattern.extend(value.to_le_bytes());
        }
        let path = fixture(vec![
            ("general.architecture", 8, text("gemma4")),
            ("gemma4.attention.sliding_window_pattern", 9, pattern),
            ("split.no", 2, 1u16.to_le_bytes().to_vec()),
            ("split.count", 2, 3u16.to_le_bytes().to_vec()),
        ]);
        let metadata = read(&path).unwrap();
        assert_eq!(
            metadata.memory_metadata.sliding_window_pattern,
            Some(vec![true, false, true, false])
        );
        assert_eq!(metadata.split_index, Some(1));
        assert_eq!(metadata.split_count, Some(3));
        assert!(metadata.memory_metadata.has_per_layer_attention);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "requires a user-supplied bounded real Qwen3.8 GGUF header prefix"]
    fn actual_qwen_header_has_effort_domain_and_hybrid_metadata() {
        let path = std::env::var("H_STUDIO_METADATA_FIXTURE").unwrap();
        let m = read(Path::new(&path)).unwrap();
        assert_eq!(
            m.capabilities.reasoning_effort_levels,
            Some(vec!["low".into(), "medium".into(), "xhigh".into()])
        );
        assert_eq!(
            m.capabilities.reasoning_effort_default.as_deref(),
            Some("xhigh")
        );
        assert_eq!(m.capabilities.tool_calls, Some(true));
        assert_eq!(
            m.memory_metadata
                .recurrent_layers
                .as_ref()
                .unwrap()
                .iter()
                .filter(|v| **v)
                .count(),
            48
        );
        assert_eq!(m.memory_metadata.ssm_state_size, Some(128));
        assert!(!m.memory_metadata.has_per_layer_attention);
        println!("{}", serde_json::to_string(&m).unwrap());
    }
    #[test]
    fn invalid_declared_context_remains_unknown() {
        for context in [0u64, i32::MAX as u64 + 1, u64::MAX] {
            let path = fixture(vec![
                ("general.architecture", 8, text("llama")),
                ("llama.context_length", 10, context.to_le_bytes().to_vec()),
            ]);
            let metadata = read(&path).unwrap();
            assert_eq!(metadata.context_length, None);
            assert_eq!(metadata.memory_metadata.context_length, None);
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn metadata_defaults_and_capabilities_come_from_the_file() {
        let path = fixture(vec![
            ("general.architecture", 8, text("llama")),
            ("llama.context_length", 4, 131072u32.to_le_bytes().to_vec()),
            ("llama.block_count", 4, 32u32.to_le_bytes().to_vec()),
            ("llama.embedding_length", 4, 4096u32.to_le_bytes().to_vec()),
            (
                "llama.attention.head_count",
                4,
                32u32.to_le_bytes().to_vec(),
            ),
            (
                "llama.attention.head_count_kv",
                4,
                8u32.to_le_bytes().to_vec(),
            ),
            ("general.sampling.temp", 6, 0.65f32.to_le_bytes().to_vec()),
            ("general.sampling.top_p", 12, 0.92f64.to_le_bytes().to_vec()),
            ("general.sampling.top_k", 4, 30u32.to_le_bytes().to_vec()),
            (
                "general.sampling.penalty_repeat",
                6,
                1.05f32.to_le_bytes().to_vec(),
            ),
            (
                "tokenizer.chat_template",
                8,
                text("{% if enable_thinking %}<think>{{ reasoning_effort }}{% endif %}"),
            ),
        ]);
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.context_length, Some(131072));
        assert_eq!(metadata.model_defaults.source, "gguf");
        assert!((metadata.model_defaults.temperature.unwrap() - 0.65).abs() < 0.00001);
        assert_eq!(metadata.model_defaults.top_p, Some(0.92));
        assert_eq!(metadata.model_defaults.top_k, Some(30));
        assert_eq!(metadata.capabilities.reasoning, Some(true));
        assert_eq!(metadata.capabilities.thinking_toggle, Some(true));
        assert_eq!(metadata.capabilities.reasoning_effort, Some(true));
        assert_eq!(metadata.memory_metadata.block_count, Some(32));
        assert_eq!(metadata.memory_metadata.attention_head_count_kv, Some(8));
        assert_eq!(metadata.memory_metadata.tensor_data_bytes, None);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn absent_defaults_remain_unknown_and_complex_attention_is_marked() {
        let path = fixture(vec![]);
        let metadata = read(&path).unwrap();
        assert_eq!(metadata.model_defaults.source, "unavailable");
        assert_eq!(metadata.model_defaults.temperature, None);
        assert_eq!(metadata.context_length, None);
        assert_eq!(metadata.capabilities.reasoning, None);
        std::fs::remove_file(path).unwrap();
        let mut array = 4u32.to_le_bytes().to_vec();
        array.extend(2u64.to_le_bytes());
        array.extend([0u8; 8]);
        let path = fixture(vec![
            ("hybrid.attention.head_count_kv", 9, array),
            ("hybrid.ssm.state_size", 4, 128u32.to_le_bytes().to_vec()),
            ("general.sampling.temp", 6, f32::NAN.to_le_bytes().to_vec()),
        ]);
        let metadata = read(&path).unwrap();
        assert!(metadata.memory_metadata.has_per_layer_attention);
        assert!(metadata.memory_metadata.has_recurrent_state);
        assert_eq!(metadata.model_defaults.temperature, None);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_parsed_header_is_reused_until_its_file_changes() {
        let path = fixture(vec![("general.architecture", 8, text("llama"))]);
        let architecture = |age| {
            let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(age);
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            read(&path).unwrap().architecture.unwrap()
        };
        assert_eq!(architecture(1_000), "llama");
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, [&bytes[..bytes.len() - 5], b"gemma"].concat()).unwrap();
        assert_eq!(
            architecture(1_000),
            "llama",
            "an unchanged size and time must not be parsed again"
        );
        assert_eq!(architecture(1_001), "gemma");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn rejects_corrupted_header_without_allocating_unbounded_memory() {
        let path = std::env::temp_dir().join(format!("h-studio-gguf-{}", std::process::id()));
        let mut f = File::create(&path).unwrap();
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        f.write_all(&1u64.to_le_bytes()).unwrap();
        f.write_all(&u64::MAX.to_le_bytes()).unwrap();
        drop(f);
        assert!(read(&path).unwrap_err().contains("too large"));
        std::fs::remove_file(path).unwrap();
    }
}
