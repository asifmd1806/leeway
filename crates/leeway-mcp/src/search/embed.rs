//! The small model that matches a query with tools by meaning: a Model2Vec static embedding model (by default
//! `minishlab/potion-base-8M`, about 30 MB). A text's vector is the mean of its tokens' rows in one table, so it needs
//! no neural network at run time: a few hundred tool descriptions take milliseconds on any computer.
//!
//! The model is three files in `~/.leeway/models/NAME/`: `config.json`, `tokenizer.json` (a BERT WordPiece
//! tokenizer) and `model.safetensors` (the table). [`download`] fetches them from Hugging Face, pinned to one
//! revision and checked against known SHA-256 sums, on first use. Everything here is plain Rust: no ONNX Runtime and
//! no tokenizer library.

use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The default model, its pinned revision, and each file with its size-independent SHA-256.
pub const DEFAULT_MODEL: &str = "minishlab/potion-base-8M";
const DEFAULT_REVISION: &str = "bf8b056651a2c21b8d2565580b8569da283cab23";
const DEFAULT_SUMS: [(&str, &str); 3] = [
    ("config.json", "2a6ac0e9aaa356a68a5688070db78fc3a464fefe85d2f06a1905ce3718687553"),
    ("tokenizer.json", "e67e803f624fb4d67dea1c730d06e1067e1b14d830e2c2202569e3ef0f70bb50"),
    ("model.safetensors", "f65d0f325faadc1e121c319e2faa41170d3fa07d8c89abd48ca5358d9a223de2"),
];
/// The files a model folder holds.
pub const FILES: [&str; 3] = ["config.json", "tokenizer.json", "model.safetensors"];

/// Where the model named by the `tool_search_model` setting lives, or None when it is `off`. The setting is a
/// Hugging Face repository (`owner/name`, downloaded into `~/.leeway/models/owner--name`) or a folder holding the
/// three files.
pub fn model_dir(setting: &str) -> Option<PathBuf> {
    let s = setting.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") {
        return None;
    }
    let p = Path::new(s);
    if p.is_absolute() || s.starts_with('.') || s.starts_with('~') {
        let p = match s.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
            None => p.to_path_buf(),
        };
        return Some(p);
    }
    Some(leeway_core::config::home().join("models").join(s.replace('/', "--")))
}

/// Whether all three files are in `dir`.
pub fn is_downloaded(dir: &Path) -> bool {
    FILES.iter().all(|f| dir.join(f).is_file())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, bytes);
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetch the model named by `setting` (a Hugging Face repository) into its folder. The default model is pinned to one
/// revision and each file's checksum is checked; another repository is fetched as its `main` is now. Files are
/// written next to their final name and renamed when complete, so a cut-off download leaves nothing half-written.
pub fn download(setting: &str) -> anyhow::Result<PathBuf> {
    let dir = model_dir(setting).ok_or_else(|| anyhow::anyhow!("tool search's model is off"))?;
    if is_downloaded(&dir) {
        return Ok(dir);
    }
    let repo = setting.trim();
    if repo.contains("://") || Path::new(repo).is_absolute() || repo.starts_with('.') || repo.starts_with('~') {
        anyhow::bail!("{} does not hold {}", dir.display(), FILES.join(", "));
    }
    let pinned = repo == DEFAULT_MODEL;
    let rev = if pinned { DEFAULT_REVISION } else { "main" };
    let base = std::env::var("LEEWAY_MODELS_URL").unwrap_or_else(|_| "https://huggingface.co".into());
    std::fs::create_dir_all(&dir)?;
    for f in FILES {
        let target = dir.join(f);
        if target.is_file() {
            continue;
        }
        let url = format!("{}/{repo}/resolve/{rev}/{f}", base.trim_end_matches('/'));
        let agent = leeway_providers::http::agent_for(&url, Some(600), Some(120));
        let resp = agent.get(&url).call().map_err(|e| anyhow::anyhow!("could not download {url}: {e}"))?;
        let mut bytes = Vec::new();
        resp.into_reader().take(512 << 20).read_to_end(&mut bytes)?;
        if pinned {
            let want = DEFAULT_SUMS.iter().find(|(n, _)| *n == f).map(|(_, s)| *s).unwrap_or_default();
            let got = sha256_hex(&bytes);
            if got != want {
                anyhow::bail!("{f} from {url} is not the expected file (SHA-256 {got}, expected {want})");
            }
        }
        let part = dir.join(format!("{f}.part"));
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, &target)?;
    }
    Ok(dir)
}

