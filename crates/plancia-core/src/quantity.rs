//! Kubernetes quantities: CPU as thousandths of a core, memory as bytes.

use serde_json::Value;

/// A CPU quantity (`250m`, `1`, `1.5`, `1500000n`, `2k`) in millicores.
pub fn millicores(text: &str) -> Option<i64> {
    let (number, scale) = split(text)?;
    Some((number * scale * 1000.0).round() as i64)
}

/// A memory quantity (`128Mi`, `1G`, `1500k`, `123456`, `1e3`) in bytes.
pub fn bytes(text: &str) -> Option<i64> {
    let (number, scale) = split(text)?;
    Some((number * scale).round() as i64)
}

/// A quantity as its number and the factor of its suffix.
fn split(text: &str) -> Option<(f64, f64)> {
    let text = text.trim();
    let suffixes: [(&str, f64); 16] = [
        ("Ki", 1024.0),
        ("Mi", 1024.0 * 1024.0),
        ("Gi", 1024.0 * 1024.0 * 1024.0),
        ("Ti", 1024.0f64.powi(4)),
        ("Pi", 1024.0f64.powi(5)),
        ("Ei", 1024.0f64.powi(6)),
        ("n", 1e-9),
        ("u", 1e-6),
        ("m", 1e-3),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
        ("", 1.0),
    ];
    suffixes.iter().find_map(|(suffix, scale)| {
        let number = text.strip_suffix(suffix)?;
        // `1e3` is a number, not one exa.
        number.parse::<f64>().ok().filter(|n| n.is_finite()).map(|number| (number, *scale))
    })
}

/// The CPU quantity at `pointer` of a JSON value, in millicores; a missing
/// one is nothing.
pub fn cpu_at(value: &Value, pointer: &str) -> i64 {
    match value.pointer(pointer) {
        Some(Value::String(text)) => millicores(text).unwrap_or(0),
        Some(Value::Number(number)) => (number.as_f64().unwrap_or(0.0) * 1000.0).round() as i64,
        _ => 0,
    }
}

/// The memory quantity at `pointer` of a JSON value, in bytes.
pub fn memory_at(value: &Value, pointer: &str) -> i64 {
    match value.pointer(pointer) {
        Some(Value::String(text)) => bytes(text).unwrap_or(0),
        Some(Value::Number(number)) => number.as_f64().unwrap_or(0.0).round() as i64,
        _ => 0,
    }
}

/// CPU for people: `250m` below a core, `1.5` cores above.
pub fn cpu_text(millicores: i64) -> String {
    match millicores {
        m if m < 1000 => format!("{m}m"),
        m if m % 1000 == 0 => format!("{}", m / 1000),
        m if m < 10_000 => format!("{:.2}", m as f64 / 1000.0).trim_end_matches('0').to_string(),
        m => format!("{:.1}", m as f64 / 1000.0),
    }
}

/// Memory for people, in binary units: `512 Mi`, `1.5 Gi`.
pub fn memory_text(bytes: i64) -> String {
    const KI: f64 = 1024.0;
    let value = bytes as f64;
    let (number, unit) = match value {
        v if v >= KI * KI * KI * KI => (v / (KI * KI * KI * KI), "Ti"),
        v if v >= KI * KI * KI => (v / (KI * KI * KI), "Gi"),
        v if v >= KI * KI => (v / (KI * KI), "Mi"),
        v if v >= KI => (v / KI, "Ki"),
        v => (v, "B"),
    };
    if number >= 100.0 || number.fract() < 0.05 { format!("{number:.0} {unit}") } else { format!("{number:.1} {unit}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_are_read_as_kubernetes_writes_them() {
        assert_eq!(millicores("250m"), Some(250));
        assert_eq!(millicores("1"), Some(1000));
        assert_eq!(millicores("1.5"), Some(1500));
        assert_eq!(millicores("1500000n"), Some(2), "nanocores, as metrics-server reports them");
        assert_eq!(millicores("123456789n"), Some(123));
        assert_eq!(millicores("2500u"), Some(3));
        assert_eq!(bytes("128Mi"), Some(128 * 1024 * 1024));
        assert_eq!(bytes("1G"), Some(1_000_000_000));
        assert_eq!(bytes("1500k"), Some(1_500_000));
        assert_eq!(bytes("123456"), Some(123_456));
        assert_eq!(bytes("1e3"), Some(1000));
        assert_eq!(bytes("16Gi"), Some(16 * 1024 * 1024 * 1024));
        assert_eq!((millicores("many"), bytes(""), bytes("Mi")), (None, None, None));
        let value = serde_json::json!({"cpu": "100m", "memory": "64Mi", "count": 2});
        assert_eq!((cpu_at(&value, "/cpu"), memory_at(&value, "/memory")), (100, 64 * 1024 * 1024));
        assert_eq!((cpu_at(&value, "/count"), cpu_at(&value, "/none")), (2000, 0));
    }

    #[test]
    fn quantities_are_written_for_people() {
        assert_eq!(cpu_text(250), "250m");
        assert_eq!(cpu_text(1000), "1");
        assert_eq!(cpu_text(1500), "1.5");
        assert_eq!(cpu_text(1250), "1.25");
        assert_eq!(cpu_text(12_340), "12.3");
        assert_eq!(memory_text(512 * 1024 * 1024), "512 Mi");
        assert_eq!(memory_text(1536 * 1024 * 1024), "1.5 Gi");
        assert_eq!(memory_text(16 * 1024 * 1024 * 1024), "16 Gi");
        assert_eq!(memory_text(900), "900 B");
        assert_eq!(memory_text(130_000_000_000), "121 Gi");
    }
}
