use crate::state::SharedState;
use base64::Engine as _;
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::marian;
use flate2::read::ZlibDecoder;
use reqwest::Client;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use tokenizers::{DecodeOptions, EncodeOptions, Tokenizer};
use tokio::sync::{mpsc, watch};

const GLOSSARY_ZLIB: &[u8] = include_bytes!("../assets/rpg_glossary.json.zlib");
const MAX_DECODE_TOKENS: usize = 64;
type Cache = HashMap<String, String>;

#[derive(Deserialize)]
struct Glossary {
    exact: HashMap<String, String>,
    prefixes: HashMap<String, String>,
    suffixes: HashMap<String, String>,
}

fn glossary() -> &'static Glossary {
    static DATA: OnceLock<Glossary> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut decoder = ZlibDecoder::new(GLOSSARY_ZLIB);
        let mut bytes = Vec::new();
        decoder
            .read_to_end(&mut bytes)
            .expect("bundled RPG glossary is valid zlib");
        serde_json::from_slice(&bytes).expect("bundled RPG glossary is valid JSON")
    })
}

/// Layer 1: Instant zero-download translation using the embedded RPG Maker glossary.
pub fn glossary_lookup(text: &str) -> Option<String> {
    let key = text.trim();
    if key.is_empty() {
        return None;
    }
    let g = glossary();
    if let Some(hit) = g.exact.get(key) {
        return Some(hit.clone());
    }
    // Peel prefix and one or more suffixes (e.g., "ボス撃破フラグ" -> "Boss Defeated Flag").
    let mut prefix_out = "";
    let mut rest = key;
    for (p, en) in &g.prefixes {
        if let Some(stripped) = rest.strip_prefix(p.as_str())
            && !stripped.is_empty()
            && p.len() > prefix_out.len()
        {
            if let Some(root) = g.exact.get(stripped) {
                return Some(format!("{en}{root}").trim().to_owned());
            }
            prefix_out = en.as_str();
            rest = stripped;
            break;
        }
    }
    let mut suffixes_out: Vec<&str> = Vec::new();
    while suffixes_out.len() < 3 {
        let mut matched = false;
        for (s, en) in &g.suffixes {
            if let Some(stripped) = rest.strip_suffix(s.as_str())
                && !stripped.is_empty()
            {
                suffixes_out.push(en.as_str());
                rest = stripped;
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
        if let Some(root) = g.exact.get(rest) {
            suffixes_out.reverse();
            return Some(
                format!("{prefix_out}{root}{}", suffixes_out.join(""))
                    .trim()
                    .to_owned(),
            );
        }
    }
    if (!prefix_out.is_empty() || !suffixes_out.is_empty())
        && let Some(root) = g.exact.get(rest)
    {
        suffixes_out.reverse();
        return Some(
            format!("{prefix_out}{root}{}", suffixes_out.join(""))
                .trim()
                .to_owned(),
        );
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Ja,
    Zh,
    Ko,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Self::Ja => "ja-en",
            Self::Zh => "zh-en",
            Self::Ko => "ko-en",
        }
    }

    fn model_files(self) -> [(&'static str, &'static str); 3] {
        // The original PyTorch files use pre-ZIP serialization unsupported by
        // Candle. Pin Hugging Face's SFconvertbot conversions in the same repos.
        match self {
            Self::Ja => [
                (
                    "config.json",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-ja-en/resolve/main/config.json",
                ),
                (
                    "tokenizer.json",
                    "https://huggingface.co/Xenova/opus-mt-ja-en/resolve/main/tokenizer.json",
                ),
                (
                    "model.safetensors",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-ja-en/resolve/7e57f9dd9714983703666445b3f74c5639e0744a/model.safetensors",
                ),
            ],
            Self::Zh => [
                (
                    "config.json",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-zh-en/resolve/main/config.json",
                ),
                (
                    "tokenizer.json",
                    "https://huggingface.co/Xenova/opus-mt-zh-en/resolve/main/tokenizer.json",
                ),
                (
                    "model.safetensors",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-zh-en/resolve/badebd2bdd4cdfde141a969df82a0f2c4e3b1dfe/model.safetensors",
                ),
            ],
            Self::Ko => [
                (
                    "config.json",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-ko-en/resolve/main/config.json",
                ),
                (
                    "tokenizer.json",
                    "https://huggingface.co/Xenova/opus-mt-ko-en/resolve/main/tokenizer.json",
                ),
                (
                    "model.safetensors",
                    "https://huggingface.co/Helsinki-NLP/opus-mt-ko-en/resolve/b2486aed0b0835a96c667aaff186dc11210d3e63/model.safetensors",
                ),
            ],
        }
    }
}

/// Deterministic script detection for CJK game labels.
pub fn detect_lang(text: &str) -> Option<Lang> {
    let mut has_kana = false;
    let mut has_hangul = false;
    let mut has_han = false;
    for ch in text.chars() {
        match ch as u32 {
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => has_kana = true,
            0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => has_hangul = true,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => has_han = true,
            _ => {}
        }
    }
    if has_kana {
        Some(Lang::Ja)
    } else if has_hangul {
        Some(Lang::Ko)
    } else if has_han {
        Some(Lang::Zh)
    } else {
        None
    }
}

enum Update {
    Pairs(Cache),
    Status { text: String, progress: Option<f32> },
}

pub struct Translator {
    pub enabled: bool,
    pub status: String,
    pub progress: Option<f32>,
    cache: Cache,
    names: watch::Sender<Vec<String>>,
    updates: mpsc::UnboundedReceiver<Update>,
    next_scan: Option<Instant>,
}

impl Translator {
    pub fn new() -> Self {
        let (names, rx) = watch::channel(Vec::new());
        let (tx, updates) = mpsc::unbounded_channel();
        thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .and_then(|rt| {
                    #[cfg(target_os = "android")]
                    let base = crate::APP_DATA
                        .get()
                        .ok_or_else(|| io::Error::other("No app directory."))?;
                    #[cfg(not(target_os = "android"))]
                    let base = dirs::config_dir()
                        .ok_or_else(|| io::Error::other("No config directory."))?
                        .join("UniversalCheats");
                    let cache_file = base.join("translation_cache.json");
                    let models_dir = base.join("models");
                    rt.block_on(worker(rx, &tx, &cache_file, &models_dir))
                });
            if let Err(e) = result {
                let _ = tx.send(Update::Status {
                    text: format!("Offline translation error: {e}"),
                    progress: None,
                });
            }
        });
        Self {
            enabled: false,
            status: String::new(),
            progress: None,
            cache: Cache::new(),
            names,
            updates,
            next_scan: None,
        }
    }

    pub fn update(&mut self, live: Option<&SharedState>) {
        while let Ok(update) = self.updates.try_recv() {
            match update {
                Update::Pairs(pairs) => self.cache.extend(pairs),
                Update::Status { text, progress } => {
                    self.status = text;
                    self.progress = progress;
                }
            }
        }
        let Some(state) = live.filter(|_| self.enabled) else {
            if self.next_scan.take().is_some() {
                self.names.send_replace(Vec::new());
            }
            return;
        };
        let now = Instant::now();
        if self.next_scan.is_some_and(|t| t > now) {
            return;
        }
        self.next_scan = Some(now + Duration::from_secs(1));
        if let Ok(game) = state.try_lock() {
            if !game
                .labels()
                .eq(self.names.borrow().iter().map(String::as_str))
            {
                self.names
                    .send_replace(game.labels().map(str::to_owned).collect());
            }
        } else {
            self.next_scan = Some(now);
        }
    }

    pub fn english(&self, label: &str) -> Option<&str> {
        let key = label.trim();
        self.cache
            .get(key)
            .map(String::as_str)
            .filter(|s| *s != key)
    }

    pub fn display_with_original(&self, original: &str) -> String {
        if self.enabled
            && let Some(en) = self.english(original)
        {
            format!("{en} ({original})")
        } else {
            original.to_owned()
        }
    }
}

