use super::{IMAGE_FIELD, MATERIALS_DIR, MESH_FIELD, OBJECTS_FIELD, SKIN_FIELD, mesh, number};
use crate::effects::material::Image;
use crate::effects::{Assets, CONSTANT_SHADER_VALUES, MATERIALS_FIELD, PASSES_FIELD};
use crate::pkg::Package;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const JSON_SUFFIX: &str = ".json";
const SCRIPT_MARKER: &[u8] = b"\"script\"";

pub(super) fn graft(scene: &mut Value, pkg: &Package, assets: &Assets) {
    let scripted: BTreeMap<&str, Map<String, Value>> = pkg
        .entries()
        .iter()
        .filter(|entry| entry.path.starts_with(MATERIALS_DIR) && entry.path.ends_with(JSON_SUFFIX))
        .filter(|entry| {
            pkg.read(entry).windows(SCRIPT_MARKER.len()).any(|bytes| bytes == SCRIPT_MARKER)
        })
        .filter_map(|entry| {
            let material = crate::json::parse(pkg.read(entry)).ok()?;
            Some((entry.path.as_str(), scripted_constants(&material)?))
        })
        .collect();
    if scripted.is_empty() {
        return;
    }
    let Some(objects) = scene.get_mut(OBJECTS_FIELD).and_then(Value::as_array_mut) else {
        return;
    };
    for object in objects {
        let mut materials = Map::new();
        if object.get(IMAGE_FIELD).is_some() {
            if let Ok(Some(image)) = Image::load(pkg, assets, object)
                && scripted.contains_key(image.path.as_str())
                && let Some(constants) = scripted_constants(&image.material)
            {
                materials.insert(image.path, json!({ (CONSTANT_SHADER_VALUES): constants }));
            }
        } else if let Some(path) = object.get(MESH_FIELD).and_then(Value::as_str)
            && let Some(parsed) = pkg.find(path).and_then(|bytes| mesh::parse(bytes).ok())
        {
            let skin = number(object.get(SKIN_FIELD), &assets.properties, 0.0) as usize;
            for material in parsed.parts.iter().filter_map(|part| part.materials.get(skin)) {
                if let Some(constants) = scripted.get(material.as_str()) {
                    materials
                        .insert(material.clone(), json!({ (CONSTANT_SHADER_VALUES): constants }));
                }
            }
        }
        if !materials.is_empty() {
            object[MATERIALS_FIELD] = Value::Object(materials);
        }
    }
}

fn scripted_constants(material: &Value) -> Option<Map<String, Value>> {
    let constants = material.get(PASSES_FIELD)?.get(0)?.get(CONSTANT_SHADER_VALUES)?.as_object()?;
    let scripted: Map<_, _> = constants
        .iter()
        .filter(|(_, value)| crate::script::present(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!scripted.is_empty()).then_some(scripted)
}
