use base64::{Engine, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::blocking::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::Read, time::Duration};

pub(super) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(super) struct Source {
    pub repo: String,
    pub key: VerifyingKey,
}

#[derive(Deserialize)]
struct Manifest {
    version: Version,
    platforms: Platforms,
}

#[derive(Deserialize)]
struct Platforms {
    #[serde(rename = "windows-x86_64")]
    windows: Asset,
}

#[derive(Deserialize)]
pub(super) struct Asset {
    pub url: String,
    pub size: u64,
    sha256: String,
    signature: String,
}

pub(super) struct Release {
    pub version: Version,
    pub asset: Asset,
}

fn get(url: &str, timeout: u64) -> Result<impl Read> {
    let response = Client::builder()
        .https_only(true)
        .user_agent(concat!("AURIX/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout))
        .build()?
        .get(url)
        .send()?
        .error_for_status()?;
    Ok(response)
}

fn limited(mut input: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("更新响应过大".into());
    }
    Ok(bytes)
}

pub(super) fn preview_target(data: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Entry {
        tag_name: String,
        draft: bool,
        assets: Vec<Attachment>,
    }
    #[derive(Deserialize)]
    struct Attachment {
        name: String,
    }
    let version = serde_json::from_slice::<Vec<Entry>>(data)?
        .into_iter()
        .filter(|r| {
            !r.draft
                && ["latest.json", "latest.json.sig"]
                    .iter()
                    .all(|n| r.assets.iter().any(|a| a.name == *n))
        })
        .filter_map(|r| Version::parse(r.tag_name.strip_prefix('v')?).ok())
        .filter(|v| v.build.is_empty())
        .max()
        .ok_or("没有可用的签名版本")?;
    Ok(format!("download/v{version}"))
}

impl Source {
    pub fn new(repo: &str, public: &str) -> Result<Self> {
        let parts: Vec<_> = repo.split('/').collect();
        if parts.len() != 2
            || parts.iter().any(|s| {
                matches!(*s, "" | "." | "..")
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        {
            return Err("更新仓库无效".into());
        }
        let key = VerifyingKey::from_bytes(
            &STANDARD
                .decode(public)?
                .try_into()
                .map_err(|_| "公钥长度错误")?,
        )?;
        if key.is_weak() {
            return Err("更新公钥无效".into());
        }
        Ok(Self {
            repo: repo.to_owned(),
            key,
        })
    }

    fn verify(&self, data: &[u8], sig: &[u8]) -> Result<()> {
        let signature = Signature::from_slice(&STANDARD.decode(sig)?)?;
        self.key
            .verify_strict(data, &signature)
            .map_err(|_| "更新签名无效".into())
    }

    pub fn fetch(&self, preview: bool) -> Result<(String, String)> {
        let target = if preview {
            let api = format!(
                "https://api.github.com/repos/{}/releases?per_page=30",
                self.repo
            );
            let list = limited(get(&api, 30)?, 4 * 1024 * 1024)?;
            preview_target(&list)?
        } else {
            "latest/download".to_string()
        };
        let url = format!(
            "https://github.com/{}/releases/{target}/latest.json",
            self.repo
        );
        let json = limited(get(&url, 30)?, 64 * 1024)?;
        let sig = limited(get(&format!("{url}.sig"), 30)?, 128)?;
        Ok((String::from_utf8(json)?, String::from_utf8(sig)?))
    }

    #[cfg(test)]
    pub(super) fn parse(&self, json: &[u8], sig: &[u8]) -> Result<Option<Release>> {
        self.parse_channel(json, sig, false)
    }
    pub(super) fn parse_channel(
        &self,
        json: &[u8],
        sig: &[u8],
        preview: bool,
    ) -> Result<Option<Release>> {
        self.verify(json, sig)?;
        self.select(serde_json::from_slice(json)?, preview)
    }

    fn select(&self, manifest: Manifest, preview: bool) -> Result<Option<Release>> {
        let Manifest { version, platforms } = manifest;
        if (!preview && !version.pre.is_empty())
            || !version.build.is_empty()
            || version <= Version::parse(env!("CARGO_PKG_VERSION"))?
        {
            return Ok(None);
        }
        let asset = platforms.windows;
        let expected = format!(
            "https://github.com/{}/releases/download/v{version}/AURIX-{version}-x64-Setup.exe",
            self.repo
        );
        if asset.url != expected || !(1..=256 * 1024 * 1024).contains(&asset.size) {
            return Err("安装包地址或大小不符合发布规范".into());
        }
        Ok(Some(Release { version, asset }))
    }

    pub fn download(&self, asset: &Asset, progress: impl Fn(u64) -> bool) -> Result<Vec<u8>> {
        self.receive(asset, get(&asset.url, 600)?, progress)
    }

    pub(super) fn receive(
        &self,
        asset: &Asset,
        mut stream: impl Read,
        progress: impl Fn(u64) -> bool,
    ) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(asset.size as usize);
        let mut buffer = [0; 65536];
        loop {
            let n = stream.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            if bytes.len() as u64 + n as u64 > asset.size {
                return Err("安装包超出声明大小".into());
            }
            bytes.extend_from_slice(&buffer[..n]);
            if !progress(bytes.len() as u64) {
                return Err("已取消".into());
            }
        }
        self.verify_asset(asset, &bytes)?;
        Ok(bytes)
    }

    pub fn verify_asset(&self, asset: &Asset, bytes: &[u8]) -> Result<()> {
        if bytes.len() as u64 != asset.size
            || format!("{:x}", Sha256::digest(bytes)) != asset.sha256
        {
            return Err("安装包大小或 SHA-256 校验失败".into());
        }
        self.verify(bytes, asset.signature.as_bytes())
    }
}