fn load(file: &Path) -> io::Result<Cache> {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Cache::new()),
        Err(e) => Err(e),
    }
}

fn save(file: &Path, cache: &Cache) -> io::Result<()> {
    let dir = file
        .parent()
        .ok_or_else(|| io::Error::other("Missing config directory."))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, cache)?;
    tmp.as_file().sync_all()?;
    tmp.persist(file)?;
    Ok(())
}

/// Pure-Rust in-process MarianMT model loaded via `candle`.
struct MarianEngine {
    cfg: marian::Config,
    tokenizer: Tokenizer,
    model: marian::MTModel,
}

fn valid_charsmap(encoded: &str) -> bool {
    let Ok(bytes) = tokenizers::BASE64.decode(encoded) else {
        return false;
    };
    // SentencePiece prefixes its trie with a little-endian byte count. Check
    // it before the parser allocates from the declared size.
    let Some((header, body)) = bytes.split_first_chunk::<4>() else {
        return false;
    };
    let size = u32::from_le_bytes(*header) as usize;
    size > 0
        && size.is_multiple_of(4)
        && size <= body.len()
        && tokenizers::normalizers::PrecompiledNormalizer::from_charsmap(&bytes).is_ok()
}

fn repair_normalizer(node: &mut serde_json::Value) -> bool {
    // Xenova's Marian exports have a null SentencePiece map. NFKC is an
    // approximation for those nodes; keep real maps and sibling steps intact.
    if node["type"] == "Precompiled"
        && !node["precompiled_charsmap"]
            .as_str()
            .is_some_and(valid_charsmap)
    {
        *node = serde_json::json!({"type": "NFKC"});
        return true;
    }
    let mut changed = false;
    if let Some(children) = node.get_mut("normalizers").and_then(|v| v.as_array_mut()) {
        for child in children {
            changed |= repair_normalizer(child);
        }
    }
    changed
}