/// A loaded Model2Vec model.
pub struct Embedder {
    vocab: HashMap<String, u32>,
    unk: Option<u32>,
    prefix: String,
    max_chars: usize,
    lowercase: bool,
    strip_accents: bool,
    chinese: bool,
    /// Row `i` is token `i`'s vector (after `mapping`, when the model has one).
    table: Vec<f32>,
    dim: usize,
    rows: usize,
    /// Per-token weights, when the model has them.
    weights: Option<Vec<f32>>,
    /// Token id to row, when the model has a mapping (vocabulary quantization).
    mapping: Option<Vec<u32>>,
    normalize: bool,
    /// A short name for displays.
    pub name: String,
}

impl Embedder {
    /// Load the model in `dir`.
    pub fn load(dir: &Path) -> anyhow::Result<Embedder> {
        let read_json = |f: &str| -> anyhow::Result<Value> {
            let text =
                std::fs::read_to_string(dir.join(f)).map_err(|e| anyhow::anyhow!("{}: {e}", dir.join(f).display()))?;
            Ok(serde_json::from_str(&text)?)
        };
        let config = read_json("config.json").unwrap_or(Value::Null);
        let tok = read_json("tokenizer.json")?;
        let model = &tok["model"];
        if model["type"].as_str() != Some("WordPiece") {
            anyhow::bail!("only WordPiece tokenizers are supported, not {}", model["type"]);
        }
        let vocab: HashMap<String, u32> = model["vocab"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("tokenizer.json has no vocab"))?
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_u64()? as u32)))
            .collect();
        let unk = model["unk_token"].as_str().and_then(|u| vocab.get(u).copied());
        let norm = &tok["normalizer"];
        let lowercase = norm["lowercase"].as_bool().unwrap_or(true);
        // BertNormalizer: strip_accents null follows lowercase.
        let strip_accents = norm["strip_accents"].as_bool().unwrap_or(lowercase);
        let chinese = norm["handle_chinese_chars"].as_bool().unwrap_or(true);
        let bytes = std::fs::read(dir.join("model.safetensors"))?;
        let tensors = SafeTensors::parse(&bytes)?;
        let (shape, table) = tensors.f32("embeddings")?;
        if shape.len() != 2 {
            anyhow::bail!("embeddings should be a 2-D table, not shape {shape:?}");
        }
        let weights = tensors.f32("weights").ok().map(|(_, w)| w);
        let mapping = tensors.ints("mapping").ok();
        Ok(Embedder {
            vocab,
            unk,
            prefix: model["continuing_subword_prefix"].as_str().unwrap_or("##").to_string(),
            max_chars: model["max_input_chars_per_word"].as_u64().unwrap_or(100) as usize,
            lowercase,
            strip_accents,
            chinese,
            rows: shape[0],
            dim: shape[1],
            table,
            weights,
            mapping,
            normalize: config["normalize"].as_bool().unwrap_or(true),
            name: dir.file_name().and_then(|n| n.to_str()).unwrap_or("model").replace("--", "/"),
        })
    }

    /// The length of every vector.
    pub fn dim(&self) -> usize {
        self.dim
    }

    /// The text's tokens as ids, without unknown ones.
    pub fn tokens(&self, text: &str) -> Vec<u32> {
        let mut out = vec![];
        for word in pre_tokenize(&self.normalized(text)) {
            self.word_piece(&word, &mut out);
        }
        out.retain(|t| Some(*t) != self.unk);
        out
    }

    /// The text's vector: the (weighted) mean of its tokens' rows, normalized to length 1 when the model says so.
    /// Text with no known token gives all zeros.
    pub fn embed(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; self.dim];
        let mut total = 0f32;
        for t in self.tokens(text) {
            let row = match &self.mapping {
                Some(m) => match m.get(t as usize) {
                    Some(r) => *r as usize,
                    None => continue,
                },
                None => t as usize,
            };
            if row >= self.rows {
                continue;
            }
            let w = self.weights.as_ref().and_then(|w| w.get(t as usize).copied()).unwrap_or(1.0);
            for (a, b) in v.iter_mut().zip(&self.table[row * self.dim..(row + 1) * self.dim]) {
                *a += w * b;
            }
            total += 1.0;
        }
        if total > 0.0 {
            v.iter_mut().for_each(|a| *a /= total);
        }
        if self.normalize {
            let n = v.iter().map(|a| a * a).sum::<f32>().sqrt();
            if n > 0.0 {
                v.iter_mut().for_each(|a| *a /= n);
            }
        }
        v
    }

    fn normalized(&self, text: &str) -> String {
        let mut s = String::with_capacity(text.len());
        for c in text.chars() {
            // clean_text: drop control characters, turn whitespace into spaces.
            if c == '\0' || c == '\u{fffd}' || (c.is_control() && !c.is_whitespace()) {
                continue;
            }
            if c.is_whitespace() {
                s.push(' ');
                continue;
            }
            if self.chinese && is_cjk(c) {
                s.push(' ');
                s.push(c);
                s.push(' ');
                continue;
            }
            s.push(c);
        }
        if self.lowercase {
            s = s.to_lowercase();
        }
        if self.strip_accents {
            s = s.chars().map(strip_accent).collect();
        }
        s
    }

    fn word_piece(&self, word: &str, out: &mut Vec<u32>) {
        let chars: Vec<char> = word.chars().collect();
        if chars.len() > self.max_chars {
            out.extend(self.unk);
            return;
        }
        let mut pieces = vec![];
        let mut start = 0;
        while start < chars.len() {
            let mut end = chars.len();
            let mut found = None;
            while start < end {
                let mut sub: String = chars[start..end].iter().collect();
                if start > 0 {
                    sub = format!("{}{sub}", self.prefix);
                }
                if let Some(id) = self.vocab.get(&sub) {
                    found = Some(*id);
                    break;
                }
                end -= 1;
            }
            match found {
                Some(id) => pieces.push(id),
                None => {
                    out.extend(self.unk);
                    return;
                }
            }
            start = end;
        }
        out.extend(pieces);
    }
}

