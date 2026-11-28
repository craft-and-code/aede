//! Bounded owner-private profile; unreadable state never becomes a fresh installation.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Configuration {
    version: u8,
    pub(crate) port: u16,
    pub(crate) roots: Vec<String>,
    pub(crate) identity: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pending_password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) data_profile: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub(crate) certificate_pem: String,
    pub(crate) private_key_pem: String,
    pub(crate) certificate_der: Vec<u8>,
    pub(crate) password: String,
}
impl Default for Configuration {
    fn default() -> Self {
        Self {
            version: 1,
            port: 8787,
            roots: Vec::new(),
            identity: None,
            pending_password: None,
            data_profile: None,
        }
    }
}
impl Configuration {
    pub(crate) fn empty_profile(port: u16, id: String) -> Self {
        Self {
            port,
            data_profile: Some(id),
            ..Self::default()
        }
    }
    pub(crate) fn data_directory(&self, root: &Path) -> PathBuf {
        root.join(
            self.data_profile
                .as_ref()
                .map_or_else(|| "engine".into(), |id| format!("engine-{id}")),
        )
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        let valid_id =
            |value: &String| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
        if self
            .pending_password
            .as_ref()
            .is_some_and(|value| !valid_id(value))
            || self
                .data_profile
                .as_ref()
                .is_some_and(|value| !valid_id(value))
            || self.pending_password.is_some() && self.identity.is_none()
        {
            return Err("Profil de maintenance invalide ; conservé sans modification.".into());
        }
        if self.version != 1
            || self.port == 0
            || self.roots.len() > 64
            || self.roots.iter().any(|path| {
                !Path::new(path).is_absolute()
                    || path.len() > 4096
                    || path.chars().any(char::is_control)
            })
        {
            return Err(
                "Configuration invalide : port de 1 à 65535 et 64 dossiers absolus maximum.".into(),
            );
        }
        let unique: std::collections::BTreeSet<_> = self.roots.iter().collect();
        if unique.len() != self.roots.len() {
            return Err("Un dossier ne peut être ajouté deux fois.".into());
        }
        if self.identity.as_ref().is_some_and(|id| {
            id.password.len() != 64
                || !id.password.bytes().all(|b| b.is_ascii_hexdigit())
                || id.certificate_der.is_empty()
                || id.certificate_der.len() > 8192
                || id.certificate_pem.len() > 16384
                || id.private_key_pem.len() > 8192
        }) {
            return Err("Identité locale invalide ; aucune réinitialisation automatique.".into());
        }
        Ok(())
    }
}
impl Identity {
    pub(crate) fn generate() -> Result<Self, String> {
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])
                .map_err(|_| "Impossible de créer le certificat local.")?;
        Ok(Self {
            certificate_pem: cert.pem(),
            certificate_der: cert.der().to_vec(),
            private_key_pem: signing_key.serialize_pem(),
            password: random()?,
        })
    }
}
pub(crate) fn random() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Générateur sécurisé indisponible.")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
#[path = "configuration_storage.rs"]
mod storage;
pub(crate) use storage::{ProfileLock, archive, lock, prepare_root, read, save};
#[cfg(test)]
#[path = "configuration_test_support.rs"]
pub(crate) mod test_support;