fn parse_tokenizer(bytes: &[u8]) -> io::Result<(Tokenizer, Option<Vec<u8>>)> {
    let mut root: serde_json::Value = serde_json::from_slice(bytes)?;
    let repaired = root.get_mut("normalizer").is_some_and(repair_normalizer);
    let upgraded = if root["version"] == "1.0" || repaired {
        // The converter also migrates WhitespaceSplit + Metaspace, the EOS
        // template and legacy decoder flags. It doesn't repair empty maps.
        tokenizers::canonicalize_value(&mut root)
            .map_err(|e| io::Error::other(format!("Tokenizer upgrade failed: {e}")))?;
        Some(serde_json::to_vec(&root)?)
    } else {
        None
    };
    let tokenizer = tokenizers::from_bytes(upgraded.as_deref().unwrap_or(bytes))
        .map_err(|e| io::Error::other(format!("Tokenizer load failed: {e}")))?;
    Ok((tokenizer, upgraded))
}

fn load_tokenizer(path: &Path) -> io::Result<Tokenizer> {
    let bytes = fs::read(path)?;
    let (tokenizer, upgraded) = parse_tokenizer(&bytes).inspect_err(|error| {
        eprintln!("Invalid tokenizer {}: {error}", path.display());
        if let Err(e) = fs::remove_file(path) {
            eprintln!("Cannot remove broken tokenizer {}: {e}", path.display());
        }
    })?;
    // Only replace the cache after the full pipeline has loaded successfully.
    if let Some(upgraded) = upgraded {
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(&upgraded)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
    }
    Ok(tokenizer)
}