/// Cosine similarity of two vectors (1 for the same direction, 0 for unrelated).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// BERT's pre-tokenizer: split on whitespace, and make each punctuation character a word of its own.
fn pre_tokenize(text: &str) -> Vec<String> {
    let mut words = vec![];
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else if is_punct(c) {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            words.push(c.to_string());
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_control() && (c as u32) > 127 && !is_cjk(c))
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0x2A700..=0x2B73F |
        0x2B740..=0x2B81F | 0x2B820..=0x2CEAF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
}

/// Drop an accent from a Latin letter (what Unicode decomposition followed by removing marks does for these).
fn strip_accent(c: char) -> char {
    const FROM: &str = "àáâãäåāăąçćĉċčďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňòóôõöøōŏőŕŗřśŝşšţťŧùúûüũūŭůűųŵýÿŷźżž";
    const TO: &str = "aaaaaaaaacccccd eeeeeeeeeggggh iiiiiiii jklll  nnnnooooo ooorrrsssstt uuuuuuuuuuwyyyzzz";
    if c.is_ascii() {
        return c;
    }
    match FROM.chars().position(|f| f == c) {
        Some(i) => TO.chars().nth(i).filter(|t| *t != ' ').unwrap_or(c),
        None => c,
    }
}

/// Just enough of the safetensors format: an 8-byte little-endian header length, a JSON header naming each tensor's
/// dtype, shape and byte range, then the bytes.
struct SafeTensors<'a> {
    header: Value,
    data: &'a [u8],
}

