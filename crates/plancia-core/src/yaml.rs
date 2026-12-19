//! Objects as YAML, the way `kubectl get -o yaml` prints them.

use kube::api::DynamicObject;
use serde_json::Value;

/// What stands in for a Secret's values.
pub const HIDDEN: &str = "(hidden)";

/// The object as YAML. `managedFields` are left out, and the values of a
/// Secret are replaced by [`HIDDEN`]: showing them is a deliberate action,
/// not something a read-only view does in passing.
pub fn to_yaml(object: &DynamicObject) -> String {
    let mut object = object.clone();
    object.metadata.managed_fields = None;
    let is_secret = object.types.as_ref().is_some_and(|t| t.kind == "Secret" && t.api_version == "v1")
        || looks_like_secret(&object);
    if is_secret {
        for field in ["data", "stringData"] {
            if let Some(Value::Object(map)) = object.data.get_mut(field) {
                for value in map.values_mut() {
                    *value = Value::String(HIDDEN.to_string());
                }
            }
        }
        if let Some(annotations) = &mut object.metadata.annotations {
            annotations.remove("kubectl.kubernetes.io/last-applied-configuration");
        }
    }
    serde_saphyr::to_string(&object).unwrap_or_else(|err| format!("# could not render this object as YAML: {err}\n"))
}

/// Lists do not always carry `kind` on their items; a Secret is then
/// recognised by its `type` next to `data`.
fn looks_like_secret(object: &DynamicObject) -> bool {
    object.types.is_none()
        && object.data.get("type").is_some_and(Value::is_string)
        && object.data.get("data").is_some_and(Value::is_object)
        && object.data.get("spec").is_none()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn yaml_has_the_object_without_managed_fields() {
        let object: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "ConfigMap",
            "metadata": {"name": "settings", "namespace": "shop",
                         "managedFields": [{"manager": "kubectl", "operation": "Update"}]},
            "data": {"mode": "fast", "replicas": "3"},
        }))
        .unwrap();
        let yaml = to_yaml(&object);
        assert!(yaml.contains("kind: ConfigMap"), "{yaml}");
        assert!(yaml.contains("name: settings"), "{yaml}");
        assert!(yaml.contains("mode: fast"), "{yaml}");
        assert!(!yaml.contains("managedFields"), "{yaml}");
    }

    #[test]
    fn secret_values_are_hidden() {
        let object: DynamicObject = serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "Secret", "type": "Opaque",
            "metadata": {"name": "db", "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"password\":\"c2VjcmV0\"}}"}},
            "data": {"password": "c2VjcmV0"},
        }))
        .unwrap();
        let yaml = to_yaml(&object);
        assert!(yaml.contains("password:"), "{yaml}");
        assert!(yaml.contains(HIDDEN), "{yaml}");
        assert!(!yaml.contains("c2VjcmV0"), "{yaml}");

        // The same object as a list returns it, without apiVersion and kind.
        let bare: DynamicObject = serde_json::from_value(json!({
            "type": "Opaque", "metadata": {"name": "db"}, "data": {"password": "c2VjcmV0"},
        }))
        .unwrap();
        assert!(!to_yaml(&bare).contains("c2VjcmV0"));
    }
}