impl MarianEngine {
    fn load(model_dir: &Path) -> io::Result<Self> {
        let cfg_bytes = fs::read(model_dir.join("config.json"))?;
        let cfg: marian::Config = serde_json::from_slice(&cfg_bytes).map_err(io::Error::other)?;
        let tokenizer = load_tokenizer(&model_dir.join("tokenizer.json"))?;
        let vb = VarBuilder::from_buffered_safetensors(
            fs::read(model_dir.join("model.safetensors"))?,
            DType::F32,
            &Device::Cpu,
        )
        .map_err(|e| io::Error::other(format!("Model weights load failed: {e}")))?;
        let model = marian::MTModel::new(&cfg, vb)
            .map_err(|e| io::Error::other(format!("MarianMT init failed: {e}")))?;
        Ok(Self {
            cfg,
            tokenizer,
            model,
        })
    }

    fn translate(&mut self, text: &str) -> io::Result<String> {
        let encodings = self
            .tokenizer
            .encode(text, &EncodeOptions::default())
            .wait()
            .map_err(|e| io::Error::other(format!("Tokenize failed: {e}")))?;
        let Some(encoding) = encodings.first() else {
            return Ok(String::new());
        };
        let ids: Vec<u32> = encoding.ids().to_vec();
        if ids.is_empty() {
            return Ok(String::new());
        }
        self.model.reset_kv_cache();
        let dev = &Device::Cpu;
        let input = Tensor::new(ids.as_slice(), dev)
            .and_then(|t| t.unsqueeze(0))
            .map_err(io::Error::other)?;
        let enc_out = self
            .model
            .encoder()
            .forward(&input, 0)
            .map_err(io::Error::other)?;

        let mut tokens = vec![self.cfg.decoder_start_token_id];
        let mut generated = Vec::new();
        for index in 0..MAX_DECODE_TOKENS {
            let context_size = if index >= 1 { 1 } else { tokens.len() };
            let start = tokens.len().saturating_sub(context_size);
            let dec_in = Tensor::new(&tokens[start..], dev)
                .and_then(|t| t.unsqueeze(0))
                .map_err(io::Error::other)?;
            let logits = self
                .model
                .decode(&dec_in, &enc_out, index)
                .map_err(io::Error::other)?;
            let logits = logits
                .squeeze(0)
                .and_then(|l| {
                    let last = l.dim(0)? - 1;
                    l.i(last)
                })
                .map_err(io::Error::other)?;
            let next_id = logits
                .argmax(0)
                .and_then(|t| t.to_scalar::<u32>())
                .map_err(io::Error::other)?;
            if next_id == self.cfg.eos_token_id || next_id == self.cfg.forced_eos_token_id {
                break;
            }
            tokens.push(next_id);
            generated.push(next_id);
        }
        let decoded = self
            .tokenizer
            .decode(&generated, &DecodeOptions::default())
            .map_err(|e| io::Error::other(format!("Decode failed: {e}")))?;
        Ok(decoded.trim().to_owned())
    }
}

async fn ensure_model(
    client: &Client,
    models_dir: &Path,
    lang: Lang,
    tx: &mpsc::UnboundedSender<Update>,
) -> io::Result<PathBuf> {
    let dir = models_dir.join(lang.code());
    fs::create_dir_all(&dir)?;
    let files = lang.model_files();
    for (filename, url) in files {
        let dest = dir.join(filename);
        if dest.is_file() && dest.metadata().is_ok_and(|m| m.len() > 0) {
            continue;
        }
        let _ = tx.send(Update::Status {
            text: format!("Downloading {} model ({filename})…", lang.code()),
            progress: Some(0.0),
        });
        let mut resp = client
            .get(url)
            .send()
            .await
            .map_err(io::Error::other)?
            .error_for_status()
            .map_err(io::Error::other)?;
        let total = resp.content_length();
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        let mut downloaded: u64 = 0;
        let mut last_report = Instant::now();
        while let Some(chunk) = resp.chunk().await.map_err(io::Error::other)? {
            tmp.write_all(&chunk)?;
            downloaded += chunk.len() as u64;
            if last_report.elapsed() >= Duration::from_millis(120) {
                let pct = total.map(|t| (downloaded as f32 / t.max(1) as f32).clamp(0.0, 1.0));
                let mb = downloaded as f32 / (1024. * 1024.);
                let label = match total {
                    Some(t) => format!(
                        "Downloading {} model… {:.0}% ({mb:.1} / {:.1} MB)",
                        lang.code(),
                        pct.unwrap_or(0.) * 100.,
                        t as f32 / (1024. * 1024.)
                    ),
                    None => format!("Downloading {} model… {mb:.1} MB", lang.code()),
                };
                let _ = tx.send(Update::Status {
                    text: label,
                    progress: pct,
                });
                last_report = Instant::now();
            }
        }
        tmp.as_file().sync_all()?;
        tmp.persist(&dest)?;
    }
    Ok(dir)
}

