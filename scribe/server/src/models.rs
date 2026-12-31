//! The speech models (`[models]`): too large for the repository, so `baldosa scribe models` fetches a fixed version
//! and checks it.

use std::{io::Read, path::Path, time::Duration};

use anyhow::{Context, bail, ensure};
use sha2::{Digest, Sha256};

use crate::config::Config;

pub struct ModelFile {
    pub name: &'static str,
    /// Of the unpacked file.
    sha256: &'static str,
}

/// English and Persian, words and punctuation.
pub const ASR: ModelFile = ModelFile {
    name: "en-fa.tzf",
    sha256: "35464d05b0f542c898a1194fb7d5abcb99f2743760abcf4dc48934e08a0583c8",
};
/// Speech or not.
pub const VAD: ModelFile = ModelFile {
    name: "silero_vad.onnx",
    sha256: "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31",
};
/// Which language.
pub const LID: ModelFile = ModelFile {
    name: "tinylid.bin",
    sha256: "fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc",
};
const ALL: [ModelFile; 3] = [ASR, VAD, LID];

pub fn are_there(dir: &Path) -> bool {
    ALL.iter().all(|f| dir.join(f.name).is_file())
}

fn is_right(file: &ModelFile, bytes: &[u8]) -> bool {
    let sum: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    sum == file.sha256
}

/// Fetches what is missing or damaged.
pub async fn fetch(config: &Config) -> anyhow::Result<()> {
    let (dir, limits) = (&config.models.dir, config.limits.models);
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(limits.download_secs))
        .build()?;
    for file in &ALL {
        let path = dir.join(file.name);
        if std::fs::read(&path).is_ok_and(|b| is_right(file, &b)) {
            println!("{}: is there", file.name);
            continue;
        }
        let url = format!("{}/{}.gz", config.models.source, file.name);
        let packed = client
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        ensure!(
            packed.len() as u64 <= limits.file_bytes,
            "{url} is too large"
        );
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(packed.as_ref())
            .take(limits.file_bytes)
            .read_to_end(&mut bytes)
            .with_context(|| format!("unpacking {url}"))?;
        if !is_right(file, &bytes) {
            bail!("{url} is not the file it should be");
        }
        // Never half a file under its name
        let part = path.with_extension("part");
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, &path)?;
        println!("{}: fetched, {} bytes", file.name, bytes.len());
    }
    Ok(())
}
