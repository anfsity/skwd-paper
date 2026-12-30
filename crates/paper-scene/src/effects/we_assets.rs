static REPORTED: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(super) fn report(message: &str) -> bool {
    let first = REPORTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(message.to_owned());
    if first {
        tracing::warn!("assets: {message}");
    }
    first
}

#[cfg(test)]
#[path = "we_assets_tests.rs"]
mod tests;
