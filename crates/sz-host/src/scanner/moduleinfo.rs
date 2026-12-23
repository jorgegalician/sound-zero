//! Reads `Contents/Resources/moduleinfo.json` from a `.vst3` bundle without loading its code (I7).
//! Thread: Worker / Main thread only.

use crate::{HostFormat, PluginDescriptor};
use std::fs;
use std::path::Path;

/// Steinberg's `moduleinfotool` writes JSON5 with a comma after every last element, which
/// `serde_json` rejects. Drops those commas; commas inside strings are kept.
fn strip_trailing_commas(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let (mut in_string, mut escaped) = (false, false);
    for (i, c) in raw.char_indices() {
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c == '"' {
            in_string = true;
        } else if c == ','
            && raw
                .get(i + 1..)
                .is_some_and(|rest| rest.trim_start().starts_with(['}', ']']))
        {
            continue;
        }
        out.push(c);
    }
    out
}

pub(super) fn parse_vst3_moduleinfo(
    bundle: &Path,
    bundle_str: &str,
) -> Option<Vec<PluginDescriptor>> {
    let mi_path = bundle.join("Contents/Resources/moduleinfo.json");
    let raw = fs::read_to_string(mi_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&strip_trailing_commas(&raw)).ok()?;
    let factory_vendor = val
        .get("Factory Info")
        .and_then(|f| f.get("Vendor"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("VST3");
    let classes = val.get("Classes")?.as_array()?;
    let mut out = Vec::new();
    for cls in classes {
        let cat = cls
            .get("Category")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if cat != "Audio Module Class" {
            continue;
        }
        let cid = cls
            .get("CID")
            .and_then(serde_json::Value::as_str)
            .map(str::to_lowercase);
        let name = cls
            .get("Name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("VST3 Plug-in");
        let vendor = cls
            .get("Vendor")
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or(factory_vendor);
        if let Some(hex) = cid
            && hex.len() == 32
        {
            out.push(PluginDescriptor {
                id: format!("vst3:{hex}"),
                name: name.to_owned(),
                vendor: vendor.to_owned(),
                format: HostFormat::Vst3,
                au_type: 0,
                au_subtype: 0,
                au_manufacturer: 0,
                bundle_path: bundle_str.to_owned(),
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn moduleinfo_with_trailing_commas_lists_every_audio_class() -> Result<(), String> {
        let bundle = env::temp_dir().join(format!("sz-moduleinfo-{}.vst3", std::process::id()));
        let resources = bundle.join("Contents/Resources");
        fs::create_dir_all(&resources).map_err(|e| e.to_string())?;
        // Same shape as `moduleinfotool` output: a comma after every last element.
        let raw = r#"{
          "Factory Info": { "Vendor": "Acme, Inc.", "Flags": { "Unicode": true, }, },
          "Classes": [
            { "CID": "ABCDEF019182FAEB4E414E414E41414C", "Category": "Audio Module Class",
              "Name": "EQ \",]\" One", "Sub Categories": [ "Fx", ], "Snapshots": [ ], },
            { "CID": "ABCDEF011234ABCD4E414E414E41414C", "Category": "Component Controller Class",
              "Name": "Controller", },
            { "CID": "00000000000000000000000000000002", "Category": "Audio Module Class",
              "Name": "Comp", "Vendor": "Other", },
          ],
        }"#;
        fs::write(resources.join("moduleinfo.json"), raw).map_err(|e| e.to_string())?;
        let found = parse_vst3_moduleinfo(&bundle, "x.vst3");
        let _ = fs::remove_dir_all(&bundle);
        let got: Vec<_> = found
            .iter()
            .flatten()
            .map(|d| (d.id.as_str(), d.name.as_str(), d.vendor.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "vst3:abcdef019182faeb4e414e414e41414c",
                    "EQ \",]\" One",
                    "Acme, Inc."
                ),
                ("vst3:00000000000000000000000000000002", "Comp", "Other"),
            ]
        );
        Ok(())
    }
}
