//! whisper.cpp is built for a fixed x86-64 level (see `cmake/portable.cmake`).
//! Running it on a CPU below that level dies with SIGILL, so the model is not
//! loaded on such a CPU and the user gets a message instead.

pub const REQUIRED_FEATURES: [&str; 4] = ["avx", "avx2", "fma", "f16c"];

pub fn missing_features(has: impl Fn(&str) -> bool) -> Vec<&'static str> {
    REQUIRED_FEATURES
        .into_iter()
        .filter(|feature| !has(feature))
        .collect()
}

pub fn unsupported_cpu_message(missing: &[&str]) -> String {
    let names: Vec<String> = missing.iter().map(|f| f.to_uppercase()).collect();
    format!(
        "This processor lacks {}, which Martin needs to transcribe.",
        names.join(", ")
    )
}

pub fn check_cpu_support() -> Result<(), String> {
    let missing = missing_features(cpu_has);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(unsupported_cpu_message(&missing))
    }
}

#[cfg(target_arch = "x86_64")]
fn cpu_has(feature: &str) -> bool {
    match feature {
        "avx" => std::arch::is_x86_feature_detected!("avx"),
        "avx2" => std::arch::is_x86_feature_detected!("avx2"),
        "fma" => std::arch::is_x86_feature_detected!("fma"),
        "f16c" => std::arch::is_x86_feature_detected!("f16c"),
        _ => false,
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_has(_feature: &str) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_with_every_feature_misses_nothing() {
        assert!(missing_features(|_| true).is_empty());
    }

    #[test]
    fn a_cpu_with_avx_but_no_avx2_is_refused() {
        let missing = missing_features(|f| f == "avx");
        assert_eq!(missing, vec!["avx2", "fma", "f16c"]);
    }

    #[test]
    fn the_error_names_the_missing_features() {
        let message = unsupported_cpu_message(&["avx2", "fma"]);
        assert!(message.contains("AVX2"));
        assert!(message.contains("FMA"));
    }

    #[test]
    fn this_machine_passes_the_check() {
        assert_eq!(check_cpu_support(), Ok(()));
    }
}
