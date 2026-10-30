//! Pure library operations; no mutation is published until the store commits it.
use super::*;
#[derive(Clone)]
pub(super) struct Library {
    codec: Codec,
    pub revision: u64,
    next_id: u64,
    entries: Vec<Preset>,
}
impl Library {
    pub fn empty(codec: Codec) -> Self {
        Self {
            codec,
            revision: 0,
            next_id: 1,
            entries: Vec::new(),
        }
    }
    pub fn read(bytes: &str, codec: Codec) -> Result<Self, String> {
        let value = parse(bytes, MAX_LIBRARY_BYTES)?;
        object(&value, &["version", "revision", "next_id", "entries"])?;
        version(&value)?;
        let entries = value["entries"]
            .as_array()
            .filter(|e| e.len() <= MAX_ENTRIES)
            .ok_or("Invalid preset entries.")?;
        let mut library = Self {
            codec,
            revision: number(&value, "revision")?,
            next_id: number(&value, "next_id")?,
            entries: Vec::new(),
        };
        if library.next_id == 0 {
            return Err("Invalid preset ID sequence.".into());
        }
        for entry in entries {
            object(entry, &["id", "name", "profile", "source"])?;
            let id = text(entry, "id", 64)?;
            let ordinal = id
                .strip_prefix("user-")
                .and_then(|n| n.parse::<u64>().ok())
                .filter(|n| *n > 0 && *n < library.next_id)
                .ok_or("Invalid preset ID sequence.")?;
            if id != format!("user-{ordinal}") || library.entries.iter().any(|e| e.id == id) {
                return Err("Duplicate or invalid preset ID.".into());
            }
            let portable = json!({"version":1,"format":"aede-dsp-preset","name":entry["name"],"profile":entry["profile"],"source":entry["source"]});
            let mut preset = Preset::imported(&portable, codec)?;
            library.unique_name(&preset.name, None)?;
            preset.id = id;
            library.entries.push(preset);
        }
        Ok(library)
    }
    pub fn document(&self) -> Value {
        json!({"version":1,"revision":self.revision,"next_id":self.next_id,"entries":self.entries.iter().map(|e| json!({"id":e.id,"name":e.name,"profile":e.profile,"source":e.source})).collect::<Vec<_>>()})
    }
    fn find(&self, id: &str) -> Result<Preset, String> {
        builtins(self.codec)?
            .into_iter()
            .find(|e| e.id == id)
            .or_else(|| self.entries.iter().find(|e| e.id == id).cloned())
            .ok_or_else(|| "Preset is unavailable; refresh the library.".into())
    }
    fn unique_name(&self, name: &str, except: Option<&str>) -> Result<(), String> {
        if builtins(self.codec)?
            .iter()
            .chain(self.entries.iter())
            .any(|e| Some(e.id.as_str()) != except && e.name.to_lowercase() == name.to_lowercase())
        {
            return Err("A preset with this name already exists.".into());
        }
        Ok(())
    }
    fn insert(&mut self, mut preset: Preset) -> Result<String, String> {
        if self.entries.len() >= MAX_ENTRIES {
            return Err("Preset library is full (128 user presets).".into());
        }
        self.unique_name(&preset.name, None)?;
        preset.id = format!("user-{}", self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .filter(|v| *v <= MAX_INTEGER)
            .ok_or("Preset ID sequence exhausted.")?;
        let id = preset.id.clone();
        self.entries.push(preset);
        Ok(id)
    }
    pub fn execute(&mut self, request: &Value) -> Result<(bool, Value), String> {
        object(
            request,
            &["action", "revision", "id", "name", "profile", "document"],
        )?;
        let action = text(request, "action", 32)?;
        let mut result = json!({});
        let write = match action.as_str() {
            "list" | "profile" | "export" => false,
            "save" | "replace" | "duplicate" | "rename" | "delete" | "import" => true,
            _ => return Err("Unknown preset action.".into()),
        };
        let fields: &[&str] = match action.as_str() {
            "list" => &["action"],
            "profile" | "export" => &["action", "id"],
            "save" => &["action", "revision", "name", "profile"],
            "replace" => &["action", "revision", "id", "profile"],
            "duplicate" | "rename" => &["action", "revision", "id", "name"],
            "delete" => &["action", "revision", "id"],
            _ => &["action", "revision", "document"],
        };
        object(request, fields)?;
        if write && number(request, "revision")? != self.revision {
            return Err("Preset library changed; refresh before editing.".into());
        }
        match action.as_str() {
            "list" => {}
            "profile" | "export" => {
                let preset = self.find(&text(request, "id", 64)?)?;
                if action == "profile" {
                    result["profile"] = preset.profile;
                } else {
                    result["document"] = preset.portable();
                }
            }
            "save" => {
                result["id"] = self
                    .insert(Preset {
                        id: String::new(),
                        name: text(request, "name", 120)?,
                        profile: profile(&request["profile"], self.codec)?,
                        source: None,
                    })?
                    .into();
            }
            "duplicate" => {
                let mut preset = self.find(&text(request, "id", 64)?)?;
                preset.name = text(request, "name", 120)?;
                result["id"] = self.insert(preset)?.into();
            }
            "import" => {
                result["id"] = self
                    .insert(Preset::imported(&request["document"], self.codec)?)?
                    .into();
            }
            _ => {
                let id = text(request, "id", 64)?;
                let index = self
                    .entries
                    .iter()
                    .position(|e| e.id == id)
                    .ok_or("Preset is read-only or unavailable.")?;
                match action.as_str() {
                    "replace" => {
                        self.entries[index].profile = profile(&request["profile"], self.codec)?
                    }
                    "rename" => {
                        let name = text(request, "name", 120)?;
                        self.unique_name(&name, Some(&id))?;
                        self.entries[index].name = name;
                    }
                    "delete" => {
                        self.entries.remove(index);
                    }
                    _ => return Err("Unknown preset action.".into()),
                }
                result["id"] = id.into();
            }
        }
        if write {
            self.revision = self
                .revision
                .checked_add(1)
                .filter(|v| *v <= MAX_INTEGER)
                .ok_or("Preset revision exhausted.")?;
        }
        result["revision"] = self.revision.into();
        result["version"] = 1.into();
        result["presets"]=builtins(self.codec)?.iter().chain(self.entries.iter()).map(|e| json!({"id":e.id,"name":e.name,"readonly":e.id.starts_with("builtin-"),"source":e.source})).collect();
        Ok((write, result))
    }
}