impl<'a> SafeTensors<'a> {
    fn parse(bytes: &'a [u8]) -> anyhow::Result<SafeTensors<'a>> {
        if bytes.len() < 8 {
            anyhow::bail!("model.safetensors is too short");
        }
        let n = u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes")) as usize;
        let end = 8usize
            .checked_add(n)
            .filter(|e| *e <= bytes.len())
            .ok_or_else(|| anyhow::anyhow!("model.safetensors has a bad header"))?;
        let header: Value = serde_json::from_slice(&bytes[8..end])?;
        Ok(SafeTensors { header, data: &bytes[end..] })
    }

    fn raw(&self, name: &str) -> anyhow::Result<(String, Vec<usize>, &'a [u8])> {
        let t = self.header.get(name).ok_or_else(|| anyhow::anyhow!("model.safetensors has no {name}"))?;
        let dtype = t["dtype"].as_str().unwrap_or("").to_string();
        let shape: Vec<usize> =
            t["shape"].as_array().into_iter().flatten().filter_map(|d| d.as_u64().map(|d| d as usize)).collect();
        let off = t["data_offsets"].as_array().ok_or_else(|| anyhow::anyhow!("{name} has no data_offsets"))?;
        let (a, b) = (off[0].as_u64().unwrap_or(0) as usize, off[1].as_u64().unwrap_or(0) as usize);
        if a > b || b > self.data.len() {
            anyhow::bail!("{name}'s bytes are outside the file");
        }
        Ok((dtype, shape, &self.data[a..b]))
    }

    fn f32(&self, name: &str) -> anyhow::Result<(Vec<usize>, Vec<f32>)> {
        let (dtype, shape, b) = self.raw(name)?;
        let v = match dtype.as_str() {
            "F32" => b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().expect("4 bytes"))).collect(),
            "F16" => b.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))).collect(),
            "BF16" => {
                b.chunks_exact(2).map(|c| f32::from_bits((u16::from_le_bytes([c[0], c[1]]) as u32) << 16)).collect()
            }
            "F64" => b.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().expect("8 bytes")) as f32).collect(),
            other => anyhow::bail!("{name} is {other}; only F32, F16, BF16 and F64 tables are supported"),
        };
        Ok((shape, v))
    }

    fn ints(&self, name: &str) -> anyhow::Result<Vec<u32>> {
        let (dtype, _, b) = self.raw(name)?;
        Ok(match dtype.as_str() {
            "I32" | "U32" => b.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().expect("4 bytes"))).collect(),
            "I64" | "U64" => {
                b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().expect("8 bytes")) as u32).collect()
            }
            other => anyhow::bail!("{name} is {other}, not an integer table"),
        })
    }
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = match exp {
        0 if frac == 0 => sign,
        0 => {
            // Subnormal: normalize it.
            let mut e = 127 - 15 + 1;
            let mut f = frac;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | ((e as u32) << 23) | ((f & 0x3ff) << 13)
        }
        0x1f => sign | 0x7f80_0000 | (frac << 13),
        _ => sign | ((exp + 127 - 15) << 23) | (frac << 13),
    };
    f32::from_bits(bits)
}

/// Write a tiny model to `dir` (tests): a WordPiece vocabulary and an F32 table with the given rows.
pub fn write_test_model(dir: &Path, vocab: &[&str], rows: &[Vec<f32>]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let v: serde_json::Map<String, Value> =
        vocab.iter().enumerate().map(|(i, w)| (w.to_string(), Value::from(i))).collect();
    let tok = serde_json::json!({
        "normalizer": {"type": "BertNormalizer", "lowercase": true, "strip_accents": null, "handle_chinese_chars": true},
        "pre_tokenizer": {"type": "BertPreTokenizer"},
        "model": {"type": "WordPiece", "unk_token": "[UNK]", "continuing_subword_prefix": "##", "max_input_chars_per_word": 100, "vocab": v}
    });
    std::fs::write(dir.join("tokenizer.json"), tok.to_string())?;
    std::fs::write(dir.join("config.json"), r#"{"model_type": "model2vec", "normalize": true}"#)?;
    let dim = rows.first().map_or(0, Vec::len);
    let data: Vec<u8> = rows.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
    let header = serde_json::json!({"embeddings": {"dtype": "F32", "shape": [rows.len(), dim], "data_offsets": [0, data.len()]}}).to_string();
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend(header.as_bytes());
    out.extend(data);
    std::fs::write(dir.join("model.safetensors"), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_piece_splits_like_bert() {
        let tmp = tempfile::tempdir().unwrap();
        let vocab = ["[PAD]", "[UNK]", "search", "##ing", "file", "##s", ",", "cafe"];
        let rows: Vec<Vec<f32>> = (0..vocab.len()).map(|i| vec![i as f32, 1.0]).collect();
        write_test_model(tmp.path(), &vocab, &rows).unwrap();
        let e = Embedder::load(tmp.path()).unwrap();
        assert_eq!(e.tokens("Searching files, CAFÉ"), vec![2, 3, 4, 5, 6, 7]);
        // An unknown word is dropped whole.
        assert_eq!(e.tokens("searchx files"), vec![4, 5]);
        let v = e.embed("file");
        assert!((v.iter().map(|a| a * a).sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(e.embed("nothing known"), vec![0.0, 0.0]);
    }

    #[test]
    fn half_floats_read_right() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!((f16_to_f32(0x0001) - 5.96e-8).abs() < 1e-9);
    }

    #[test]
    fn model_setting_names_a_folder() {
        assert_eq!(model_dir("off"), None);
        assert!(model_dir("minishlab/potion-base-8M").unwrap().ends_with("models/minishlab--potion-base-8M"));
        assert_eq!(model_dir("/opt/m"), Some(PathBuf::from("/opt/m")));
    }
}
