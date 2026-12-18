//! No online currency conversions.
pub async fn fetch() -> Result<std::collections::HashMap<String, f64>, String> {
    Err("Offline edition".into())
}
