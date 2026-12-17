use windows_sys::Win32::Security::Credentials::*;

pub(super) struct Credential(Vec<u16>);
impl Credential {
    pub fn new(id: &str, key: &str, version: &str) -> Self {
        Self(
            format!("AURIX/plugins/{id}/{key}/{version}")
                .encode_utf16()
                .chain([0])
                .collect(),
        )
    }
    pub fn write(&self, value: &str) -> Result<(), String> {
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: self.0.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: value.len() as u32,
            CredentialBlob: value.as_ptr().cast_mut(),
            ..Default::default()
        };
        // Windows copies the input buffers before returning.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(format!(
                "无法写入 Windows 凭据管理器：{}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    pub fn read(&self) -> Result<String, String> {
        let mut raw = std::ptr::null_mut();
        if unsafe { CredReadW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
            return Err("无法读取插件凭据，请重新设置密钥。".into());
        }
        // CredReadW owns both the record and blob until CredFree.
        unsafe {
            let entry = &*raw;
            let value = if entry.CredentialBlob.is_null() || entry.CredentialBlobSize == 0 {
                None
            } else {
                let bytes = std::slice::from_raw_parts(
                    entry.CredentialBlob,
                    entry.CredentialBlobSize as usize,
                );
                std::str::from_utf8(bytes).ok().map(str::to_owned)
            };
            CredFree(raw.cast());
            value.ok_or_else(|| "插件凭据无效，请重新设置。".into())
        }
    }
    pub fn delete(&self) -> Result<(), String> {
        if unsafe { CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(1168) {
                return Err(format!("删除插件凭据失败 {error}"));
            }
        }
        Ok(())
    }
    pub fn remove(&self) {
        let _ = self.delete();
    }
}