fn classify_labels(names: &[String], cache: &Cache) -> (Cache, VecDeque<(String, Lang)>) {
    let mut seen = HashSet::new();
    let mut instant = Cache::new();
    let mut neural = VecDeque::new();
    for name in names {
        let key = name.trim();
        if key.is_empty() || cache.contains_key(key) || !seen.insert(key) {
            continue;
        }
        if let Some(hit) = glossary_lookup(key) {
            instant.insert(key.to_owned(), hit);
        } else if let Some(lang) = detect_lang(key) {
            neural.push_back((key.to_owned(), lang));
        }
    }
    (instant, neural)
}

async fn worker(
    mut names: watch::Receiver<Vec<String>>,
    tx: &mpsc::UnboundedSender<Update>,
    cache_file: &Path,
    models_dir: &Path,
) -> io::Result<()> {
    let mut cache = load(cache_file)?;
    let _ = tx.send(Update::Pairs(cache.clone()));
    let client = Client::builder()
        .user_agent(concat!("UniversalCheats/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(io::Error::other)?;
    let mut engines: HashMap<Lang, MarianEngine> = HashMap::new();
    let mut queue: VecDeque<(String, Lang)> = VecDeque::new();
    let mut total_queued: usize = 0;

    loop {
        if let Some((text, lang)) = queue.pop_front() {
            // Check for new label lists between translations so we never stall.
            if names.has_changed().unwrap_or(false) {
                let labels = names.borrow_and_update().clone();
                let (instant, next_neural) = classify_labels(&labels, &cache);
                if !instant.is_empty() {
                    cache.extend(instant.clone());
                    let _ = save(cache_file, &cache);
                    let _ = tx.send(Update::Pairs(instant));
                }
                queue = next_neural;
                total_queued = queue.len();
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = engines.entry(lang) {
                match ensure_model(&client, models_dir, lang, tx).await {
                    Ok(dir) => {
                        let _ = tx.send(Update::Status {
                            text: format!("Loading {} model…", lang.code()),
                            progress: None,
                        });
                        match MarianEngine::load(&dir) {
                            Ok(engine) => {
                                entry.insert(engine);
                            }
                            Err(e) => {
                                let _ = tx.send(Update::Status {
                                    text: format!("Model load error ({}): {e}", lang.code()),
                                    progress: None,
                                });
                                queue.retain(|(_, l)| *l != lang);
                                continue;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Update::Status {
                            text: format!(
                                "Offline glossary active · {} download failed: {e}",
                                lang.code()
                            ),
                            progress: None,
                        });
                        queue.retain(|(_, l)| *l != lang);
                        continue;
                    }
                }
            }
            let engine = engines.get_mut(&lang).unwrap();
            let done = total_queued.saturating_sub(queue.len() + 1);
            let pct = (total_queued > 0).then_some(done as f32 / total_queued as f32);
            let _ = tx.send(Update::Status {
                text: format!("Translating ({})… {} left", lang.code(), queue.len() + 1),
                progress: pct,
            });
            if let Ok(translated) = engine.translate(&text)
                && !translated.is_empty()
            {
                let mut pairs = Cache::with_capacity(1);
                pairs.insert(text, translated);
                cache.extend(pairs.clone());
                let _ = save(cache_file, &cache);
                let _ = tx.send(Update::Pairs(pairs));
            }
            if queue.is_empty() {
                let _ = tx.send(Update::Status {
                    text: "Offline translation ready".into(),
                    progress: None,
                });
            }
            continue;
        }

        if names.changed().await.is_err() {
            return Ok(());
        }
        let labels = names.borrow_and_update().clone();
        let (instant, next_neural) = classify_labels(&labels, &cache);
        if !instant.is_empty() {
            cache.extend(instant.clone());
            let _ = save(cache_file, &cache);
            let _ = tx.send(Update::Pairs(instant));
        }
        queue = next_neural;
        total_queued = queue.len();
        if queue.is_empty() {
            let _ = tx.send(Update::Status {
                text: if labels.is_empty() {
                    String::new()
                } else {
                    "Offline translation ready".into()
                },
                progress: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glossary_exact_and_compound_terms() {
        assert_eq!(glossary_lookup("薬草").as_deref(), Some("Herb"));
        assert_eq!(glossary_lookup("炎の剣").as_deref(), Some("Fire Sword"));
        assert_eq!(
            glossary_lookup("ボス撃破フラグ").as_deref(),
            Some("Boss Defeated Flag")
        );
        assert_eq!(glossary_lookup("药草").as_deref(), Some("Herb"));
        assert_eq!(glossary_lookup("藥草").as_deref(), Some("Herb"));
        assert_eq!(glossary_lookup("포션").as_deref(), Some("Potion"));
        assert!(glossary_lookup("Unknown Custom Label").is_none());
    }

    #[test]
    fn script_detection() {
        assert_eq!(detect_lang("ポーション"), Some(Lang::Ja));
        assert_eq!(detect_lang("炎の剣"), Some(Lang::Ja));
        assert_eq!(detect_lang("恢复药水"), Some(Lang::Zh));
        assert_eq!(detect_lang("포션"), Some(Lang::Ko));
        assert_eq!(detect_lang("Iron Sword"), None);
    }

    #[test]
    fn offline_cache_and_classification() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config/translation_cache.json");
        let mut cache = load(&file).unwrap();
        cache.insert("薬草".into(), "Herb".into());
        save(&file, &cache).unwrap();
        let loaded = load(&file).unwrap();
        assert_eq!(loaded["薬草"], "Herb");

        let names = [
            "薬草",
            "炎の剣",
            "とても長い未知の日本語アイテム",
            "とても長い未知の日本語アイテム",
            "포션",
            "Iron Sword",
            "   ",
        ]
        .map(str::to_owned);
        let (instant, neural) = classify_labels(&names, &loaded);
        assert_eq!(instant["炎の剣"], "Fire Sword");
        assert_eq!(instant["포션"], "Potion");
        assert!(!instant.contains_key("薬草")); // already cached
        assert_eq!(neural.len(), 1);
        assert_eq!(neural[0].1, Lang::Ja);
    }

    fn legacy_tokenizer() -> serde_json::Value {
        serde_json::json!({
            "version": "1.0",
            "truncation": null,
            "padding": null,
            "added_tokens": [
                {
                    "id": 0,
                    "content": "</s>",
                    "single_word": false,
                    "lstrip": false,
                    "rstrip": false,
                    "normalized": false,
                    "special": true
                }
            ],
            "normalizer": null,
            "pre_tokenizer": { "type": "WhitespaceSplit" },
            "post_processor": null,
            "decoder": null,
            "model": {
                "type": "Unigram",
                "unk_id": 1,
                "vocab": [
                    ["</s>", 0.0],
                    ["<unk>", 0.0],
                    ["hello", -1.0]
                ]
            }
        })
    }

    #[test]
    fn upgrades_legacy_v1_tokenizer_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokenizer.json");
        let legacy = legacy_tokenizer();
        fs::write(&path, serde_json::to_string(&legacy).unwrap()).unwrap();
        let tok = load_tokenizer(&path).expect("v1.0 tokenizer.json should load cleanly");
        assert!(tok.get_vocab_size(true) >= 3);
        let rewritten: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(rewritten["version"], "2.0");
    }

    #[test]
    fn upgrades_missing_precompiled_charsmap_in_nested_sequences() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokenizer.json");
        let mut legacy = legacy_tokenizer();
        legacy["normalizer"] = json!({"type":"Sequence", "normalizers":[
            {"type":"Precompiled"},
            {"type":"Sequence", "normalizers":[
                {"type":"Precompiled","precompiled_charsmap":null},
                {"type":"Precompiled","precompiled_charsmap":""},
                {"type":"Precompiled","precompiled_charsmap":"invalid!"},
                {"type":"Lowercase"}
            ]}
        ]});
        fs::write(&path, legacy.to_string()).unwrap();
        load_tokenizer(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let root: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(root["version"], "2.0");
        assert!(!root["normalizer"].to_string().contains("Precompiled"));
        let tok = tokenizers::from_bytes(&bytes).unwrap();
        let encoded = tok
            .encode("ＨＥＬＬＯ", &EncodeOptions::default())
            .wait()
            .unwrap();
        assert_eq!(encoded[0].ids(), &[2]);
    }

    #[test]
    fn repairs_null_marian_normalizer_before_caching() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokenizer.json");
        let mut root = legacy_tokenizer();
        for version in ["1.0", "2.0"] {
            root["normalizer"] =
                serde_json::json!({"type":"Precompiled","precompiled_charsmap":null});
            assert_eq!(root["version"], version);
            fs::write(&path, root.to_string()).unwrap();
            load_tokenizer(&path).unwrap();
            let bytes = fs::read(&path).unwrap();
            root = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(root["normalizer"]["type"], "NFKC");
            tokenizers::from_bytes(&bytes).unwrap();
        }
    }

    #[test]
    fn deletes_unloadable_tokenizer_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokenizer.json");
        for bytes in [
            b"\xff".as_slice(),
            b"{",
            br#"{"version":"2.0","model":{"type":"Invalid"}}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(load_tokenizer(&path).is_err());
            assert!(!path.exists());
        }
    }

    #[test]
    #[ignore = "requires UNIVERSALCHEATS_TEST_MODELS with ja-en, zh-en and ko-en tokenizer fixtures"]
    fn marian_tokenizer_smoke() {
        let root = PathBuf::from(std::env::var_os("UNIVERSALCHEATS_TEST_MODELS").unwrap());
        for (lang, text) in [
            ("zh-en", "你好世界"),
            ("ja-en", "こんにちは世界"),
            ("ko-en", "안녕하세요 세계"),
        ] {
            let dir = root.join(lang);
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("tokenizer.json");
            fs::copy(dir.join("tokenizer.json"), &path).unwrap();
            load_tokenizer(&path).unwrap();
            let tok = tokenizers::from_bytes(fs::read(&path).unwrap()).unwrap();
            let encoded = tok.encode(text, &EncodeOptions::default()).wait().unwrap();
            let ids = encoded[0].ids();
            assert_eq!(ids.last(), Some(&0));
            let decoded = tok.decode(ids, &DecodeOptions::default()).unwrap();
            eprintln!("{lang}: {ids:?} -> {decoded}");
            assert_eq!(decoded, text);
            if dir.join("model.safetensors").is_file() {
                for file in ["config.json", "model.safetensors"] {
                    fs::copy(dir.join(file), temp.path().join(file)).unwrap();
                }
                let mut engine = MarianEngine::load(temp.path()).unwrap();
                let translation = engine.translate(text).unwrap();
                eprintln!("{lang}: {translation}");
                assert!(!translation.is_empty());
            }
        }
    }
}
